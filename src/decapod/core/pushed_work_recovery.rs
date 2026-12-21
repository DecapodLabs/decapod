//! Daemonless reconciliation and idempotent publication recovery for pushed
//! work that has no pull request (`DecapodLabs/decapod#2616`).
//!
//! Hard invariants:
//! - Reconciles live task claims, remote branch heads, accepted base, open and
//!   merged PRs, and publication receipts without a daemon, human-maintained
//!   queue, or authority bypass.
//! - Distinguishes `Unpublished`, `AlreadyRepresented`, `Superseded`,
//!   `Blocked`, and `IndependentlyActionable` deliveries.
//! - Never infers readiness from a push banner.
//! - Compares exact content and full change sets (including governance
//!   artifacts and differing bases). Patch similarity alone never authorizes
//!   merging, closing, or deleting branches.
//! - Respects active owners and signed history.
//! - Resumes authorized actions idempotently with live head/base/PR recheck
//!   immediately before publication, guaranteeing at most one publication per
//!   intended change while scoping any single failed gate strictly to its
//!   affected delivery so independent work proceeds.

use crate::core::bounded_process::{BoundedCommand, CONTROL_TIMEOUT};
use crate::core::error::DecapodError;
use crate::core::workspace::is_governance_only_path;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

pub const PUSHED_WORK_RECOVERY_SCHEMA_VERSION: &str = "decapod.pushed-work-recovery.v1";

/// Exact per-path change kind relative to a branch's merge-base.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlobChangeKind {
    Added,
    Modified,
    Deleted,
}

/// Exact content-bound change entry for one repository path.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct BlobChange {
    pub kind: BlobChangeKind,
    /// SHA-256 hex digest of the resulting file content for `Added`/`Modified`;
    /// `None` for `Deleted`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_sha256: Option<String>,
}

impl BlobChange {
    pub fn from_bytes(kind: BlobChangeKind, bytes: &[u8]) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        Self {
            kind,
            content_sha256: Some(format!("{:x}", hasher.finalize())),
        }
    }

    pub fn deleted() -> Self {
        Self {
            kind: BlobChangeKind::Deleted,
            content_sha256: None,
        }
    }
}

/// Exact change-set comparison across full paths (including governance artifacts)
/// and substantive (non-governance) paths, accounting for differing bases.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeSetComparison {
    pub substantive_identical: bool,
    pub full_changeset_identical: bool,
    pub governance_artifacts_differ: bool,
    pub bases_differ: bool,
    pub differing_substantive_paths: Vec<String>,
    pub differing_governance_paths: Vec<String>,
}

fn split_substantive_and_governance(
    full: &BTreeMap<String, BlobChange>,
) -> (BTreeMap<String, BlobChange>, BTreeMap<String, BlobChange>) {
    let mut substantive = BTreeMap::new();
    let mut governance = BTreeMap::new();
    for (path, change) in full {
        if is_governance_only_path(path) {
            governance.insert(path.clone(), change.clone());
        } else {
            substantive.insert(path.clone(), change.clone());
        }
    }
    (substantive, governance)
}

/// Compare two branches/PRs by exact content across both substantive and governance paths.
pub fn compare_change_sets(
    left_base_sha: &str,
    left_full: &BTreeMap<String, BlobChange>,
    right_base_sha: &str,
    right_full: &BTreeMap<String, BlobChange>,
) -> ChangeSetComparison {
    let (left_sub, left_gov) = split_substantive_and_governance(left_full);
    let (right_sub, right_gov) = split_substantive_and_governance(right_full);

    let sub_keys: BTreeSet<&String> = left_sub.keys().chain(right_sub.keys()).collect();
    let differing_substantive_paths: Vec<String> = sub_keys
        .into_iter()
        .filter(|k| left_sub.get(*k) != right_sub.get(*k))
        .cloned()
        .collect();

    let gov_keys: BTreeSet<&String> = left_gov.keys().chain(right_gov.keys()).collect();
    let differing_governance_paths: Vec<String> = gov_keys
        .into_iter()
        .filter(|k| left_gov.get(*k) != right_gov.get(*k))
        .cloned()
        .collect();

    let substantive_identical = !left_sub.is_empty() && differing_substantive_paths.is_empty();
    let governance_artifacts_differ = !differing_governance_paths.is_empty();
    let full_changeset_identical =
        left_full == right_full && (!left_full.is_empty() || !right_full.is_empty());

    ChangeSetComparison {
        substantive_identical,
        full_changeset_identical,
        governance_artifacts_differ,
        bases_differ: left_base_sha != right_base_sha,
        differing_substantive_paths,
        differing_governance_paths,
    }
}

/// Exact Git-derived branch change set extracted read-only from a repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitBranchChangeSet {
    pub branch_ref: String,
    pub head_sha: String,
    pub merge_base_sha: String,
    pub tree_oid: String,
    pub full_change_set: BTreeMap<String, BlobChange>,
    pub substantive_change_set: BTreeMap<String, BlobChange>,
}

fn git_read(repo: &Path, args: &[&str]) -> Result<Vec<u8>, DecapodError> {
    let output = Command::new("git")
        .current_dir(repo)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(args)
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;
    if !output.status.success() {
        return Err(DecapodError::ValidationError(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(output.stdout)
}

fn git_read_trimmed(repo: &Path, args: &[&str]) -> Result<String, DecapodError> {
    let bytes = git_read(repo, args)?;
    String::from_utf8(bytes)
        .map(|s| s.trim().to_string())
        .map_err(|_| DecapodError::ValidationError("git output was not valid UTF-8".to_string()))
}

/// Read-only extraction of exact full and substantive change sets for `head_ref`
/// relative to its merge-base with `base_ref`.
pub fn extract_git_branch_change_set(
    repo: &Path,
    base_ref: &str,
    head_ref: &str,
) -> Result<GitBranchChangeSet, DecapodError> {
    let head_sha = git_read_trimmed(repo, &["rev-parse", "--verify", head_ref])?;
    let base_sha = git_read_trimmed(repo, &["rev-parse", "--verify", base_ref])?;
    let merge_base_sha = git_read_trimmed(repo, &["merge-base", &base_sha, &head_sha])?;
    let tree_oid = git_read_trimmed(repo, &["rev-parse", &format!("{head_sha}^{{tree}}")])?;

    let diff_bytes = git_read(
        repo,
        &[
            "diff",
            "--name-status",
            "--no-renames",
            "-z",
            &merge_base_sha,
            &head_sha,
            "--",
        ],
    )?;

    let mut full_change_set = BTreeMap::new();
    let mut parts = diff_bytes.split(|&b| b == 0).filter(|s| !s.is_empty());
    while let Some(status_bytes) = parts.next() {
        let Some(path_bytes) = parts.next() else {
            return Err(DecapodError::ValidationError(
                "Malformed NUL-delimited git diff --name-status output".to_string(),
            ));
        };
        let status = std::str::from_utf8(status_bytes).map_err(|_| {
            DecapodError::ValidationError("Non-UTF-8 status in git diff".to_string())
        })?;
        let path = std::str::from_utf8(path_bytes)
            .map_err(|_| DecapodError::ValidationError("Non-UTF-8 path in git diff".to_string()))?
            .to_string();
        let change = match status.chars().next() {
            Some('D') => BlobChange::deleted(),
            Some('A') => {
                let blob = git_read(repo, &["show", &format!("{head_sha}:{path}")])?;
                BlobChange::from_bytes(BlobChangeKind::Added, &blob)
            }
            Some('M') | Some('T') => {
                let blob = git_read(repo, &["show", &format!("{head_sha}:{path}")])?;
                BlobChange::from_bytes(BlobChangeKind::Modified, &blob)
            }
            _ => {
                let blob = git_read(repo, &["show", &format!("{head_sha}:{path}")])?;
                BlobChange::from_bytes(BlobChangeKind::Modified, &blob)
            }
        };
        full_change_set.insert(path, change);
    }

    let (substantive_change_set, _) = split_substantive_and_governance(&full_change_set);

    Ok(GitBranchChangeSet {
        branch_ref: head_ref.to_string(),
        head_sha,
        merge_base_sha,
        tree_oid,
        full_change_set,
        substantive_change_set,
    })
}

/// Live task claim / lease custody observed at handoff or recovery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveTaskClaim {
    pub task_id: String,
    pub owner_agent_id: String,
    pub branch: String,
    pub lease_active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_expires_at: Option<u64>,
    #[serde(default)]
    pub signed_history_required: bool,
}

/// Exact-commit validation state observed for a pushed remote branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum BranchValidationState {
    Validated {
        validated_head_sha: String,
        validated_base_sha: String,
        receipt_id: String,
    },
    Unvalidated,
    Failed {
        gate_code: String,
        reason: String,
        retry_condition: String,
    },
}

/// Explicit failing gate attached to one delivery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryGateFailure {
    pub gate_code: String,
    pub reason: String,
    pub retry_condition: String,
}

/// Pushed remote branch head observed during handoff/recovery reconciliation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteBranchHead {
    pub branch: String,
    pub head_sha: String,
    pub base_sha: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree_oid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    pub full_change_set: BTreeMap<String, BlobChange>,
    #[serde(default)]
    pub has_signed_history: bool,
    /// True if the remote printed a "Create a pull request..." push banner.
    /// Decapod NEVER infers readiness or admission from this banner.
    #[serde(default)]
    pub push_banner_observed: bool,
    pub validation_state: BranchValidationState,
    #[serde(default)]
    pub gate_failures: Vec<DeliveryGateFailure>,
}

/// Forge pull request lifecycle state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForgePrState {
    Open,
    Merged,
    ClosedUnmerged,
}

/// Observed open or merged pull request from the forge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgePullRequestState {
    pub number: u64,
    pub url: String,
    pub state: ForgePrState,
    pub head_branch: String,
    pub head_sha: String,
    pub base_branch: String,
    pub base_sha: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_commit_sha: Option<String>,
    /// True only when the merge commit has been independently verified on the accepted base.
    #[serde(default)]
    pub post_merge_verified: bool,
    pub full_change_set: BTreeMap<String, BlobChange>,
}

/// Status of a persisted publication receipt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PublicationReceiptStatus {
    Verified,
    Incomplete,
    Rejected,
}

/// Persisted publication receipt observed during reconciliation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicationReceiptRecord {
    pub receipt_id: String,
    pub branch: String,
    pub head_sha: String,
    pub base_sha: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_number: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    pub status: PublicationReceiptStatus,
}

/// Five canonical delivery classifications required by `#2616`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryDisposition {
    Unpublished,
    AlreadyRepresented,
    Superseded,
    Blocked,
    IndependentlyActionable,
}

/// Structured record for any delivery blocked by a single gate or owner conflict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockedDeliveryRecord {
    pub branch: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    pub owner: String,
    pub gate_code: String,
    pub reason: String,
    pub retry_condition: String,
}

/// Non-destructive recovery action recommended for a reconciled branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryActionKind {
    /// Authorized idempotent publication after live head/base/PR recheck.
    ResumePublication,
    /// Branch is unpublished and lacks fresh validation; run `decapod validate` first.
    RunValidationFirst,
    /// Exact substantive change is already represented by an open PR or canonical peer branch.
    /// Never authorizes merging, closing, or deleting branches.
    SuppressDuplicatePublication,
    /// Change is already merged into base and post-merge verified.
    RecordSupersededOrMerged,
    /// Merged PR exists but post-merge verification on accepted base is still required.
    VerifyPostMergeOnBase,
    /// Scoped blocking gate holds this delivery while independent work proceeds.
    HoldBlockedDelivery,
}

/// Per-branch reconciliation entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchRecoveryEntry {
    pub branch: String,
    pub head_sha: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    pub disposition: DeliveryDisposition,
    pub action: RecoveryActionKind,
    /// Always `false`: push banners never establish readiness.
    pub readiness_inferred_from_push_banner: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub represented_by_pr: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub represented_by_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comparison: Option<ChangeSetComparison>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_record: Option<BlockedDeliveryRecord>,
    pub preserves_signed_history: bool,
    /// Patch similarity alone NEVER authorizes branch deletion, PR closing, or auto-merge.
    pub authorizes_branch_deletion: bool,
    pub authorizes_pr_close: bool,
    pub authorizes_auto_merge: bool,
    pub post_merge_verification_required: bool,
    pub post_merge_verified: bool,
}

/// Input to [`reconcile_pushed_work`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushedWorkRecoveryRequest {
    pub acting_agent_id: String,
    pub base_branch: String,
    pub current_base_sha: String,
    #[serde(default)]
    pub live_claims: Vec<LiveTaskClaim>,
    #[serde(default)]
    pub remote_heads: Vec<RemoteBranchHead>,
    #[serde(default)]
    pub pull_requests: Vec<ForgePullRequestState>,
    #[serde(default)]
    pub publication_receipts: Vec<PublicationReceiptRecord>,
}

/// Deterministic recovery plan emitted by [`reconcile_pushed_work`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushedWorkRecoveryPlan {
    pub schema_version: String,
    pub acting_agent_id: String,
    pub base_branch: String,
    pub current_base_sha: String,
    pub entries: Vec<BranchRecoveryEntry>,
    pub actionable_branches: Vec<String>,
    pub blocked_deliveries: Vec<BlockedDeliveryRecord>,
    pub daemonless: bool,
    pub bypass_used: bool,
}

fn find_active_claim<'a>(
    claims: &'a [LiveTaskClaim],
    branch: &RemoteBranchHead,
) -> Option<&'a LiveTaskClaim> {
    claims.iter().find(|c| {
        c.lease_active
            && (c.branch == branch.branch
                || branch
                    .task_id
                    .as_deref()
                    .is_some_and(|tid| !tid.is_empty() && c.task_id == tid))
    })
}

fn is_branch_validated_for_exact_target(branch: &RemoteBranchHead, current_base_sha: &str) -> bool {
    matches!(
        &branch.validation_state,
        BranchValidationState::Validated {
            validated_head_sha,
            validated_base_sha,
            ..
        } if validated_head_sha == &branch.head_sha && validated_base_sha == current_base_sha
    ) && branch.gate_failures.is_empty()
}

fn is_valid_hex_sha(sha: &str) -> bool {
    matches!(sha.len(), 40 | 64) && sha.bytes().all(|b| b.is_ascii_hexdigit())
}

fn substantive_key(full: &BTreeMap<String, BlobChange>) -> Option<Vec<(String, BlobChange)>> {
    let (sub, _) = split_substantive_and_governance(full);
    if sub.is_empty() {
        None
    } else {
        Some(sub.into_iter().collect())
    }
}

/// Reconcile live task claims, remote heads, accepted base, open/merged PRs,
/// and publication receipts into a deterministic, non-destructive recovery plan.
pub fn reconcile_pushed_work(req: &PushedWorkRecoveryRequest) -> PushedWorkRecoveryPlan {
    let mut sorted_heads = req.remote_heads.clone();
    sorted_heads.sort_by(|a, b| a.branch.cmp(&b.branch));

    // Pre-select canonical winners among unpublished branches that carry identical
    // substantive change sets so strictly one branch per intended change becomes
    // independently actionable and peer duplicates are classified AlreadyRepresented.
    let mut duplicate_groups: BTreeMap<Vec<(String, BlobChange)>, Vec<usize>> = BTreeMap::new();
    for (idx, branch) in sorted_heads.iter().enumerate() {
        if let Some(key) = substantive_key(&branch.full_change_set) {
            duplicate_groups.entry(key).or_default().push(idx);
        }
    }

    let mut canonical_winner_by_group: BTreeMap<Vec<(String, BlobChange)>, usize> = BTreeMap::new();
    for (key, indices) in &duplicate_groups {
        if indices.len() <= 1 {
            continue;
        }
        let best = *indices
            .iter()
            .min_by_key(|&&idx| {
                let b = &sorted_heads[idx];
                let claim = find_active_claim(&req.live_claims, b);
                let foreign_owner = claim
                    .is_some_and(|c| c.owner_agent_id != req.acting_agent_id && c.lease_active);
                let validated_current =
                    is_branch_validated_for_exact_target(b, &req.current_base_sha);
                let owned_by_actor = claim.is_some_and(|c| c.owner_agent_id == req.acting_agent_id);
                let has_verified_receipt = req.publication_receipts.iter().any(|r| {
                    r.branch == b.branch
                        && r.head_sha == b.head_sha
                        && r.base_sha == req.current_base_sha
                        && r.status == PublicationReceiptStatus::Verified
                });
                (
                    foreign_owner,         // false (0) beats true (1)
                    !validated_current,    // true (0) beats false (1)
                    !has_verified_receipt, // true (0) beats false (1)
                    !owned_by_actor,       // true (0) beats false (1)
                    b.branch.as_str(),
                )
            })
            .expect("non-empty group");
        canonical_winner_by_group.insert(key.clone(), best);
    }

    let mut entries = Vec::with_capacity(sorted_heads.len());
    let mut actionable_branches = Vec::new();
    let mut blocked_deliveries = Vec::new();

    for (idx, branch) in sorted_heads.iter().enumerate() {
        let active_claim = find_active_claim(&req.live_claims, branch);
        let owner = active_claim.map(|c| c.owner_agent_id.clone());
        let preserves_signed_history =
            branch.has_signed_history || active_claim.is_some_and(|c| c.signed_history_required);

        // 1. Check if already represented/superseded by a merged PR (same branch or exact substantive change).
        let matching_merged_pr = req.pull_requests.iter().find(|pr| {
            pr.state == ForgePrState::Merged
                && pr.base_branch == req.base_branch
                && (pr.head_branch == branch.branch
                    || compare_change_sets(
                        &branch.base_sha,
                        &branch.full_change_set,
                        &pr.base_sha,
                        &pr.full_change_set,
                    )
                    .substantive_identical)
        });
        if let Some(merged_pr) = matching_merged_pr {
            let cmp = compare_change_sets(
                &branch.base_sha,
                &branch.full_change_set,
                &merged_pr.base_sha,
                &merged_pr.full_change_set,
            );
            let merge_sha_present = merged_pr
                .merge_commit_sha
                .as_deref()
                .is_some_and(is_valid_hex_sha);
            let post_merge_verified = merged_pr.post_merge_verified && merge_sha_present;
            let action = if post_merge_verified {
                RecoveryActionKind::RecordSupersededOrMerged
            } else {
                RecoveryActionKind::VerifyPostMergeOnBase
            };
            entries.push(BranchRecoveryEntry {
                branch: branch.branch.clone(),
                head_sha: branch.head_sha.clone(),
                task_id: branch.task_id.clone(),
                owner,
                disposition: DeliveryDisposition::Superseded,
                action,
                readiness_inferred_from_push_banner: false,
                represented_by_pr: Some(merged_pr.number),
                represented_by_branch: Some(merged_pr.head_branch.clone()),
                comparison: Some(cmp),
                blocked_record: None,
                preserves_signed_history,
                authorizes_branch_deletion: false,
                authorizes_pr_close: false,
                authorizes_auto_merge: false,
                post_merge_verification_required: !post_merge_verified,
                post_merge_verified,
            });
            continue;
        }

        // 2. Check if already represented by an open PR (same branch or exact substantive change).
        let matching_open_pr = req.pull_requests.iter().find(|pr| {
            pr.state == ForgePrState::Open
                && pr.base_branch == req.base_branch
                && (pr.head_branch == branch.branch
                    || compare_change_sets(
                        &branch.base_sha,
                        &branch.full_change_set,
                        &pr.base_sha,
                        &pr.full_change_set,
                    )
                    .substantive_identical)
        });
        if let Some(open_pr) = matching_open_pr {
            let cmp = compare_change_sets(
                &branch.base_sha,
                &branch.full_change_set,
                &open_pr.base_sha,
                &open_pr.full_change_set,
            );
            entries.push(BranchRecoveryEntry {
                branch: branch.branch.clone(),
                head_sha: branch.head_sha.clone(),
                task_id: branch.task_id.clone(),
                owner,
                disposition: DeliveryDisposition::AlreadyRepresented,
                action: RecoveryActionKind::SuppressDuplicatePublication,
                readiness_inferred_from_push_banner: false,
                represented_by_pr: Some(open_pr.number),
                represented_by_branch: Some(open_pr.head_branch.clone()),
                comparison: Some(cmp),
                blocked_record: None,
                preserves_signed_history,
                authorizes_branch_deletion: false,
                authorizes_pr_close: false,
                authorizes_auto_merge: false,
                post_merge_verification_required: false,
                post_merge_verified: false,
            });
            continue;
        }

        // 3. Check if this branch is a non-canonical duplicate of another pushed branch carrying
        // the exact same substantive change set (even across differing bases / governance files).
        if let Some(key) = substantive_key(&branch.full_change_set)
            && let Some(&winner_idx) = canonical_winner_by_group.get(&key)
            && winner_idx != idx
        {
            let winner = &sorted_heads[winner_idx];
            let cmp = compare_change_sets(
                &branch.base_sha,
                &branch.full_change_set,
                &winner.base_sha,
                &winner.full_change_set,
            );
            entries.push(BranchRecoveryEntry {
                branch: branch.branch.clone(),
                head_sha: branch.head_sha.clone(),
                task_id: branch.task_id.clone(),
                owner,
                disposition: DeliveryDisposition::AlreadyRepresented,
                action: RecoveryActionKind::SuppressDuplicatePublication,
                readiness_inferred_from_push_banner: false,
                represented_by_pr: None,
                represented_by_branch: Some(winner.branch.clone()),
                comparison: Some(cmp),
                blocked_record: None,
                preserves_signed_history,
                authorizes_branch_deletion: false,
                authorizes_pr_close: false,
                authorizes_auto_merge: false,
                post_merge_verification_required: false,
                post_merge_verified: false,
            });
            continue;
        }

        // 4. Respect active owners: another agent's active claim blocks takeover on this delivery.
        if let Some(claim) = active_claim
            && claim.owner_agent_id != req.acting_agent_id
        {
            let blocked = BlockedDeliveryRecord {
                branch: branch.branch.clone(),
                task_id: branch
                    .task_id
                    .clone()
                    .or_else(|| Some(claim.task_id.clone())),
                owner: claim.owner_agent_id.clone(),
                gate_code: "ACTIVE_OWNER_CONFLICT".to_string(),
                reason: format!(
                    "Active task claim '{}' is held by '{}'; recovery will not take over or mutate another owner's branch.",
                    claim.task_id, claim.owner_agent_id
                ),
                retry_condition:
                    "Wait for active owner to publish/release or complete a governed todo handoff."
                        .to_string(),
            };
            blocked_deliveries.push(blocked.clone());
            entries.push(BranchRecoveryEntry {
                branch: branch.branch.clone(),
                head_sha: branch.head_sha.clone(),
                task_id: blocked.task_id.clone(),
                owner,
                disposition: DeliveryDisposition::Blocked,
                action: RecoveryActionKind::HoldBlockedDelivery,
                readiness_inferred_from_push_banner: false,
                represented_by_pr: None,
                represented_by_branch: None,
                comparison: None,
                blocked_record: Some(blocked),
                preserves_signed_history,
                authorizes_branch_deletion: false,
                authorizes_pr_close: false,
                authorizes_auto_merge: false,
                post_merge_verification_required: false,
                post_merge_verified: false,
            });
            continue;
        }

        let effective_owner = owner.clone().unwrap_or_else(|| req.acting_agent_id.clone());

        // 5. Explicit failing gate remains blocking for this affected delivery only.
        if let Some(first_gate) = branch.gate_failures.first() {
            let blocked = BlockedDeliveryRecord {
                branch: branch.branch.clone(),
                task_id: branch.task_id.clone(),
                owner: effective_owner,
                gate_code: first_gate.gate_code.clone(),
                reason: first_gate.reason.clone(),
                retry_condition: first_gate.retry_condition.clone(),
            };
            blocked_deliveries.push(blocked.clone());
            entries.push(BranchRecoveryEntry {
                branch: branch.branch.clone(),
                head_sha: branch.head_sha.clone(),
                task_id: branch.task_id.clone(),
                owner,
                disposition: DeliveryDisposition::Blocked,
                action: RecoveryActionKind::HoldBlockedDelivery,
                readiness_inferred_from_push_banner: false,
                represented_by_pr: None,
                represented_by_branch: None,
                comparison: None,
                blocked_record: Some(blocked),
                preserves_signed_history,
                authorizes_branch_deletion: false,
                authorizes_pr_close: false,
                authorizes_auto_merge: false,
                post_merge_verification_required: false,
                post_merge_verified: false,
            });
            continue;
        }

        // 6. Check exact-head and exact-base validation proof (never infer from push banner!).
        match &branch.validation_state {
            BranchValidationState::Failed {
                gate_code,
                reason,
                retry_condition,
            } => {
                let blocked = BlockedDeliveryRecord {
                    branch: branch.branch.clone(),
                    task_id: branch.task_id.clone(),
                    owner: effective_owner,
                    gate_code: gate_code.clone(),
                    reason: reason.clone(),
                    retry_condition: retry_condition.clone(),
                };
                blocked_deliveries.push(blocked.clone());
                entries.push(BranchRecoveryEntry {
                    branch: branch.branch.clone(),
                    head_sha: branch.head_sha.clone(),
                    task_id: branch.task_id.clone(),
                    owner,
                    disposition: DeliveryDisposition::Blocked,
                    action: RecoveryActionKind::HoldBlockedDelivery,
                    readiness_inferred_from_push_banner: false,
                    represented_by_pr: None,
                    represented_by_branch: None,
                    comparison: None,
                    blocked_record: Some(blocked),
                    preserves_signed_history,
                    authorizes_branch_deletion: false,
                    authorizes_pr_close: false,
                    authorizes_auto_merge: false,
                    post_merge_verification_required: false,
                    post_merge_verified: false,
                });
            }
            BranchValidationState::Unvalidated => {
                // Even if `push_banner_observed == true`, branch remains Unpublished (NOT actionable).
                entries.push(BranchRecoveryEntry {
                    branch: branch.branch.clone(),
                    head_sha: branch.head_sha.clone(),
                    task_id: branch.task_id.clone(),
                    owner,
                    disposition: DeliveryDisposition::Unpublished,
                    action: RecoveryActionKind::RunValidationFirst,
                    readiness_inferred_from_push_banner: false,
                    represented_by_pr: None,
                    represented_by_branch: None,
                    comparison: None,
                    blocked_record: None,
                    preserves_signed_history,
                    authorizes_branch_deletion: false,
                    authorizes_pr_close: false,
                    authorizes_auto_merge: false,
                    post_merge_verification_required: false,
                    post_merge_verified: false,
                });
            }
            BranchValidationState::Validated {
                validated_head_sha,
                validated_base_sha,
                ..
            } => {
                if validated_head_sha != &branch.head_sha {
                    let blocked = BlockedDeliveryRecord {
                        branch: branch.branch.clone(),
                        task_id: branch.task_id.clone(),
                        owner: effective_owner,
                        gate_code: "STALE_VALIDATION_HEAD_MOVED".to_string(),
                        reason: format!(
                            "Validation receipt covers head '{}' but remote branch is at '{}'.",
                            validated_head_sha, branch.head_sha
                        ),
                        retry_condition:
                            "Run `decapod validate` against the exact current branch head SHA."
                                .to_string(),
                    };
                    blocked_deliveries.push(blocked.clone());
                    entries.push(BranchRecoveryEntry {
                        branch: branch.branch.clone(),
                        head_sha: branch.head_sha.clone(),
                        task_id: branch.task_id.clone(),
                        owner,
                        disposition: DeliveryDisposition::Blocked,
                        action: RecoveryActionKind::HoldBlockedDelivery,
                        readiness_inferred_from_push_banner: false,
                        represented_by_pr: None,
                        represented_by_branch: None,
                        comparison: None,
                        blocked_record: Some(blocked),
                        preserves_signed_history,
                        authorizes_branch_deletion: false,
                        authorizes_pr_close: false,
                        authorizes_auto_merge: false,
                        post_merge_verification_required: false,
                        post_merge_verified: false,
                    });
                } else if validated_base_sha != &req.current_base_sha {
                    let blocked = BlockedDeliveryRecord {
                        branch: branch.branch.clone(),
                        task_id: branch.task_id.clone(),
                        owner: effective_owner,
                        gate_code: "STALE_VALIDATION_BASE_MOVED".to_string(),
                        reason: format!(
                            "Validation receipt covers base '{}' but accepted base '{}' is now at '{}'.",
                            validated_base_sha, req.base_branch, req.current_base_sha
                        ),
                        retry_condition:
                            "Reconcile branch with current accepted base and re-run `decapod validate`."
                                .to_string(),
                    };
                    blocked_deliveries.push(blocked.clone());
                    entries.push(BranchRecoveryEntry {
                        branch: branch.branch.clone(),
                        head_sha: branch.head_sha.clone(),
                        task_id: branch.task_id.clone(),
                        owner,
                        disposition: DeliveryDisposition::Blocked,
                        action: RecoveryActionKind::HoldBlockedDelivery,
                        readiness_inferred_from_push_banner: false,
                        represented_by_pr: None,
                        represented_by_branch: None,
                        comparison: None,
                        blocked_record: Some(blocked),
                        preserves_signed_history,
                        authorizes_branch_deletion: false,
                        authorizes_pr_close: false,
                        authorizes_auto_merge: false,
                        post_merge_verification_required: false,
                        post_merge_verified: false,
                    });
                } else {
                    actionable_branches.push(branch.branch.clone());
                    entries.push(BranchRecoveryEntry {
                        branch: branch.branch.clone(),
                        head_sha: branch.head_sha.clone(),
                        task_id: branch.task_id.clone(),
                        owner,
                        disposition: DeliveryDisposition::IndependentlyActionable,
                        action: RecoveryActionKind::ResumePublication,
                        readiness_inferred_from_push_banner: false,
                        represented_by_pr: None,
                        represented_by_branch: None,
                        comparison: None,
                        blocked_record: None,
                        preserves_signed_history,
                        authorizes_branch_deletion: false,
                        authorizes_pr_close: false,
                        authorizes_auto_merge: false,
                        post_merge_verification_required: false,
                        post_merge_verified: false,
                    });
                }
            }
        }
    }

    PushedWorkRecoveryPlan {
        schema_version: PUSHED_WORK_RECOVERY_SCHEMA_VERSION.to_string(),
        acting_agent_id: req.acting_agent_id.clone(),
        base_branch: req.base_branch.clone(),
        current_base_sha: req.current_base_sha.clone(),
        entries,
        actionable_branches,
        blocked_deliveries,
        daemonless: true,
        bypass_used: false,
    }
}

/// Live pre-publication snapshot read back immediately before executing a resumed publication.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LivePublicationRecheck {
    pub current_head_sha: Option<String>,
    pub current_base_sha: String,
    pub full_change_set: BTreeMap<String, BlobChange>,
    pub existing_open_prs: Vec<ForgePullRequestState>,
    pub existing_merged_prs: Vec<ForgePullRequestState>,
}

/// Outcome for one independently actionable branch during idempotent resumption.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum ResumedPublicationOutcome {
    Published {
        branch: String,
        pr_number: u64,
        pr_url: String,
    },
    ReusedExistingPr {
        branch: String,
        pr_number: u64,
        pr_url: String,
    },
    SuppressedConcurrentDuplicate {
        branch: String,
        represented_by_pr: u64,
    },
    AlreadyMerged {
        branch: String,
        pr_number: u64,
        post_merge_verified: bool,
    },
    BlockedOnRecheck {
        record: BlockedDeliveryRecord,
    },
}

/// Resume authorized publications idempotently, rechecking exact head, base,
/// and concurrent open/merged PRs immediately before each publication.
///
/// A single failed recheck or publication gate blocks only its affected delivery
/// while independent actionable branches proceed.
pub fn resume_authorized_publications<FRecheck, FPublish>(
    plan: &PushedWorkRecoveryPlan,
    recheck: &mut FRecheck,
    publish: &mut FPublish,
) -> Vec<ResumedPublicationOutcome>
where
    FRecheck: FnMut(&str) -> Result<LivePublicationRecheck, DeliveryGateFailure>,
    FPublish: FnMut(&str, &str, &str) -> Result<(u64, String), DeliveryGateFailure>,
{
    let mut outcomes = Vec::new();

    for entry in &plan.entries {
        if entry.disposition != DeliveryDisposition::IndependentlyActionable {
            continue;
        }
        let owner = entry
            .owner
            .clone()
            .unwrap_or_else(|| plan.acting_agent_id.clone());

        let live = match recheck(&entry.branch) {
            Ok(live) => live,
            Err(gate) => {
                outcomes.push(ResumedPublicationOutcome::BlockedOnRecheck {
                    record: BlockedDeliveryRecord {
                        branch: entry.branch.clone(),
                        task_id: entry.task_id.clone(),
                        owner,
                        gate_code: gate.gate_code,
                        reason: gate.reason,
                        retry_condition: gate.retry_condition,
                    },
                });
                continue;
            }
        };

        // 1. Recheck exact head SHA before publication.
        if live.current_head_sha.as_deref() != Some(entry.head_sha.as_str()) {
            outcomes.push(ResumedPublicationOutcome::BlockedOnRecheck {
                record: BlockedDeliveryRecord {
                    branch: entry.branch.clone(),
                    task_id: entry.task_id.clone(),
                    owner,
                    gate_code: "HEAD_MOVED_BEFORE_PUBLICATION".to_string(),
                    reason: format!(
                        "Remote head for '{}' changed from '{}' to {:?} before publication.",
                        entry.branch, entry.head_sha, live.current_head_sha
                    ),
                    retry_condition:
                        "Fetch updated branch head, re-run `decapod validate`, and retry."
                            .to_string(),
                },
            });
            continue;
        }

        // 2. Recheck exact accepted base SHA before publication.
        if live.current_base_sha != plan.current_base_sha {
            outcomes.push(ResumedPublicationOutcome::BlockedOnRecheck {
                record: BlockedDeliveryRecord {
                    branch: entry.branch.clone(),
                    task_id: entry.task_id.clone(),
                    owner,
                    gate_code: "BASE_MOVED_BEFORE_PUBLICATION".to_string(),
                    reason: format!(
                        "Accepted base '{}' advanced from '{}' to '{}' before publication.",
                        plan.base_branch, plan.current_base_sha, live.current_base_sha
                    ),
                    retry_condition:
                        "Reconcile branch with moved accepted base, re-run `decapod validate`, and retry."
                            .to_string(),
                },
            });
            continue;
        }

        // 3. Check if already merged since reconciliation.
        if let Some(merged_pr) = live.existing_merged_prs.iter().find(|pr| {
            pr.state == ForgePrState::Merged
                && pr.base_branch == plan.base_branch
                && (pr.head_branch == entry.branch
                    || compare_change_sets(
                        &plan.current_base_sha,
                        &live.full_change_set,
                        &pr.base_sha,
                        &pr.full_change_set,
                    )
                    .substantive_identical)
        }) {
            let verified = merged_pr.post_merge_verified
                && merged_pr
                    .merge_commit_sha
                    .as_deref()
                    .is_some_and(is_valid_hex_sha);
            outcomes.push(ResumedPublicationOutcome::AlreadyMerged {
                branch: entry.branch.clone(),
                pr_number: merged_pr.number,
                post_merge_verified: verified,
            });
            continue;
        }

        // 4. Check concurrent PR creation for this exact branch -> idempotent reuse.
        if let Some(open_same) = live
            .existing_open_prs
            .iter()
            .find(|pr| pr.state == ForgePrState::Open && pr.head_branch == entry.branch)
        {
            outcomes.push(ResumedPublicationOutcome::ReusedExistingPr {
                branch: entry.branch.clone(),
                pr_number: open_same.number,
                pr_url: open_same.url.clone(),
            });
            continue;
        }

        // 5. Check concurrent PR creation on a peer branch carrying identical substantive change.
        if let Some(open_dup) = live.existing_open_prs.iter().find(|pr| {
            pr.state == ForgePrState::Open
                && pr.base_branch == plan.base_branch
                && compare_change_sets(
                    &plan.current_base_sha,
                    &live.full_change_set,
                    &pr.base_sha,
                    &pr.full_change_set,
                )
                .substantive_identical
        }) {
            outcomes.push(ResumedPublicationOutcome::SuppressedConcurrentDuplicate {
                branch: entry.branch.clone(),
                represented_by_pr: open_dup.number,
            });
            continue;
        }

        // 6. Execute authorized publication; any failure remains scoped to this branch only.
        match publish(&entry.branch, &entry.head_sha, &plan.current_base_sha) {
            Ok((pr_number, pr_url)) => {
                outcomes.push(ResumedPublicationOutcome::Published {
                    branch: entry.branch.clone(),
                    pr_number,
                    pr_url,
                });
            }
            Err(gate) => {
                outcomes.push(ResumedPublicationOutcome::BlockedOnRecheck {
                    record: BlockedDeliveryRecord {
                        branch: entry.branch.clone(),
                        task_id: entry.task_id.clone(),
                        owner,
                        gate_code: gate.gate_code,
                        reason: gate.reason,
                        retry_condition: gate.retry_condition,
                    },
                });
            }
        }
    }

    outcomes
}
