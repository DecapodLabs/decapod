//! Unified daemonless workspace & execution resource garbage collector (#2034).
//!
//! Single authoritative reclamation controller backing both `decapod workspace gc`
//! and `decapod workspace prune` (zero competing GC engines).
//!
//! Guarantees:
//! - Preserves PR #2072's O(1) normalized worktree path index (`HashMap<PathBuf, WorktreeInfo>`).
//! - Enforces durable generation-fenced ledger transitions:
//!   `Active -> MergedObserved -> CustodyReconciled -> ReclaimEligible -> Reclaimed`.
//! - Verifies PR merge via Git ancestry, `git cherry` patch-equivalence, or
//!   authenticated PR metadata (merge commit, squash, rebase) while failing closed
//!   on closed-unmerged, draft, fork collision, deleted unmerged branch, or offline
//!   unresolved state.
//! - Fixes the Cloud blind spot by consulting `CloudCustodyStore` & Cloud custody
//!   resolution; unresolved or offline Cloud state ALWAYS fails closed.
//! - Runs a full uniqueness & liveness preservation suite on BOTH linked worktrees
//!   and standalone clones (cwd, flock + `(dev, ino, birth/xattr)` identity, live
//!   containers/processes, dirty index/worktree, hidden index flags `ls-files -v`,
//!   submodules, stashes, extra local refs/tags, reflog-only unique commits, and
//!   ignored non-reproducible assets).
//! - `--force` NEVER bypasses identity, ownership, active custody, Cloud unresolved
//!   state, or unique unpublished work.
//! - Automatically reclaims finished task-scoped `BuildScratch` directories without
//!   waiting for PR merge.
//! - Bounded wall-clock budget and debounce state prevent timeout storms on 150+
//!   workspaces without introducing any background daemon.

use crate::core::bounded_process::{BoundedCommand, CONTROL_TIMEOUT};
use crate::core::cloud_workspace::{CloudCustodyRecord, CloudCustodyStore};
use crate::core::error::DecapodError;
use crate::core::workspace::{self, PrunedWorkspace, SkippedWorkspace, WorkspacePruneReport};
use crate::core::workspace_ledger::{
    self, ManagedResourceKind, ManagedResourceRecord, ManagedResourceState, MergeEvidence,
    MergeStrategy, ReclaimReceipt, TransitionPayload,
};
use crate::core::workspace_lifecycle::{self, cloud_lifecycle_dir, is_cloud_workspace_root};
use crate::core::workspace_storage::{self, is_owner_process_alive};
use crate::core::{container_runtime, fs_permissions, path_policy, time, todo};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const DEFAULT_BOUNDED_GC_BUDGET_MS: u64 = 1500;
pub const DEFAULT_GC_DEBOUNCE_SECONDS: u64 = 60;

/// Propodus `#299` transactional workspace custody retirement RPC names.
pub const WORKSPACE_RETIREMENT_CONTROL_OP: &str = "propodus_workspace_retirement_v1";
pub const WORKSPACE_RETIREMENT_READ_OP: &str = "propodus_workspace_retirement_get_v1";

/// Canonical Dactyl `0.24.0` (`#164`) authenticated forge pull-request merge observation.
pub type ForgeMergeObservation = dactyl_db::PullRequestObservation;

/// Authenticated PR metadata returned by a merge verification provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrMetadata {
    pub repo: String,
    pub number: u64,
    pub state: String,
    pub merged: bool,
    pub is_draft: bool,
    pub head_oid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_repo: Option<String>,
    pub base_ref: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_commit_oid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observation_digest: Option<String>,
}

/// Pluggable authenticated PR metadata provider (real `gh` API or deterministic test double).
pub trait PrMergeProvider {
    fn lookup_pr(
        &self,
        repo_slug: &str,
        branch: &str,
        head_oid: &str,
    ) -> Result<Option<PrMetadata>, DecapodError>;
}

/// Retirement target returned by Propodus `#299` `propodus_workspace_retirement_get_v1`
/// when a Cloud workspace is confirmed `reclaim_eligible` with `fence_revoked = true`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudRetirementReceiptTarget {
    pub project_id: String,
    pub retirement_id: String,
    pub record_version: i64,
}

/// Resolution result for Cloud repository custody verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloudCustodyStatus {
    ActiveHeld { custody_id: String },
    PendingOperation { operation_id: String },
    Released,
    ReleasedWithRetirement(CloudRetirementReceiptTarget),
    Unresolved(String),
}

/// Pluggable Cloud custody resolver (fail-closed by default when offline/unresolved).
pub trait CloudCustodyResolver {
    fn resolve_custody(
        &self,
        main_repo: &Path,
        workspace_path: &Path,
        record: Option<&CloudCustodyRecord>,
    ) -> CloudCustodyStatus;

    /// Optional callback invoked after local Cloud checkout reclamation completes,
    /// recording a privacy-sanitized receipt back to Propodus `#299`
    /// `propodus_workspace_retirement_v1` (`action = "record_reclaim_receipt"`).
    fn record_reclaim_receipt(
        &self,
        _target: &CloudRetirementReceiptTarget,
        _receipt: &dactyl_db::CleanupEffectReceipt,
        _removed_worktree: bool,
        _removed_branch: bool,
    ) -> Result<(), DecapodError> {
        Ok(())
    }
}

/// Live Propodus `#299` Cloud workspace custody retirement resolver backed by
/// [`crate::core::cloud_proof::ProofControlTransport`].
///
/// Strictly fail-closed when remote custody is unavailable, unretired, pending,
/// or blocked by an active successor workstream; never touches local SQLite.
pub struct PropodusWorkspaceRetirementResolver<'a> {
    transport: &'a dyn crate::core::cloud_proof::ProofControlTransport,
    project_id: String,
}

impl<'a> PropodusWorkspaceRetirementResolver<'a> {
    pub fn new(
        transport: &'a dyn crate::core::cloud_proof::ProofControlTransport,
        project_id: impl Into<String>,
    ) -> Self {
        Self {
            transport,
            project_id: project_id.into(),
        }
    }
}

impl CloudCustodyResolver for PropodusWorkspaceRetirementResolver<'_> {
    fn resolve_custody(
        &self,
        _main_repo: &Path,
        _workspace_path: &Path,
        record: Option<&CloudCustodyRecord>,
    ) -> CloudCustodyStatus {
        let Some(rec) = record else {
            return CloudCustodyStatus::Unresolved(
                "cloud_state_unresolved: missing local Cloud custody binding; refusing to assume workspace retirement".to_string(),
            );
        };
        if let Some(op_id) = rec.pending_operation_id.as_ref() {
            return CloudCustodyStatus::PendingOperation {
                operation_id: op_id.clone(),
            };
        }
        if let Some(pending_custody) = rec.pending_custody_id.as_ref() {
            return CloudCustodyStatus::PendingOperation {
                operation_id: pending_custody.clone(),
            };
        }

        let payload = serde_json::json!({
            "version": 1,
            "action": "list_gc_candidates",
            "project_id": self.project_id,
            "state_filter": "all",
            "workspace_id": rec.workspace_id,
            "task_id": rec.task_id,
            "limit": 10,
        });
        let resp = match self
            .transport
            .read_control(WORKSPACE_RETIREMENT_READ_OP, &payload)
        {
            Ok(v) => v,
            Err(err) => {
                return CloudCustodyStatus::Unresolved(format!(
                    "cloud_state_unresolved: {WORKSPACE_RETIREMENT_READ_OP} failed ({}): {}",
                    err.code, err.detail
                ));
            }
        };
        let Some(items) = resp.get("items").and_then(|v| v.as_array()) else {
            return CloudCustodyStatus::Unresolved(format!(
                "cloud_state_unresolved: malformed {WORKSPACE_RETIREMENT_READ_OP} response"
            ));
        };
        let matching = items.iter().find(|item| {
            item.get("workspace_id").and_then(|v| v.as_str()) == Some(rec.workspace_id.as_str())
                && item.get("task_id").and_then(|v| v.as_str()) == Some(rec.task_id.as_str())
                && item.get("custody_id").and_then(|v| v.as_str()) == Some(rec.custody_id.as_str())
        });
        let Some(row) = matching else {
            return CloudCustodyStatus::Unresolved(format!(
                "cloud_state_unresolved: no Propodus retirement record exists for workspace {} custody {}",
                rec.workspace_id, rec.custody_id
            ));
        };
        let state = row.get("state").and_then(|v| v.as_str()).unwrap_or("");
        let eligibility = row
            .get("eligibility_status")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let fence_revoked = row
            .get("fence_revoked")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        if eligibility == "blocked_successor_active" {
            return CloudCustodyStatus::ActiveHeld {
                custody_id: format!("successor_workstream_active:{}", rec.workspace_id),
            };
        }
        if state == "reclaimed" {
            return CloudCustodyStatus::Released;
        }
        if state == "reclaim_eligible" && eligibility == "eligible" && fence_revoked {
            let Some(retirement_id) = row
                .get("retirement_id")
                .and_then(|v| v.as_str())
                .map(str::to_string)
            else {
                return CloudCustodyStatus::Unresolved(
                    "cloud_state_unresolved: retirement_id missing from Propodus response"
                        .to_string(),
                );
            };
            let Some(record_version) = row.get("record_version").and_then(|v| v.as_i64()) else {
                return CloudCustodyStatus::Unresolved(
                    "cloud_state_unresolved: record_version missing from Propodus response"
                        .to_string(),
                );
            };
            return CloudCustodyStatus::ReleasedWithRetirement(CloudRetirementReceiptTarget {
                project_id: self.project_id.clone(),
                retirement_id,
                record_version,
            });
        }
        CloudCustodyStatus::ActiveHeld {
            custody_id: format!(
                "{} (state={state}, eligibility={eligibility}, fence_revoked={fence_revoked})",
                rec.custody_id
            ),
        }
    }

    fn record_reclaim_receipt(
        &self,
        target: &CloudRetirementReceiptTarget,
        receipt: &dactyl_db::CleanupEffectReceipt,
        removed_worktree: bool,
        removed_branch: bool,
    ) -> Result<(), DecapodError> {
        let idempotency_key = format!(
            "reclaim-{}-v{}",
            target.retirement_id, target.record_version
        );
        let _ = submit_cloud_reclaim_receipt(
            self.transport,
            target,
            &idempotency_key,
            receipt,
            removed_worktree,
            removed_branch,
        )?;
        Ok(())
    }
}

/// Submit a privacy-sanitized cleanup receipt to Propodus `#299`
/// `propodus_workspace_retirement_v1` (`action = "record_reclaim_receipt"`).
pub fn submit_cloud_reclaim_receipt(
    transport: &dyn crate::core::cloud_proof::ProofControlTransport,
    target: &CloudRetirementReceiptTarget,
    idempotency_key: &str,
    receipt: &dactyl_db::CleanupEffectReceipt,
    removed_worktree: bool,
    removed_branch: bool,
) -> Result<serde_json::Value, DecapodError> {
    receipt.validate().map_err(|e| {
        DecapodError::ValidationError(format!(
            "WORKSPACE_CLEANUP_RECEIPT_INVALID: cannot submit invalid receipt: {e}"
        ))
    })?;
    let outcome = match receipt.outcome {
        dactyl_db::CleanupEffectOutcome::CompletedVerified
        | dactyl_db::CleanupEffectOutcome::AlreadyAbsentIdempotent => "reclaimed",
        dactyl_db::CleanupEffectOutcome::PartialEffect => "partial",
        _ => "unknown",
    };
    let summary = workspace_ledger::sanitized_reclaim_summary(
        receipt,
        "workspace_gc",
        removed_worktree,
        removed_branch,
        true,
        0,
    );
    let payload = serde_json::json!({
        "version": 1,
        "action": "record_reclaim_receipt",
        "project_id": target.project_id,
        "idempotency_key": idempotency_key,
        "retirement_id": target.retirement_id,
        "expected_record_version": target.record_version,
        "outcome": outcome,
        "reclaim_receipt_digest": receipt.effect_digest,
        "reclaim_summary": summary,
    });
    transport
        .write_control(WORKSPACE_RETIREMENT_CONTROL_OP, &payload)
        .map_err(|err| err.to_decapod_error(Some(idempotency_key)))
}

struct GitHubCliMergeProvider {
    root: PathBuf,
    deadline: Option<Instant>,
    resolved: std::sync::OnceLock<Option<(String, String)>>,
}

impl GitHubCliMergeProvider {
    fn new(root: PathBuf, deadline: Option<Instant>) -> Self {
        Self {
            root,
            deadline,
            resolved: std::sync::OnceLock::new(),
        }
    }

    fn resolve(&self) -> Option<&(String, String)> {
        self.resolved
            .get_or_init(|| {
                let identity = crate::core::repo_identity::resolve_repository_identity(&self.root)
                    .ok()
                    .filter(|identity| {
                        identity
                            .owner
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                            && identity.repository.bytes().all(|byte| {
                                byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')
                            })
                    })?;
                let base_branch = workspace::resolve_base_branch(&self.root, None);
                Some((identity.canonical_name, base_branch))
            })
            .as_ref()
    }
}

impl PrMergeProvider for GitHubCliMergeProvider {
    fn lookup_pr(
        &self,
        repo_slug: &str,
        branch: &str,
        head_oid: &str,
    ) -> Result<Option<PrMetadata>, DecapodError> {
        let unavailable = || {
            DecapodError::ValidationError(
                "GitHub CLI could not verify the exact standalone checkout merge".into(),
            )
        };
        if self
            .deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            return Err(unavailable());
        }
        let Some((repository, base_branch)) = self.resolve() else {
            return Ok(None);
        };
        if !repo_slug.eq_ignore_ascii_case(repository) {
            return Ok(None);
        }
        let timeout = self
            .deadline
            .map(|deadline| deadline.saturating_duration_since(Instant::now()))
            .unwrap_or(Duration::from_secs(5))
            .min(Duration::from_secs(5));
        if timeout.is_zero() {
            return Err(unavailable());
        }
        let output = Command::new("gh")
            .current_dir(&self.root)
            .env("GH_PROMPT_DISABLED", "1")
            .env("GH_PAGER", "cat")
            .env_remove("GH_FORCE_TTY")
            .env_remove("GH_DEBUG")
            .env_remove("DEBUG")
            .args([
                "pr", "list", "--repo", &format!("github.com/{repository}"),
                "--head", branch, "--base", base_branch, "--state", "merged",
                "--limit", "25", "--json",
                "number,url,state,isDraft,isCrossRepository,baseRefName,headRefName,headRefOid,headRepository,mergeCommit,mergedAt",
            ])
            .bounded_output(timeout)
            .map_err(|_| unavailable())?;
        if !output.status.success() {
            return Err(unavailable());
        }
        let payload = crate::core::json::unique_value(&output.stdout).map_err(|_| unavailable())?;
        let mut matches = payload
            .as_array()
            .ok_or_else(unavailable)?
            .iter()
            .filter(|pr| pr["headRefName"] == branch && pr["headRefOid"] == head_oid);
        let Some(pr) = matches.next() else {
            return Ok(None);
        };
        let number = pr["number"]
            .as_u64()
            .filter(|number| *number != 0)
            .ok_or_else(unavailable)?;
        let head_repo = pr["headRepository"]["nameWithOwner"]
            .as_str()
            .ok_or_else(unavailable)?;
        let merge_commit = pr["mergeCommit"]["oid"].as_str().ok_or_else(unavailable)?;
        let merged_at = pr["mergedAt"]
            .as_str()
            .filter(|value| !value.is_empty())
            .ok_or_else(unavailable)?;
        let url = format!("https://github.com/{repository}/pull/{number}");
        if matches.next().is_some()
            || pr["state"] != "MERGED"
            || pr["isDraft"] != false
            || pr["isCrossRepository"] != false
            || pr["baseRefName"] != base_branch.as_str()
            || !head_repo.eq_ignore_ascii_case(repository)
            || !pr["url"]
                .as_str()
                .is_some_and(|value| value.eq_ignore_ascii_case(&url))
            || !matches!(merge_commit.len(), 40 | 64)
            || !merge_commit.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(unavailable());
        }
        Ok(Some(PrMetadata {
            repo: repository.clone(),
            number,
            state: "MERGED".into(),
            merged: true,
            is_draft: false,
            head_oid: head_oid.into(),
            head_repo: Some(head_repo.into()),
            base_ref: base_branch.clone(),
            merge_commit_oid: Some(merge_commit.into()),
            merged_at: Some(merged_at.into()),
            observation_digest: Some(format!("sha256:{:x}", Sha256::digest(output.stdout))),
        }))
    }
}

/// Authenticated GitHub forge merge provider backed by Dactyl `0.24.0`
/// [`dactyl_db::ForgeObservationClient`].
#[cfg(any(feature = "supabase-cloud", feature = "cloud"))]
pub struct DactylForgeMergeProvider {
    client: dactyl_db::ForgeObservationClient,
    repository: dactyl_db::RepositoryIdentity,
    base_branch: String,
}

#[cfg(any(feature = "supabase-cloud", feature = "cloud"))]
impl DactylForgeMergeProvider {
    pub fn new(
        client: dactyl_db::ForgeObservationClient,
        repository: dactyl_db::RepositoryIdentity,
        base_branch: impl Into<String>,
    ) -> Result<Self, DecapodError> {
        repository
            .validate()
            .map_err(|e| DecapodError::ValidationError(format!("FORGE_REPOSITORY_INVALID: {e}")))?;
        Ok(Self {
            client,
            repository,
            base_branch: base_branch.into(),
        })
    }

    pub fn observe_branch_merge(
        &self,
        branch: &str,
        head_oid: &str,
    ) -> Result<ForgeMergeObservation, DecapodError> {
        let query = dactyl_db::PullRequestObservationQuery::by_head_ref(
            self.repository.clone(),
            branch.to_string(),
        )
        .with_base_ref(self.base_branch.clone())
        .with_candidate_sha(head_oid.to_string())
        .with_merge_commit_inspection(true);
        self.client.observe_pull_request(&query).map_err(|e| {
            DecapodError::ValidationError(format!("FORGE_OBSERVATION_UNAVAILABLE: {e}"))
        })
    }
}

#[cfg(any(feature = "supabase-cloud", feature = "cloud"))]
impl PrMergeProvider for DactylForgeMergeProvider {
    fn lookup_pr(
        &self,
        _repo_slug: &str,
        branch: &str,
        head_oid: &str,
    ) -> Result<Option<PrMetadata>, DecapodError> {
        let obs = self.observe_branch_merge(branch, head_oid)?;
        obs.validate().map_err(|e| {
            DecapodError::ValidationError(format!("FORGE_OBSERVATION_INVALID: {e}"))
        })?;
        if !obs.authenticated_observation || obs.state.is_unknown() || obs.unknown_reason.is_some()
        {
            return Err(DecapodError::ValidationError(format!(
                "FORGE_OBSERVATION_UNVERIFIED: authenticated={} state={:?} reason={:?}",
                obs.authenticated_observation, obs.state, obs.unknown_reason
            )));
        }
        if obs.has_same_name_check_collision() {
            return Err(DecapodError::ValidationError(
                "FORGE_CHECK_COLLISION: duplicate check-run names detected on head commit".into(),
            ));
        }
        let Some(number) = obs.pr_number else {
            return Ok(None);
        };
        let state = match obs.state {
            dactyl_db::MergeObservationState::Merged => "MERGED",
            dactyl_db::MergeObservationState::Draft | dactyl_db::MergeObservationState::Open => {
                "OPEN"
            }
            dactyl_db::MergeObservationState::ClosedUnmerged => "CLOSED",
            dactyl_db::MergeObservationState::Unknown => "UNKNOWN",
        };
        Ok(Some(PrMetadata {
            repo: obs.repository.full_name(),
            number,
            state: state.to_string(),
            merged: obs.state.is_confirmed_merged(),
            is_draft: obs.state == dactyl_db::MergeObservationState::Draft,
            head_oid: obs.head_sha.unwrap_or_default(),
            // The normalized Dactyl observation names the destination repository.
            // Standalone reclamation additionally requires the source repository.
            head_repo: None,
            base_ref: obs.base_ref.unwrap_or_default(),
            merge_commit_oid: obs.merge_commit_sha,
            merged_at: obs.merged_at,
            observation_digest: Some(obs.observation_digest),
        }))
    }
}

/// Strictly validate a Dactyl `0.24.0` [`ForgeMergeObservation`] against repository,
/// head commit SHA, base branch, and authentication invariants (fail-closed on
/// unverified hints, stale caches, fork moves, check collisions, or unknown state).
pub fn validate_forge_observation(
    obs: &ForgeMergeObservation,
    expected_repo: &str,
    expected_head_oid: &str,
    expected_base_branch: &str,
) -> MergeVerification {
    if let Err(err) = obs.validate() {
        return MergeVerification::Unavailable(format!("forge_observation_invalid: {err}"));
    }
    if !obs.authenticated_observation {
        return MergeVerification::Unavailable(format!(
            "unauthenticated_forge_observation: reason={:?}",
            obs.unknown_reason
        ));
    }
    if obs.state.is_unknown() || obs.unknown_reason.is_some() {
        return MergeVerification::Unavailable(format!(
            "forge_observation_unknown: reason={:?} detail={:?}",
            obs.unknown_reason, obs.unknown_detail
        ));
    }
    if obs.has_same_name_check_collision() {
        return MergeVerification::Unavailable(
            "forge_check_name_collision: ambiguous required check run identity".to_string(),
        );
    }
    let observed_repo = obs.repository.full_name();
    if !observed_repo.eq_ignore_ascii_case(expected_repo) {
        return MergeVerification::NotMerged(format!(
            "forge_repo_mismatch: expected {expected_repo}, observed {observed_repo}"
        ));
    }
    match obs.state {
        dactyl_db::MergeObservationState::Draft => {
            return MergeVerification::NotMerged("forge_pr_is_draft".to_string());
        }
        dactyl_db::MergeObservationState::Open => {
            return MergeVerification::NotMerged("forge_pr_is_open".to_string());
        }
        dactyl_db::MergeObservationState::ClosedUnmerged => {
            return MergeVerification::NotMerged("forge_pr_closed_unmerged".to_string());
        }
        dactyl_db::MergeObservationState::Unknown => {
            return MergeVerification::Unavailable("forge_observation_unknown".to_string());
        }
        dactyl_db::MergeObservationState::Merged => {}
    }
    if obs
        .head_sha
        .as_deref()
        .is_none_or(|sha| !sha.eq_ignore_ascii_case(expected_head_oid))
    {
        return MergeVerification::NotMerged(format!(
            "forge_head_sha_mismatch: expected {expected_head_oid}, observed {:?}",
            obs.head_sha
        ));
    }
    if obs
        .expected_candidate_sha
        .as_deref()
        .is_some_and(|sha| !sha.eq_ignore_ascii_case(expected_head_oid))
    {
        return MergeVerification::NotMerged(format!(
            "forge_candidate_sha_mismatch: expected {expected_head_oid}, observed {:?}",
            obs.expected_candidate_sha
        ));
    }
    if obs.base_ref.as_deref() != Some(expected_base_branch) {
        return MergeVerification::NotMerged(format!(
            "forge_base_ref_mismatch: expected {expected_base_branch}, observed {:?}",
            obs.base_ref
        ));
    }
    let strategy = match obs.merge_method {
        dactyl_db::MergeMethodObserved::MergeCommit => MergeStrategy::MergeCommit,
        dactyl_db::MergeMethodObserved::Squash => MergeStrategy::Squash,
        dactyl_db::MergeMethodObserved::Rebase => MergeStrategy::Rebase,
        dactyl_db::MergeMethodObserved::Unknown => MergeStrategy::Unknown,
    };
    MergeVerification::Verified(MergeEvidence {
        repo: observed_repo,
        pr_number: obs.pr_number,
        head_oid: expected_head_oid.to_string(),
        base_branch: expected_base_branch.to_string(),
        base_oid: obs.base_sha.clone().unwrap_or_default(),
        merge_commit_oid: obs.merge_commit_sha.clone(),
        strategy,
        patch_equivalence: true,
        observed_at: obs.merged_at.clone().unwrap_or_else(time::now_epoch_z),
        source: "dactyl_forge_observation_v1".to_string(),
        forge_observation_digest: Some(obs.observation_digest.clone()),
    })
}

/// Verify a candidate checkout against a Dactyl `0.24.0` [`ForgeMergeObservation`]
/// PLUS local Git base ancestry and patch-equivalence proof.
pub fn verify_merge_with_forge_observation(
    main_repo: &Path,
    candidate_dir: &Path,
    head_oid: &str,
    base_branch: &str,
    observation: &ForgeMergeObservation,
) -> MergeVerification {
    let expected_repo = observation.repository.full_name();
    let validated = validate_forge_observation(observation, &expected_repo, head_oid, base_branch);
    let MergeVerification::Verified(mut evidence) = validated else {
        return validated;
    };
    let protected_base_oids = collect_verified_base_oids(main_repo, base_branch);
    let Some((_, primary_base_oid)) = protected_base_oids.first() else {
        return MergeVerification::Unavailable(format!(
            "cannot resolve verified local base commit for {base_branch}"
        ));
    };
    let Some(merge_commit) = evidence.merge_commit_oid.as_deref() else {
        return MergeVerification::NotMerged("forge_missing_merge_commit_sha".to_string());
    };
    if !git_is_ancestor(main_repo, merge_commit, primary_base_oid) {
        return MergeVerification::Unavailable(format!(
            "forge merge commit {merge_commit} not yet in local base {primary_base_oid}"
        ));
    }
    if !verify_squash_or_merge_patch_equivalence(
        main_repo,
        candidate_dir,
        base_branch,
        primary_base_oid,
        head_oid,
        merge_commit,
    ) {
        return MergeVerification::NotMerged(format!(
            "patch_equivalence_failed: local head {head_oid} differs from merge commit {merge_commit}"
        ));
    }
    evidence.base_oid = primary_base_oid.clone();
    MergeVerification::Verified(evidence)
}

/// Retire a ledger-registered `BuildScratch` directory using Dactyl `0.24.0`'s
/// [`dactyl_db::LocalScratchDriver`] and return a privacy-sanitized [`dactyl_db::CleanupEffectReceipt`].
pub fn retire_scratch_via_dactyl_driver(
    rec: &ManagedResourceRecord,
    trigger_observation_digest: Option<&str>,
) -> Result<dactyl_db::CleanupEffectReceipt, DecapodError> {
    let parent = rec
        .canonical_path
        .parent()
        .ok_or_else(|| {
            DecapodError::ValidationError(
                "WORKSPACE_SCRATCH_INVALID_ROOT: scratch directory has no parent".into(),
            )
        })?
        .canonicalize()
        .map_err(DecapodError::IoError)?;
    let driver = dactyl_db::LocalScratchDriver::new(vec![parent.clone()]).map_err(|e| {
        DecapodError::ValidationError(format!("DACTYL_SCRATCH_DRIVER_INIT_FAILED: {e}"))
    })?;
    let ownership = workspace_ledger::ownership_tag_for_record(rec);
    let target = dactyl_db::CleanupTarget {
        backend: dactyl_db::RunnerBackendKind::LocalScratchFs,
        store_scope: dactyl_db::RunnerStoreScope::HostFs,
        target_kind: dactyl_db::CleanupTargetKind::ScratchDirectory,
        target_id: rec.canonical_path.to_string_lossy().to_string(),
        ownership,
        authorized_root: Some(parent.to_string_lossy().to_string()),
    };
    let mut req = dactyl_db::RunnerCleanupRequest::new(
        target,
        format!("workspace.gc.{}", rec.owner.repo_id),
        crate::core::ulid::new_ulid(),
        "attempt-1",
        "decapod.workspace_gc",
        "policy:decapod.workspace_gc.v1",
        time::now_epoch_z(),
        format!("decapod:{}", crate::current_agent_id()),
    );
    if let Some(digest) = trigger_observation_digest {
        req = req.with_trigger_observation_digest(digest);
    }
    let raw_receipt = dactyl_db::retire_owned_resource(&driver, &req)
        .map_err(|e| DecapodError::ValidationError(format!("DACTYL_SCRATCH_RETIRE_FAILED: {e}")))?;
    if !matches!(
        raw_receipt.outcome,
        dactyl_db::CleanupEffectOutcome::CompletedVerified
            | dactyl_db::CleanupEffectOutcome::AlreadyAbsentIdempotent
    ) {
        return Err(DecapodError::ValidationError(format!(
            "DACTYL_SCRATCH_RETIRE_REFUSED: outcome={:?} reason={:?}",
            raw_receipt.outcome, raw_receipt.reason_code
        )));
    }
    let physical = raw_receipt
        .reclaimed
        .host_reclaimed_bytes
        .or(raw_receipt.pre_state.physical_bytes)
        .unwrap_or(0);
    let logical = raw_receipt
        .reclaimed
        .logical_bytes_removed
        .or(raw_receipt.pre_state.logical_bytes)
        .unwrap_or(physical);
    // Seal a privacy-sanitized receipt with opaque hashed resource_id (zero raw host paths!).
    workspace_ledger::build_sanitized_cleanup_receipt(
        Some(rec),
        &rec.resource_id,
        dactyl_db::RunnerBackendKind::LocalScratchFs,
        dactyl_db::RunnerStoreScope::HostFs,
        dactyl_db::CleanupTargetKind::ScratchDirectory,
        raw_receipt.outcome,
        raw_receipt
            .reason_code
            .as_deref()
            .unwrap_or("build_scratch_finished"),
        physical,
        logical,
        trigger_observation_digest.map(str::to_string),
        raw_receipt.independent_readback_performed,
        raw_receipt.stop_before_delete_verified,
    )
}

/// Retire an owned workspace container through Dactyl `0.24.0`'s native
/// [`dactyl_db::DockerDriver`], [`dactyl_db::PodmanDriver`], or [`dactyl_db::AppleContainerDriver`].
pub fn retire_container_via_dactyl_driver(
    runtime: &str,
    container_ref: &str,
    ownership: dactyl_db::OwnershipTag,
    trigger_observation_digest: Option<&str>,
) -> Result<dactyl_db::CleanupEffectReceipt, DecapodError> {
    let (backend, store_scope, driver): (
        dactyl_db::RunnerBackendKind,
        dactyl_db::RunnerStoreScope,
        Box<dyn dactyl_db::RunnerBackendDriver>,
    ) = match runtime {
        "docker" => (
            dactyl_db::RunnerBackendKind::Docker,
            dactyl_db::RunnerStoreScope::DockerDefault,
            Box::new(dactyl_db::DockerDriver::new()),
        ),
        "podman" => {
            #[cfg(unix)]
            let scope = dactyl_db::RunnerStoreScope::PodmanRootless {
                uid: unsafe { libc::geteuid() },
            };
            #[cfg(not(unix))]
            let scope = dactyl_db::RunnerStoreScope::PodmanRootful;
            (
                dactyl_db::RunnerBackendKind::Podman,
                scope,
                Box::new(dactyl_db::PodmanDriver::new()),
            )
        }
        "apple" | "apple_container" | "container" => (
            dactyl_db::RunnerBackendKind::AppleContainer,
            dactyl_db::RunnerStoreScope::AppleContainerUser,
            Box::new(dactyl_db::AppleContainerDriver::new()),
        ),
        other => {
            return Err(DecapodError::ValidationError(format!(
                "DACTYL_CONTAINER_BACKEND_UNSUPPORTED: unsupported runtime {other:?}"
            )));
        }
    };
    let target = dactyl_db::CleanupTarget {
        backend,
        store_scope,
        target_kind: dactyl_db::CleanupTargetKind::Container,
        target_id: container_ref.to_string(),
        ownership,
        authorized_root: None,
    };
    let mut req = dactyl_db::RunnerCleanupRequest::new(
        target,
        "workspace.gc.container",
        crate::core::ulid::new_ulid(),
        "attempt-1",
        "decapod.workspace_gc",
        "policy:decapod.workspace_gc.v1",
        time::now_epoch_z(),
        format!("decapod:{}", crate::current_agent_id()),
    );
    if let Some(digest) = trigger_observation_digest {
        req = req.with_trigger_observation_digest(digest);
    }
    dactyl_db::retire_owned_resource(driver.as_ref(), &req)
        .map_err(|e| DecapodError::ValidationError(format!("DACTYL_CONTAINER_RETIRE_FAILED: {e}")))
}

/// Default fail-closed Cloud custody resolver.
pub struct DefaultCloudCustodyResolver;

impl CloudCustodyResolver for DefaultCloudCustodyResolver {
    fn resolve_custody(
        &self,
        _main_repo: &Path,
        _workspace_path: &Path,
        record: Option<&CloudCustodyRecord>,
    ) -> CloudCustodyStatus {
        match record {
            Some(rec) => {
                if let Some(op_id) = rec.pending_operation_id.as_ref() {
                    return CloudCustodyStatus::PendingOperation {
                        operation_id: op_id.clone(),
                    };
                }
                if let Some(pending_custody) = rec.pending_custody_id.as_ref() {
                    return CloudCustodyStatus::PendingOperation {
                        operation_id: pending_custody.clone(),
                    };
                }
                CloudCustodyStatus::Unresolved(format!(
                    "cloud_state_unresolved: hosted custody {} for task {} cannot be verified as released offline; preserving workspace",
                    rec.custody_id, rec.task_id
                ))
            }
            None => CloudCustodyStatus::Unresolved(
                "cloud_state_unresolved: hosted custody state unavailable offline; refusing to assume no active Cloud claims".to_string(),
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeVerification {
    Verified(MergeEvidence),
    NotMerged(String),
    Unavailable(String),
}

#[derive(Debug, Clone)]
pub struct GcOptions {
    /// When true, compute exact reclamation decisions without mutating disk or ledger.
    pub dry_run: bool,
    /// Explicit `--force` flag. NEVER bypasses identity, ownership, custody,
    /// Cloud unresolved state, or unique unpublished work.
    pub force: bool,
    /// Include finished task-scoped `BuildScratch` directories in reclamation.
    pub include_scratch: bool,
    /// Include explicit operator backfill plan for pre-receipt `LegacyUnverified` directories.
    pub legacy_plan: bool,
    /// Optional `YYYY-MM-DD` cutoff: only consider candidates modified on or before this UTC date.
    pub before_date: Option<String>,
    /// Optional wall-clock budget for bounded execution.
    pub max_wall_clock: Option<Duration>,
    /// Optional maximum candidate evaluations per pass.
    pub max_candidates: Option<usize>,
    /// Optional explicit process working directory (for testing CWD protection).
    pub process_dir: Option<PathBuf>,
    /// Trigger label recorded in receipts & reports.
    pub trigger: String,
    /// Optional custom Cloud custody store override (for tests).
    pub cloud_custody_store: Option<CloudCustodyStore>,
}

impl Default for GcOptions {
    fn default() -> Self {
        Self {
            dry_run: true,
            force: false,

            include_scratch: true,
            legacy_plan: false,
            before_date: None,
            max_wall_clock: None,
            max_candidates: None,
            process_dir: None,
            trigger: "workspace.gc".to_string(),
            cloud_custody_store: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReclaimedResourceSummary {
    pub path: String,
    pub kind: String,
    pub reason: String,
    pub physical_bytes: u64,
    pub apparent_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup_effect_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_strategy: Option<MergeStrategy>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyBackfillEntry {
    pub path: String,
    pub detected_kind: String,
    pub state: ManagedResourceState,
    pub physical_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub has_uncommitted_or_unique_work: bool,
    pub operator_steps: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GcReport {
    pub dry_run: bool,
    pub trigger: String,
    pub debounced: bool,
    pub budget_exhausted: bool,
    pub evaluated_candidates: usize,
    pub remaining_candidates: usize,
    pub elapsed_ms: u64,
    pub physical_bytes_reclaimed: u64,
    pub apparent_bytes_reclaimed: u64,
    pub reclaimed: Vec<ReclaimedResourceSummary>,
    pub would_reclaim: Vec<ReclaimedResourceSummary>,
    pub skipped: Vec<SkippedWorkspace>,
    pub legacy_plan: Vec<LegacyBackfillEntry>,
}

impl GcReport {
    fn empty(trigger: &str, dry_run: bool) -> Self {
        Self {
            dry_run,
            trigger: trigger.to_string(),
            debounced: false,
            budget_exhausted: false,
            evaluated_candidates: 0,
            remaining_candidates: 0,
            elapsed_ms: 0,
            physical_bytes_reclaimed: 0,
            apparent_bytes_reclaimed: 0,
            reclaimed: Vec::new(),
            would_reclaim: Vec::new(),
            skipped: Vec::new(),
            legacy_plan: Vec::new(),
        }
    }

    pub fn into_prune_report(self) -> WorkspacePruneReport {
        let pruned = self
            .reclaimed
            .into_iter()
            .filter(|r| r.kind != "build_scratch")
            .map(|r| PrunedWorkspace {
                path: r.path,
                reason: r.reason,
            })
            .collect();
        WorkspacePruneReport {
            pruned,
            skipped: self.skipped,
        }
    }
}

#[derive(Debug, Clone)]
struct WorktreeInfo {
    branch: Option<String>,
    head: Option<String>,
}

#[derive(Debug, Clone)]
struct AssignedTodoRef {
    id: String,
    hash: String,
}

// A position only orders the next scan. Current ledger, ownership, custody,
// and Git evidence must still authorize every candidate reached after it.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
enum GcPosition {
    Scratch(String),
    Checkout {
        priority: u8,
        modified: u64,
        name: Vec<u8>,
    },
}

enum GcCandidate {
    Scratch(Box<ManagedResourceRecord>),
    Checkout {
        path: PathBuf,
        file_type: fs::FileType,
        mtime: u64,
    },
}

#[derive(Deserialize, Serialize)]
struct GcProgress {
    version: u8,
    last_attempt: GcPosition,
}

impl GcProgress {
    fn load(path: &Path) -> Result<Option<GcPosition>, DecapodError> {
        let file = match fs_permissions::open_private_file(path, fs::OpenOptions::new().read(true))
        {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(progress_io_error("read", error)),
        };
        let mut bytes = Vec::new();
        file.take(64 * 1024)
            .read_to_end(&mut bytes)
            .map_err(|error| progress_io_error("read", error))?;
        // An invalid scheduling hint grants no authority. Restart the scan using
        // current evidence and replace the hint after the first attempted item.
        Ok(serde_json::from_slice::<Self>(&bytes)
            .ok()
            .filter(|progress| progress.version == 1)
            .map(|progress| progress.last_attempt))
    }

    fn save(path: &Path, last_attempt: GcPosition) -> Result<(), DecapodError> {
        let bytes = serde_json::to_vec(&Self {
            version: 1,
            last_attempt,
        })
        .map_err(|error| progress_io_error("encode", error.into()))?;
        fs_permissions::write_private(path, bytes)
            .map_err(|error| progress_io_error("persist", error))
    }
}

fn progress_io_error(operation: &str, error: io::Error) -> DecapodError {
    DecapodError::ValidationError(format!(
        "WORKSPACE_GC_PROGRESS_UNAVAILABLE: could not {operation} bounded GC continuation: {error}"
    ))
}

/// Bounded, debounced daemonless auto-reconciler invoked from CLI/RPC hooks
/// (`todo`, `workspace ensure`, `agent.init`, `validate`, `container`, capacity admission).
pub fn reconcile_bounded(
    repo_root: &Path,
    trigger: &str,
    force_bypass_debounce: bool,
) -> Result<GcReport, DecapodError> {
    let main_repo = workspace::get_main_repo_root(repo_root)?;
    let debounce_secs = if force_bypass_debounce {
        0
    } else {
        configured_debounce_seconds(&main_repo)
    };
    if debounce_secs > 0 && is_debounced(&main_repo, debounce_secs) {
        let mut report = GcReport::empty(trigger, false);
        report.debounced = true;
        return Ok(report);
    }

    let options = GcOptions {
        dry_run: false,
        force: false,

        include_scratch: true,
        legacy_plan: false,
        before_date: None,
        max_wall_clock: Some(Duration::from_millis(DEFAULT_BOUNDED_GC_BUDGET_MS)),
        max_candidates: Some(32),
        process_dir: std::env::current_dir().ok(),
        trigger: trigger.to_string(),
        cloud_custody_store: None,
    };
    run_gc_inner(&main_repo, &options, Some(debounce_secs))
}

/// Run the unified GC controller with default providers.
pub fn run_gc(repo_root: &Path, options: &GcOptions) -> Result<GcReport, DecapodError> {
    run_gc_inner(repo_root, options, None)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BoundedResult<T> {
    Ready(T),
    BudgetExpired,
}

enum MergeCheck {
    Verification(Box<MergeVerification>),
    BudgetExpired,
}

impl MergeCheck {
    fn of(verification: MergeVerification) -> Self {
        Self::Verification(Box::new(verification))
    }
}

enum StalenessEvaluation {
    NotStale,
    Eligible {
        reason: String,
        merge_evidence: Option<Box<MergeEvidence>>,
    },
    BudgetExpired,
}

enum UniquenessCheck {
    Clean,
    Preserve(String, String),
    BudgetExpired,
}

enum CandidateOutcome {
    Completed,
    BudgetExpired,
}

fn deadline_from_options(started: Instant, options: &GcOptions) -> Option<Instant> {
    options
        .max_wall_clock
        .and_then(|budget| started.checked_add(budget))
}

fn deadline_expired(deadline: Option<Instant>) -> bool {
    deadline.is_some_and(|limit| Instant::now() >= limit)
}

fn remaining_timeout(deadline: Option<Instant>, cap: Duration) -> Option<Duration> {
    match deadline {
        Some(limit) => {
            let remaining = limit.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                None
            } else {
                Some(remaining.min(cap))
            }
        }
        None => Some(cap),
    }
}

fn run_gc_inner(
    repo_root: &Path,
    options: &GcOptions,
    automatic_debounce: Option<u64>,
) -> Result<GcReport, DecapodError> {
    let started = Instant::now();
    let deadline = deadline_from_options(started, options);
    let main_repo = workspace::get_main_repo_root(repo_root)?;
    let provider = GitHubCliMergeProvider::new(main_repo.clone(), deadline);
    let resolver = DefaultCloudCustodyResolver;
    collect_workspaces(
        repo_root,
        &main_repo,
        options,
        Some(&provider),
        Some(&resolver),
        automatic_debounce,
        started,
        deadline,
    )
}

/// Run the unified GC controller with optional injected PR merge & Cloud custody providers.
pub fn run_gc_with_providers(
    repo_root: &Path,
    options: &GcOptions,
    pr_provider: Option<&dyn PrMergeProvider>,
    cloud_resolver: Option<&dyn CloudCustodyResolver>,
) -> Result<GcReport, DecapodError> {
    let started = Instant::now();
    let deadline = deadline_from_options(started, options);
    let main_repo = workspace::get_main_repo_root(repo_root)?;
    collect_workspaces(
        repo_root,
        &main_repo,
        options,
        pr_provider,
        cloud_resolver,
        None,
        started,
        deadline,
    )
}

struct CheckoutEvaluationContext {
    worktrees: HashMap<PathBuf, WorktreeInfo>,
    tasks: Vec<todo::Task>,
    external_worktree_ids: HashSet<String>,
    active_refs: Vec<AssignedTodoRef>,
    cloud_store: Option<CloudCustodyStore>,
    base_branch: String,
    canonical_refs_cache: Option<Result<HashMap<String, String>, String>>,
}

#[allow(clippy::too_many_arguments)]
fn collect_workspaces(
    repo_root: &Path,
    main_repo: &Path,
    options: &GcOptions,
    pr_provider: Option<&dyn PrMergeProvider>,
    cloud_resolver: Option<&dyn CloudCustodyResolver>,
    automatic_debounce: Option<u64>,
    started: Instant,
    deadline: Option<Instant>,
) -> Result<GcReport, DecapodError> {
<<<<<<< HEAD
||||||| 8fd6a0de1
    let started = Instant::now();
    let main_repo = workspace::get_main_repo_root(repo_root)?;
=======
    // A redirected Git observation cannot establish which checkout data is safe to retire.
    if crate::core::validation_history::has_disallowed_ambient_git_overrides(std::env::vars_os()) {
        return Err(DecapodError::ValidationError(
            "WORKSPACE_GIT_CONTEXT_UNSAFE: workspace reclamation requires the checkout's own Git repository and index. Clear inherited Git overrides and retry.".into(),
        ));
    }

    let started = Instant::now();
    let main_repo = workspace::get_main_repo_root(repo_root)?;
>>>>>>> origin/master
    let canonical_main = main_repo.canonicalize().map_err(DecapodError::IoError)?;
    let is_cloud = is_cloud_workspace_root(&canonical_main);
    let cutoff_epoch = match options.before_date.as_deref() {
        Some(raw) => Some(parse_yyyy_mm_dd_end_of_day(raw)?),
        None => None,
    };
    let process_dir = options
        .process_dir
        .clone()
        .or_else(|| std::env::current_dir().ok());

    let mut report = GcReport::empty(&options.trigger, options.dry_run);

    // One apply pass owns the project's scan and continuation. Ownership
    // leases and generation fences still govern individual effects.
    let _collector = if options.dry_run {
        None
    } else {
        Some(workspace_lifecycle::acquire_named_lease(
            &canonical_main,
            "workspace-gc-collector",
        )?)
    };
    if let Some(seconds) = automatic_debounce
        && seconds > 0
        && is_debounced(&canonical_main, seconds)
    {
        report.debounced = true;
        return Ok(report);
    }
    let progress_path = if automatic_debounce.is_some() {
        let stamp = debounce_stamp_path(&canonical_main).ok_or_else(|| {
            DecapodError::ValidationError(
                "WORKSPACE_GC_PROGRESS_UNAVAILABLE: cannot locate the active backend's maintenance state".into(),
            )
        })?;
        Some(stamp.with_file_name("workspace-gc.cursor.json"))
    } else {
        None
    };
    let checkpoint = progress_path
        .as_deref()
        .map(GcProgress::load)
        .transpose()?
        .flatten();

    let ledger_records = workspace_ledger::list_resources(&canonical_main).map_err(|error| {
        DecapodError::ValidationError(format!(
            "WORKSPACE_LEDGER_UNAVAILABLE: cannot read the authoritative workspace lifecycle inventory; workspace and build scratch resources were preserved: {error}"
        ))
    })?;
    let mut ledger_by_path: HashMap<PathBuf, ManagedResourceRecord> = HashMap::new();
    let mut candidates = Vec::new();
    for rec in ledger_records {
        if rec.state == ManagedResourceState::Reclaimed {
            continue;
        }
        if rec.kind.is_build_scratch() {
            if options.include_scratch {
                candidates.push((
                    GcPosition::Scratch(rec.resource_id.clone()),
                    GcCandidate::Scratch(Box::new(rec)),
                ));
            }
        } else {
            let norm = normalize_path_for_compare(&rec.canonical_path);
            ledger_by_path.insert(norm, rec);
        }
    }

    let workspaces_dir = main_repo.join(".decapod").join("workspaces");
    let canonical_workspaces_dir = canonical_main.join(".decapod").join("workspaces");
    let has_workspaces = workspaces_dir.is_dir();
    if has_workspaces
        && workspaces_dir
            .canonicalize()
            .map_err(DecapodError::IoError)?
            != canonical_workspaces_dir
    {
        return Err(DecapodError::ValidationError(
            "WORKSPACE_OWNERSHIP_UNVERIFIED: managed workspace parent resolves outside the repository; no workspaces were removed".into(),
        ));
    }

    // Include scratch in the same ring so a full batch of active scratch
    // cannot consume every pass before checkout reconciliation starts.
    if has_workspaces {
        for entry in fs::read_dir(&workspaces_dir).map_err(DecapodError::IoError)? {
            let entry = entry.map_err(DecapodError::IoError)?;
            let dir_path = entry.path();
            let file_type = entry.file_type().map_err(DecapodError::IoError)?;
            if !file_type.is_dir() && !file_type.is_symlink() {
                continue;
            }
            let file_name = entry.file_name();
            if file_name.to_str() == Some(".staging") {
                continue;
            }
            let norm = if file_type.is_symlink() {
                normalize_path_for_compare(&dir_path)
            } else {
                canonical_workspaces_dir.join(&file_name)
            };
            let priority = match ledger_by_path.get(&norm).map(|r| r.state) {
                Some(ManagedResourceState::ReclaimEligible) => 0,
                Some(ManagedResourceState::CustodyReconciled) => 1,
                Some(ManagedResourceState::MergedObserved) => 2,
                Some(ManagedResourceState::Active) => 3,
                _ => 4,
            };
            let mtime = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(u64::MAX);
            candidates.push((
                GcPosition::Checkout {
                    priority,
                    modified: mtime,
                    name: file_name.as_encoded_bytes().to_vec(),
                },
                GcCandidate::Checkout {
                    path: dir_path,
                    file_type,
                    mtime,
                },
            ));
        }
    }
    candidates.sort_unstable_by(|left, right| left.0.cmp(&right.0));
    if let Some(position) = &checkpoint {
        let next = candidates.partition_point(|(key, _)| key <= position);
        if next < candidates.len() {
            candidates.rotate_left(next);
        }
    }

    let default_resolver = DefaultCloudCustodyResolver;
    let effective_cloud_resolver = cloud_resolver.unwrap_or(&default_resolver);
    let total_entries = candidates.len();
    let mut last_attempt = None;
    let mut checkout_ctx: Option<CheckoutEvaluationContext> = None;

    for (idx, (key, candidate)) in candidates.into_iter().enumerate() {
        if budget_exceeded(deadline, report.evaluated_candidates, options) {
            report.budget_exhausted = true;
            report.remaining_candidates = total_entries.saturating_sub(idx);
            break;
        }
        let outcome = match candidate {
            GcCandidate::Scratch(record) => reclaim_build_scratch_candidate(
                &canonical_main,
                record.as_ref(),
                options,
                cutoff_epoch,
                deadline,
                &mut report,
            ),
            GcCandidate::Checkout {
                path,
                file_type,
                mtime,
<<<<<<< HEAD
            } => {
                if checkout_ctx.is_none() {
                    if deadline_expired(deadline) {
                        report.budget_exhausted = true;
                        report.remaining_candidates = total_entries.saturating_sub(idx);
                        break;
                    }
                    // 1) Index all current git worktrees ONCE on the first checkout candidate (preserving PR #2072!)
                    let worktrees = match load_worktree_index_bounded(main_repo, deadline)? {
                        BoundedResult::Ready(map) => map,
                        BoundedResult::BudgetExpired => {
                            report.budget_exhausted = true;
                            report.remaining_candidates = total_entries.saturating_sub(idx);
                            break;
                        }
                    };
                    // 2) Load Local tasks ONCE outside the candidate loop (skip SQLite in Cloud mode!)
                    let store_root = main_repo.join(".decapod").join("data");
                    let tasks = if !is_cloud && store_root.exists() {
                        todo::list_tasks(&store_root, None, None, None, None, None)?
||||||| 8fd6a0de1
            } => (path, file_type, mtime),
        };
        last_attempt = Some(key);
        report.evaluated_candidates = report.evaluated_candidates.saturating_add(1);

        if let Some(cutoff) = cutoff_epoch
            && mtime > cutoff
        {
            continue;
        }

        let persisted_path =
            path_policy::normalize_persisted_path(repo_root, &dir_path.to_string_lossy());

        // Symlink escape check (NEVER follow symlinks, even with --force!)
        if file_type.is_symlink() {
            report.skipped.push(SkippedWorkspace {
                path: persisted_path,
                reason: "unregistered_workspace".to_string(),
                detail: "workspace entry is a symlink; --force never authorizes following or deleting symlinks".to_string(),
            });
            continue;
        }

        // CWD protection
        if process_is_inside_workspace(process_dir.as_deref(), &dir_path) {
            report.skipped.push(SkippedWorkspace {
                path: persisted_path,
                reason: "current_workspace".to_string(),
                detail: "workspace contains the current process; rerun prune/gc from the host checkout after leaving this workspace so Git can release the branch".to_string(),
            });
            continue;
        }

        let dir_name = dir_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        let normalized_dir = normalize_path_for_compare(&dir_path);
        let matching_wt = worktrees.get(&normalized_dir);
        let ledger_rec = ledger_by_path.get(&normalized_dir).cloned();

        if matching_wt.is_some()
            && !external_worktree_ids.is_empty()
            && external_worktree_ids.contains(&workspace::observe_checkout(&dir_path).worktree_id)
        {
            report.skipped.push(SkippedWorkspace {
                path: persisted_path,
                reason: "externally_provisioned_worktree".into(),
                detail: "Decapod authoring custody does not authorize removal of this worktree"
                    .into(),
            });
            continue;
        }

        // Acquire lifecycle lease + verify directory identity
        let ownership = match workspace_lifecycle::acquire(&main_repo, &dir_path) {
            Ok(owned) => owned,
            Err(error) => {
                report.skipped.push(SkippedWorkspace {
                    path: persisted_path,
                    reason: "workspace_lifecycle_busy".into(),
                    detail: error.to_string(),
                });
                continue;
            }
        };

        // If ledger record exists, re-verify recorded (dev, ino, birth/xattr) identity!
        if let Some(rec) = ledger_rec.as_ref()
            && let Err(error) = workspace_ledger::verify_record_identity(rec)
        {
            report.skipped.push(SkippedWorkspace {
                path: persisted_path,
                reason: "identity_mismatch".into(),
                detail: format!(
                    "directory identity no longer matches ledger record {}; preserving workspace: {error}",
                    rec.resource_id
                ),
            });
            continue;
        }

        // Check active owner process for standalone clones with producer PID
        if let Some(rec) = ledger_rec.as_ref()
            && matches!(rec.kind, ManagedResourceKind::StandaloneClone)
            && rec
                .owner
                .owner_pid
                .is_some_and(|pid| pid != std::process::id() && is_owner_process_alive(Some(pid)))
        {
            report.skipped.push(SkippedWorkspace {
                path: persisted_path,
                reason: "owner_process_active".into(),
                detail: format!(
                    "owning execution process {} is still alive; preserving standalone clone",
                    rec.owner.owner_pid.unwrap_or_default()
                ),
            });
            continue;
        }

        // Cloud mode custody safety (fixes Cloud blind spot + Propodus #299 reconciliation!)
        let mut cloud_retirement_target: Option<CloudRetirementReceiptTarget> = None;
        if is_cloud {
            let custody_record = cloud_store
                .as_ref()
                .and_then(|store| store.load(&canonical_main, &dir_path).ok().flatten());
            match effective_cloud_resolver.resolve_custody(
                &canonical_main,
                &dir_path,
                custody_record.as_ref(),
            ) {
                CloudCustodyStatus::ActiveHeld { custody_id } => {
                    report.skipped.push(SkippedWorkspace {
                        path: persisted_path,
                        reason: "active_cloud_custody".into(),
                        detail: format!(
                            "workspace is held by active Cloud custody {custody_id}; --force cannot bypass active custody"
                        ),
                    });
                    continue;
                }
                CloudCustodyStatus::PendingOperation { operation_id } => {
                    report.skipped.push(SkippedWorkspace {
                        path: persisted_path,
                        reason: "cloud_pending_operation".into(),
                        detail: format!(
                            "workspace has unresolved Cloud operation {operation_id}; reconcile via get_operation before reclamation"
                        ),
                    });
                    continue;
                }
                CloudCustodyStatus::Unresolved(detail) => {
                    report.skipped.push(SkippedWorkspace {
                        path: persisted_path,
                        reason: "cloud_state_unresolved".into(),
                        detail,
                    });
                    continue;
                }
                CloudCustodyStatus::Released => {}
                CloudCustodyStatus::ReleasedWithRetirement(target) => {
                    cloud_retirement_target = Some(target);
                }
            }
        } else {
            // Local active claim protection (preserved from PR #2072)
            let active_claim = branch_contains_any_todo_id_or_hash(&dir_name, &active_refs);
            if active_claim {
                let recovery = if !options.dry_run {
                    ownership
                        .as_ref()
                        .filter(|owned| owned.producer_lease() && owned.container_expected())
                        .map(|owned| {
                            owned.container_runtime().and_then(|runtime| {
                                container_runtime::remove_workspace_containers_for_invocation(
                                    runtime,
                                    &dir_path,
                                    Some(owned.invocation()),
                                )
                            })
                        })
                } else {
                    None
                };
                let detail = match recovery {
                    Some(Ok(())) => "abandoned invocation container reconciled; active task files preserved".to_string(),
                    Some(Err(error)) => format!("active task files preserved; abandoned container recovery remains blocked: {error}"),
                    None => "workspace belongs to an active task claim; release or complete the claim before pruning".to_string(),
                };
                report.skipped.push(SkippedWorkspace {
                    path: persisted_path,
                    reason: "active_claim".into(),
                    detail,
                });
                continue;
            }
        }

        // Git registration identifies the checkout but does not grant removal authority.
        let has_trusted_ownership = ownership.is_some()
            || ledger_rec
                .as_ref()
                .is_some_and(|r| r.state != ManagedResourceState::LegacyUnverified);
        if !has_trusted_ownership {
            if options.legacy_plan {
                report
                    .legacy_plan
                    .push(build_legacy_backfill_entry(&dir_path, &persisted_path));
            }
            report.skipped.push(SkippedWorkspace {
                path: persisted_path,
                reason: "unregistered_workspace".into(),
                detail: "workspace ownership is unverified (LegacyUnverified); --force does not authorize deleting unrelated directories. Run `decapod workspace gc --legacy-plan` to inspect and adopt or archive explicitly".into(),
            });
            continue;
        }

        // Determine merge & staleness eligibility across BOTH linked worktrees and standalone clones
        let is_standalone_clone = matching_wt.is_none() && dir_path.join(".git").is_dir();
        let (is_stale, prune_reason, merge_evidence) = evaluate_staleness_and_merge(
            &main_repo,
            &dir_path,
            &dir_name,
            matching_wt,
            is_standalone_clone,
            &tasks,
            is_cloud,
            &base_branch,
            pr_provider,
            &mut report.skipped,
            &persisted_path,
        );

        if !is_stale {
            continue;
        }

        // If standalone clone without explicit git worktree registration, ensure we hold
        // lifecycle ownership OR ledger registration (not an orphan unowned dir).
        if matching_wt.is_none() && !is_standalone_clone && !options.force {
            report.skipped.push(SkippedWorkspace {
                path: persisted_path,
                reason: "unregistered_workspace".to_string(),
                detail: "workspace directory is not registered with git; inspect it and preserve any needed files".to_string(),
            });
            continue;
        }

        // Full uniqueness & liveness preservation suite on BOTH linked worktrees and standalone clones!
        if let Some((reason, detail)) = check_uniqueness_preservation(
            &main_repo,
            &dir_path,
            matching_wt,
            is_standalone_clone,
            &base_branch,
            merge_evidence.as_ref(),
        ) {
            report.skipped.push(SkippedWorkspace {
                path: persisted_path,
                reason,
                detail,
            });
            continue;
        }

        let usage = workspace_storage::measure_directory_bytes(&dir_path);
        let kind_str = if matching_wt.is_some() {
            "linked_worktree"
        } else if is_standalone_clone {
            "standalone_clone"
        } else {
            "owned_directory"
        };

        if options.dry_run {
            report.would_reclaim.push(ReclaimedResourceSummary {
                path: persisted_path,
                kind: kind_str.to_string(),
                reason: prune_reason,
                physical_bytes: usage.physical_bytes,
                apparent_bytes: usage.apparent_bytes,
                resource_id: ledger_rec.as_ref().map(|r| r.resource_id.clone()),
                receipt_id: None,
                cleanup_effect_digest: None,
                merge_strategy: merge_evidence.as_ref().map(|e| e.strategy),
            });
            continue;
        }

        // Container cleanup before removing workspace directory
        let container_cleanup = if let Some(owned) = ownership.as_ref() {
            if owned.container_expected() {
                owned.container_runtime().and_then(|runtime| {
                    container_runtime::remove_workspace_containers_for_invocation(
                        runtime,
                        &dir_path,
                        Some(owned.invocation()),
                    )
                })
            } else {
                Ok(())
            }
        } else if dir_path
            .join(crate::plugins::container::MANAGED_DOCKERFILE_REL_PATH)
            .exists()
        {
            Err(DecapodError::ValidationError(
                "Container runtime provenance is unknown; preserve the workspace and recover its owning engine explicitly.".into(),
            ))
        } else {
            Ok(())
        };
        if let Err(error) = container_cleanup {
            report.skipped.push(SkippedWorkspace {
                path: persisted_path,
                reason: "container_cleanup_failed".to_string(),
                detail: format!(
                    "workspace preserved because container cleanup could not be verified: {error}"
                ),
            });
            continue;
        }

        // Advance durable fenced ledger state:
        // Active -> MergedObserved -> CustodyReconciled -> ReclaimEligible
        let mut active_ledger = ledger_rec;
        if let Some(rec) = active_ledger.take() {
            match advance_ledger_to_reclaim_eligible(&canonical_main, rec, merge_evidence.clone()) {
                Ok(updated) => active_ledger = Some(updated),
                Err(error) => {
                    report.skipped.push(SkippedWorkspace {
                        path: persisted_path,
                        reason: "ledger_fence_conflict".to_string(),
                        detail: error.to_string(),
                    });
                    continue;
                }
            }
        }

        let observed_worktree_id = workspace::observe_checkout(&dir_path).worktree_id;

        // Re-verify identity immediately before deletion!
        if let Some(owned) = ownership.as_ref()
            && let Err(error) = owned.verify()
        {
            report.skipped.push(SkippedWorkspace {
                path: persisted_path,
                reason: "identity_mismatch".to_string(),
                detail: error.to_string(),
            });
            continue;
        }
        if let Some(rec) = active_ledger.as_ref()
            && let Err(error) = workspace_ledger::verify_record_identity(rec)
        {
            report.skipped.push(SkippedWorkspace {
                path: persisted_path,
                reason: "identity_mismatch".to_string(),
                detail: error.to_string(),
            });
            continue;
        }

        // Remove linked worktree via git when registered
        if matching_wt.is_some() {
            let mut args = vec!["worktree", "remove"];
            if options.force {
                args.push("--force");
            }
            args.push(dir_path.to_str().unwrap_or("."));
            let remove_output = Command::new("git")
                .args(["-C", main_repo.to_str().unwrap_or(".")])
                .args(&args)
                .bounded_output(CONTROL_TIMEOUT);
            match remove_output {
                Ok(output) if output.status.success() => {}
                Ok(output) => {
                    report.skipped.push(SkippedWorkspace {
                        path: persisted_path,
                        reason: "git_remove_failed".to_string(),
                        detail: format!(
                            "git refused worktree removal: {}; no files were deleted",
                            String::from_utf8_lossy(&output.stderr).trim()
                        ),
                    });
                    continue;
                }
                Err(error) => {
                    report.skipped.push(SkippedWorkspace {
                        path: persisted_path,
                        reason: "git_remove_failed".to_string(),
                        detail: format!(
                            "could not invoke git for worktree removal: {error}; no files were deleted"
                        ),
                    });
                    continue;
                }
            }
        }

        let container_image_expected = ownership
            .as_ref()
            .is_some_and(|owned| owned.container_expected())
            || active_ledger
                .as_ref()
                .is_some_and(|rec| rec.container_runtime.is_some())
            || dir_path
                .join(crate::plugins::container::MANAGED_DOCKERFILE_REL_PATH)
                .exists();
        if container_image_expected
            && std::env::var_os("DECAPOD_VALIDATE_SKIP_CONTAINER_CLEANUP").is_none()
            && container_runtime::container_runtime_available()
        {
            let _ = container_runtime::remove_workspace_images_for_path(&dir_path);
        }

        if dir_path.exists()
            && let Some(owned) = ownership.as_ref()
        {
            owned.verify()?;
        }
        if let Err(error) = fs::remove_dir_all(&dir_path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            report.skipped.push(SkippedWorkspace {
                path: persisted_path,
                reason: "workspace_remove_failed".into(),
                detail: format!("workspace cleanup incomplete: {error}"),
            });
            continue;
        }

        if !is_cloud && !observed_worktree_id.is_empty() {
            let _ = todo::release_authoring_binding(
                &main_repo.join(".decapod/data"),
                &observed_worktree_id,
                &crate::current_agent_id(),
                &options.trigger,
            );
        }

        // Persist immutable reclaim receipt (with privacy-sanitized Dactyl 0.24.0
        // CleanupEffectReceipt) on ledger record and report to Propodus #299 if applicable.
        let mut receipt_id = None;
        let resource_id_label = active_ledger
            .as_ref()
            .map(|r| r.resource_id.clone())
            .unwrap_or_else(|| {
                workspace_ledger::deterministic_resource_id(
                    if is_standalone_clone {
                        &ManagedResourceKind::StandaloneClone
=======
            } => (path, file_type, mtime),
        };
        last_attempt = Some(key);
        report.evaluated_candidates = report.evaluated_candidates.saturating_add(1);

        if let Some(cutoff) = cutoff_epoch
            && mtime > cutoff
        {
            continue;
        }

        let persisted_path =
            path_policy::normalize_persisted_path(repo_root, &dir_path.to_string_lossy());

        // Symlink escape check (NEVER follow symlinks, even with --force!)
        if file_type.is_symlink() {
            report.skipped.push(SkippedWorkspace {
                path: persisted_path,
                reason: "unregistered_workspace".to_string(),
                detail: "workspace entry is a symlink; --force never authorizes following or deleting symlinks".to_string(),
            });
            continue;
        }

        // CWD protection
        if process_is_inside_workspace(process_dir.as_deref(), &dir_path) {
            report.skipped.push(SkippedWorkspace {
                path: persisted_path,
                reason: "current_workspace".to_string(),
                detail: "workspace contains the current process; rerun prune/gc from the host checkout after leaving this workspace so Git can release the branch".to_string(),
            });
            continue;
        }

        let dir_name = dir_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        let normalized_dir = normalize_path_for_compare(&dir_path);
        let matching_wt = worktrees.get(&normalized_dir);
        let ledger_rec = ledger_by_path.get(&normalized_dir).cloned();

        if matching_wt.is_some()
            && !external_worktree_ids.is_empty()
            && external_worktree_ids.contains(&workspace::observe_checkout(&dir_path).worktree_id)
        {
            report.skipped.push(SkippedWorkspace {
                path: persisted_path,
                reason: "externally_provisioned_worktree".into(),
                detail: "Decapod authoring custody does not authorize removal of this worktree"
                    .into(),
            });
            continue;
        }

        // Acquire lifecycle lease + verify directory identity
        let ownership = match workspace_lifecycle::acquire(&main_repo, &dir_path) {
            Ok(owned) => owned,
            Err(error) => {
                report.skipped.push(SkippedWorkspace {
                    path: persisted_path,
                    reason: "workspace_lifecycle_busy".into(),
                    detail: error.to_string(),
                });
                continue;
            }
        };

        // If ledger record exists, re-verify recorded (dev, ino, birth/xattr) identity!
        if let Some(rec) = ledger_rec.as_ref()
            && let Err(error) = workspace_ledger::verify_record_identity(rec)
        {
            report.skipped.push(SkippedWorkspace {
                path: persisted_path,
                reason: "identity_mismatch".into(),
                detail: format!(
                    "directory identity no longer matches ledger record {}; preserving workspace: {error}",
                    rec.resource_id
                ),
            });
            continue;
        }

        // Check active owner process for standalone clones with producer PID
        if let Some(rec) = ledger_rec.as_ref()
            && matches!(rec.kind, ManagedResourceKind::StandaloneClone)
            && rec
                .owner
                .owner_pid
                .is_some_and(|pid| pid != std::process::id() && is_owner_process_alive(Some(pid)))
        {
            report.skipped.push(SkippedWorkspace {
                path: persisted_path,
                reason: "owner_process_active".into(),
                detail: format!(
                    "owning execution process {} is still alive; preserving standalone clone",
                    rec.owner.owner_pid.unwrap_or_default()
                ),
            });
            continue;
        }

        // Cloud mode custody safety (fixes Cloud blind spot + Propodus #299 reconciliation!)
        let mut cloud_retirement_target: Option<CloudRetirementReceiptTarget> = None;
        if is_cloud {
            let custody_record = cloud_store
                .as_ref()
                .and_then(|store| store.load(&canonical_main, &dir_path).ok().flatten());
            match effective_cloud_resolver.resolve_custody(
                &canonical_main,
                &dir_path,
                custody_record.as_ref(),
            ) {
                CloudCustodyStatus::ActiveHeld { custody_id } => {
                    report.skipped.push(SkippedWorkspace {
                        path: persisted_path,
                        reason: "active_cloud_custody".into(),
                        detail: format!(
                            "workspace is held by active Cloud custody {custody_id}; --force cannot bypass active custody"
                        ),
                    });
                    continue;
                }
                CloudCustodyStatus::PendingOperation { operation_id } => {
                    report.skipped.push(SkippedWorkspace {
                        path: persisted_path,
                        reason: "cloud_pending_operation".into(),
                        detail: format!(
                            "workspace has unresolved Cloud operation {operation_id}; reconcile via get_operation before reclamation"
                        ),
                    });
                    continue;
                }
                CloudCustodyStatus::Unresolved(detail) => {
                    report.skipped.push(SkippedWorkspace {
                        path: persisted_path,
                        reason: "cloud_state_unresolved".into(),
                        detail,
                    });
                    continue;
                }
                CloudCustodyStatus::Released => {}
                CloudCustodyStatus::ReleasedWithRetirement(target) => {
                    cloud_retirement_target = Some(target);
                }
            }
        } else {
            // Local active claim protection (preserved from PR #2072)
            let active_claim = branch_contains_any_todo_id_or_hash(&dir_name, &active_refs);
            if active_claim {
                let recovery = if !options.dry_run {
                    ownership
                        .as_ref()
                        .filter(|owned| owned.producer_lease() && owned.container_expected())
                        .map(|owned| {
                            owned.container_runtime().and_then(|runtime| {
                                container_runtime::remove_workspace_containers_for_invocation(
                                    runtime,
                                    &dir_path,
                                    Some(owned.invocation()),
                                )
                            })
                        })
                } else {
                    None
                };
                let detail = match recovery {
                    Some(Ok(())) => "abandoned invocation container reconciled; active task files preserved".to_string(),
                    Some(Err(error)) => format!("active task files preserved; abandoned container recovery remains blocked: {error}"),
                    None => "workspace belongs to an active task claim; release or complete the claim before pruning".to_string(),
                };
                report.skipped.push(SkippedWorkspace {
                    path: persisted_path,
                    reason: "active_claim".into(),
                    detail,
                });
                continue;
            }
        }

        // Git registration identifies the checkout but does not grant removal authority.
        let has_trusted_ownership = ownership.is_some()
            || ledger_rec
                .as_ref()
                .is_some_and(|r| r.state != ManagedResourceState::LegacyUnverified);
        if !has_trusted_ownership {
            if options.legacy_plan {
                report.legacy_plan.push(build_legacy_backfill_entry(
                    &dir_path,
                    &persisted_path,
                    is_cloud,
                ));
            }
            report.skipped.push(SkippedWorkspace {
                path: persisted_path,
                reason: "unregistered_workspace".into(),
                detail: "workspace ownership is unverified (LegacyUnverified); --force does not authorize deleting unrelated directories. Run `decapod workspace gc --legacy-plan` to inspect and adopt or archive explicitly".into(),
            });
            continue;
        }

        // Determine merge & staleness eligibility across BOTH linked worktrees and standalone clones
        let is_standalone_clone = matching_wt.is_none() && dir_path.join(".git").is_dir();
        let (is_stale, mut prune_reason, merge_evidence) = evaluate_staleness_and_merge(
            &main_repo,
            &dir_path,
            &dir_name,
            matching_wt,
            is_standalone_clone,
            &tasks,
            is_cloud,
            &base_branch,
            pr_provider,
            &mut report.skipped,
            &persisted_path,
        );

        if !is_stale {
            continue;
        }

        // If standalone clone without explicit git worktree registration, ensure we hold
        // lifecycle ownership OR ledger registration (not an orphan unowned dir).
        if matching_wt.is_none() && !is_standalone_clone && !options.force {
            report.skipped.push(SkippedWorkspace {
                path: persisted_path,
                reason: "unregistered_workspace".to_string(),
                detail: "workspace directory is not registered with git; inspect it and preserve any needed files".to_string(),
            });
            continue;
        }

        if let Some((reason, detail)) = checkout_state_blocker(&dir_path, is_cloud) {
            report.skipped.push(SkippedWorkspace {
                path: persisted_path,
                reason,
                detail,
            });
            continue;
        }

        // Full uniqueness & liveness preservation suite on BOTH linked worktrees and standalone clones!
        let index_proof = match check_uniqueness_preservation(
            &main_repo,
            &dir_path,
            matching_wt,
            is_standalone_clone,
            &base_branch,
            merge_evidence.as_ref(),
            is_standalone_clone
                && ownership
                    .as_ref()
                    .zip(ledger_rec.as_ref())
                    .is_some_and(|(owned, record)| owned.invocation() == record.invocation_id),
        ) {
            Ok(proof) => proof,
            Err((reason, detail)) => {
                report.skipped.push(SkippedWorkspace {
                    path: persisted_path,
                    reason,
                    detail,
                });
                continue;
            }
        };

        let usage = workspace_storage::measure_directory_bytes(&dir_path);
        let kind_str = if matching_wt.is_some() {
            "linked_worktree"
        } else if is_standalone_clone {
            "standalone_clone"
        } else {
            "owned_directory"
        };

        if options.dry_run {
            report.would_reclaim.push(ReclaimedResourceSummary {
                path: persisted_path,
                kind: kind_str.to_string(),
                reason: prune_reason,
                physical_bytes: usage.physical_bytes,
                apparent_bytes: usage.apparent_bytes,
                resource_id: ledger_rec.as_ref().map(|r| r.resource_id.clone()),
                receipt_id: None,
                cleanup_effect_digest: None,
                merge_strategy: merge_evidence.as_ref().map(|e| e.strategy),
            });
            continue;
        }

        // Container cleanup before removing workspace directory
        let container_cleanup = if let Some(owned) = ownership.as_ref() {
            if owned.container_expected() {
                owned.container_runtime().and_then(|runtime| {
                    container_runtime::remove_workspace_containers_for_invocation(
                        runtime,
                        &dir_path,
                        Some(owned.invocation()),
                    )
                })
            } else {
                Ok(())
            }
        } else if dir_path
            .join(crate::plugins::container::MANAGED_DOCKERFILE_REL_PATH)
            .exists()
        {
            Err(DecapodError::ValidationError(
                "Container runtime provenance is unknown; preserve the workspace and recover its owning engine explicitly.".into(),
            ))
        } else {
            Ok(())
        };
        if let Err(error) = container_cleanup {
            report.skipped.push(SkippedWorkspace {
                path: persisted_path,
                reason: "container_cleanup_failed".to_string(),
                detail: format!(
                    "workspace preserved because container cleanup could not be verified: {error}"
                ),
            });
            continue;
        }

        // Advance durable fenced ledger state:
        // Active -> MergedObserved -> CustodyReconciled -> ReclaimEligible
        let mut active_ledger = ledger_rec;
        if let Some(rec) = active_ledger.take() {
            match advance_ledger_to_reclaim_eligible(&canonical_main, rec, merge_evidence.clone()) {
                Ok(updated) => active_ledger = Some(updated),
                Err(error) => {
                    report.skipped.push(SkippedWorkspace {
                        path: persisted_path,
                        reason: "ledger_fence_conflict".to_string(),
                        detail: error.to_string(),
                    });
                    continue;
                }
            }
        }

        let observed_worktree_id = workspace::observe_checkout(&dir_path).worktree_id;

        // Re-verify identity immediately before deletion!
        if let Some(owned) = ownership.as_ref()
            && let Err(error) = owned.verify()
        {
            report.skipped.push(SkippedWorkspace {
                path: persisted_path,
                reason: "identity_mismatch".to_string(),
                detail: error.to_string(),
            });
            continue;
        }
        if let Some(rec) = active_ledger.as_ref()
            && let Err(error) = workspace_ledger::verify_record_identity(rec)
        {
            report.skipped.push(SkippedWorkspace {
                path: persisted_path,
                reason: "identity_mismatch".to_string(),
                detail: error.to_string(),
            });
            continue;
        }

        if let Some((reason, detail)) = checkout_state_blocker(&dir_path, is_cloud) {
            report.skipped.push(SkippedWorkspace {
                path: persisted_path,
                reason,
                detail,
            });
            continue;
        }

        if let (Some(original), Some(merge), Some(record)) = (
            index_proof.as_ref(),
            merge_evidence.as_ref(),
            active_ledger.as_ref(),
        ) {
            if !index_recovery_is_quiescent(&dir_path)
                || reconstructable_standalone_index(&dir_path, &merge.head_oid).as_ref()
                    != Some(original)
            {
                report.skipped.push(SkippedWorkspace {
                    path: persisted_path,
                    reason: "dirty_workspace".into(),
                    detail:
                        "index recovery proof changed during reconciliation; preserving workspace"
                            .into(),
                });
                continue;
            }
            match retain_index_proof(&canonical_main, is_cloud, record, original) {
                Ok(digest) => prune_reason = format!("{prune_reason} index_proof={digest}"),
                Err(error) => {
                    report.skipped.push(SkippedWorkspace {
                        path: persisted_path,
                        reason: "index_proof_unavailable".into(),
                        detail: error.to_string(),
                    });
                    continue;
                }
            }
        }

        // Remove linked worktree via git when registered
        if matching_wt.is_some() {
            let mut args = vec!["worktree", "remove"];
            if options.force {
                args.push("--force");
            }
            args.push(dir_path.to_str().unwrap_or("."));
            let remove_output = Command::new("git")
                .args(["-C", main_repo.to_str().unwrap_or(".")])
                .args(&args)
                .bounded_output(CONTROL_TIMEOUT);
            match remove_output {
                Ok(output) if output.status.success() => {}
                Ok(output) => {
                    report.skipped.push(SkippedWorkspace {
                        path: persisted_path,
                        reason: "git_remove_failed".to_string(),
                        detail: format!(
                            "git refused worktree removal: {}; no files were deleted",
                            String::from_utf8_lossy(&output.stderr).trim()
                        ),
                    });
                    continue;
                }
                Err(error) => {
                    report.skipped.push(SkippedWorkspace {
                        path: persisted_path,
                        reason: "git_remove_failed".to_string(),
                        detail: format!(
                            "could not invoke git for worktree removal: {error}; no files were deleted"
                        ),
                    });
                    continue;
                }
            }
        }

        let container_image_expected = ownership
            .as_ref()
            .is_some_and(|owned| owned.container_expected())
            || active_ledger
                .as_ref()
                .is_some_and(|rec| rec.container_runtime.is_some())
            || dir_path
                .join(crate::plugins::container::MANAGED_DOCKERFILE_REL_PATH)
                .exists();
        if container_image_expected
            && std::env::var_os("DECAPOD_VALIDATE_SKIP_CONTAINER_CLEANUP").is_none()
            && container_runtime::container_runtime_available()
        {
            let _ = container_runtime::remove_workspace_images_for_path(&dir_path);
        }

        if dir_path.exists()
            && let Some(owned) = ownership.as_ref()
        {
            owned.verify()?;
        }
        if let Err(error) = fs::remove_dir_all(&dir_path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            report.skipped.push(SkippedWorkspace {
                path: persisted_path,
                reason: "workspace_remove_failed".into(),
                detail: format!("workspace cleanup incomplete: {error}"),
            });
            continue;
        }

        if !is_cloud && !observed_worktree_id.is_empty() {
            let _ = todo::release_authoring_binding(
                &main_repo.join(".decapod/data"),
                &observed_worktree_id,
                &crate::current_agent_id(),
                &options.trigger,
            );
        }

        // Persist immutable reclaim receipt (with privacy-sanitized Dactyl 0.24.0
        // CleanupEffectReceipt) on ledger record and report to Propodus #299 if applicable.
        let mut receipt_id = None;
        let resource_id_label = active_ledger
            .as_ref()
            .map(|r| r.resource_id.clone())
            .unwrap_or_else(|| {
                workspace_ledger::deterministic_resource_id(
                    if is_standalone_clone {
                        &ManagedResourceKind::StandaloneClone
>>>>>>> origin/master
                    } else {
                        vec![]
                    };
                    let external_worktree_ids: HashSet<String> = if !is_cloud && store_root.exists()
                    {
                        todo::list_externally_provisioned_bindings(&store_root)?
                            .into_iter()
                            .map(|binding| binding.worktree_id)
                            .collect()
                    } else {
                        HashSet::new()
                    };
                    let active_refs: Vec<AssignedTodoRef> = tasks
                        .iter()
                        .filter(|task| {
                            !task.assigned_to.is_empty()
                                && !matches!(task.status.as_str(), "done" | "archived")
                        })
                        .map(|task| AssignedTodoRef {
                            id: task.id.clone(),
                            hash: task.hash.clone(),
                        })
                        .collect();
                    let cloud_store = if is_cloud {
                        match options.cloud_custody_store.clone() {
                            Some(s) => Some(s),
                            None => CloudCustodyStore::machine().ok(),
                        }
                    } else {
                        None
                    };
                    let base_branch = workspace::resolve_base_branch(main_repo, None);
                    checkout_ctx = Some(CheckoutEvaluationContext {
                        worktrees,
                        tasks,
                        external_worktree_ids,
                        active_refs,
                        cloud_store,
                        base_branch,
                        canonical_refs_cache: None,
                    });
                }
                let ctx = checkout_ctx.as_mut().expect("checkout context initialized");
                evaluate_checkout_candidate(
                    repo_root,
                    main_repo,
                    &canonical_main,
                    is_cloud,
                    cutoff_epoch,
                    process_dir.as_deref(),
                    options,
                    pr_provider,
                    effective_cloud_resolver,
                    ctx.cloud_store.as_ref(),
                    &ctx.worktrees,
                    &ledger_by_path,
                    &ctx.tasks,
                    &ctx.external_worktree_ids,
                    &ctx.active_refs,
                    &ctx.base_branch,
                    deadline,
                    &mut ctx.canonical_refs_cache,
                    &path,
                    file_type,
                    mtime,
                    &mut report,
                )?
            }
        };
        match outcome {
            CandidateOutcome::Completed => {
                last_attempt = Some(key);
                report.evaluated_candidates = report.evaluated_candidates.saturating_add(1);
            }
            CandidateOutcome::BudgetExpired => {
                report.budget_exhausted = true;
                report.remaining_candidates = total_entries.saturating_sub(idx);
                break;
            }
        }
    }

    if has_workspaces
        && !options.dry_run
        && (!report.budget_exhausted || !report.reclaimed.is_empty())
    {
        let _ = workspace::prune_stale_worktree_config(repo_root);
    }
    if let Some(path) = progress_path {
        if let Some(position) = last_attempt {
            GcProgress::save(&path, position)?;
        }
        record_debounce_stamp(&canonical_main);
    }

    let elapsed = started.elapsed();
    report.elapsed_ms = elapsed.as_millis() as u64;
    if options
        .max_wall_clock
        .is_some_and(|budget| elapsed >= budget)
    {
        report.budget_exhausted = true;
    }
    Ok(report)
}

#[allow(clippy::too_many_arguments)]
fn evaluate_checkout_candidate(
    repo_root: &Path,
    main_repo: &Path,
    canonical_main: &Path,
    is_cloud: bool,
    cutoff_epoch: Option<u64>,
    process_dir: Option<&Path>,
    options: &GcOptions,
    pr_provider: Option<&dyn PrMergeProvider>,
    effective_cloud_resolver: &dyn CloudCustodyResolver,
    cloud_store: Option<&CloudCustodyStore>,
    worktrees: &HashMap<PathBuf, WorktreeInfo>,
    ledger_by_path: &HashMap<PathBuf, ManagedResourceRecord>,
    tasks: &[todo::Task],
    external_worktree_ids: &HashSet<String>,
    active_refs: &[AssignedTodoRef],
    base_branch: &str,
    deadline: Option<Instant>,
    canonical_refs_cache: &mut Option<Result<HashMap<String, String>, String>>,
    dir_path: &Path,
    file_type: fs::FileType,
    mtime: u64,
    report: &mut GcReport,
) -> Result<CandidateOutcome, DecapodError> {
    if deadline_expired(deadline) {
        return Ok(CandidateOutcome::BudgetExpired);
    }

    if let Some(cutoff) = cutoff_epoch
        && mtime > cutoff
    {
        return Ok(CandidateOutcome::Completed);
    }

    let persisted_path =
        path_policy::normalize_persisted_path(repo_root, &dir_path.to_string_lossy());

    // Symlink escape check (NEVER follow symlinks, even with --force!)
    if file_type.is_symlink() {
        report.skipped.push(SkippedWorkspace {
            path: persisted_path,
            reason: "unregistered_workspace".to_string(),
            detail: "workspace entry is a symlink; --force never authorizes following or deleting symlinks".to_string(),
        });
        return Ok(CandidateOutcome::Completed);
    }

    // CWD protection
    if process_is_inside_workspace(process_dir, dir_path) {
        report.skipped.push(SkippedWorkspace {
            path: persisted_path,
            reason: "current_workspace".to_string(),
            detail: "workspace contains the current process; rerun prune/gc from the host checkout after leaving this workspace so Git can release the branch".to_string(),
        });
        return Ok(CandidateOutcome::Completed);
    }

    let dir_name = dir_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_string();
    let normalized_dir = normalize_path_for_compare(dir_path);
    let matching_wt = worktrees.get(&normalized_dir);
    let ledger_rec = ledger_by_path.get(&normalized_dir).cloned();

    if matching_wt.is_some()
        && !external_worktree_ids.is_empty()
        && external_worktree_ids.contains(&workspace::observe_checkout(dir_path).worktree_id)
    {
        report.skipped.push(SkippedWorkspace {
            path: persisted_path,
            reason: "externally_provisioned_worktree".into(),
            detail: "Decapod authoring custody does not authorize removal of this worktree".into(),
        });
        return Ok(CandidateOutcome::Completed);
    }

    if deadline_expired(deadline) {
        return Ok(CandidateOutcome::BudgetExpired);
    }

    // Acquire lifecycle lease + verify directory identity
    let ownership = match workspace_lifecycle::acquire(main_repo, dir_path) {
        Ok(owned) => owned,
        Err(error) => {
            report.skipped.push(SkippedWorkspace {
                path: persisted_path,
                reason: "workspace_lifecycle_busy".into(),
                detail: error.to_string(),
            });
            return Ok(CandidateOutcome::Completed);
        }
    };

    // If ledger record exists, re-verify recorded (dev, ino, birth/xattr) identity!
    if let Some(rec) = ledger_rec.as_ref()
        && let Err(error) = workspace_ledger::verify_record_identity(rec)
    {
        report.skipped.push(SkippedWorkspace {
            path: persisted_path,
            reason: "identity_mismatch".into(),
            detail: format!(
                "directory identity no longer matches ledger record {}; preserving workspace: {error}",
                rec.resource_id
            ),
        });
        return Ok(CandidateOutcome::Completed);
    }

    // Check active owner process for standalone clones with producer PID
    if let Some(rec) = ledger_rec.as_ref()
        && matches!(rec.kind, ManagedResourceKind::StandaloneClone)
        && rec
            .owner
            .owner_pid
            .is_some_and(|pid| pid != std::process::id() && is_owner_process_alive(Some(pid)))
    {
        report.skipped.push(SkippedWorkspace {
            path: persisted_path,
            reason: "owner_process_active".into(),
            detail: format!(
                "owning execution process {} is still alive; preserving standalone clone",
                rec.owner.owner_pid.unwrap_or_default()
            ),
        });
        return Ok(CandidateOutcome::Completed);
    }

    // Cloud mode custody safety (fixes Cloud blind spot + Propodus #299 reconciliation!)
    let mut cloud_retirement_target: Option<CloudRetirementReceiptTarget> = None;
    if is_cloud {
        if deadline_expired(deadline) {
            return Ok(CandidateOutcome::BudgetExpired);
        }
        let custody_record =
            cloud_store.and_then(|store| store.load(canonical_main, dir_path).ok().flatten());
        match effective_cloud_resolver.resolve_custody(
            canonical_main,
            dir_path,
            custody_record.as_ref(),
        ) {
            CloudCustodyStatus::ActiveHeld { custody_id } => {
                report.skipped.push(SkippedWorkspace {
                    path: persisted_path,
                    reason: "active_cloud_custody".into(),
                    detail: format!(
                        "workspace is held by active Cloud custody {custody_id}; --force cannot bypass active custody"
                    ),
                });
                return Ok(CandidateOutcome::Completed);
            }
            CloudCustodyStatus::PendingOperation { operation_id } => {
                report.skipped.push(SkippedWorkspace {
                    path: persisted_path,
                    reason: "cloud_pending_operation".into(),
                    detail: format!(
                        "workspace has unresolved Cloud operation {operation_id}; reconcile via get_operation before reclamation"
                    ),
                });
                return Ok(CandidateOutcome::Completed);
            }
            CloudCustodyStatus::Unresolved(detail) => {
                if deadline_expired(deadline) {
                    return Ok(CandidateOutcome::BudgetExpired);
                }
                report.skipped.push(SkippedWorkspace {
                    path: persisted_path,
                    reason: "cloud_state_unresolved".into(),
                    detail,
                });
                return Ok(CandidateOutcome::Completed);
            }
            CloudCustodyStatus::Released => {
                if deadline_expired(deadline) {
                    return Ok(CandidateOutcome::BudgetExpired);
                }
            }
            CloudCustodyStatus::ReleasedWithRetirement(target) => {
                if deadline_expired(deadline) {
                    return Ok(CandidateOutcome::BudgetExpired);
                }
                cloud_retirement_target = Some(target);
            }
        }
    } else {
        // Local active claim protection (preserved from PR #2072)
        let active_claim = branch_contains_any_todo_id_or_hash(&dir_name, active_refs);
        if active_claim {
            let recovery = if !options.dry_run {
                ownership
                    .as_ref()
                    .filter(|owned| owned.producer_lease() && owned.container_expected())
                    .map(|owned| {
                        owned.container_runtime().and_then(|runtime| {
                            container_runtime::remove_workspace_containers_for_invocation(
                                runtime,
                                dir_path,
                                Some(owned.invocation()),
                            )
                        })
                    })
            } else {
                None
            };
            let detail = match recovery {
                Some(Ok(())) => "abandoned invocation container reconciled; active task files preserved".to_string(),
                Some(Err(error)) => format!("active task files preserved; abandoned container recovery remains blocked: {error}"),
                None => "workspace belongs to an active task claim; release or complete the claim before pruning".to_string(),
            };
            report.skipped.push(SkippedWorkspace {
                path: persisted_path,
                reason: "active_claim".into(),
                detail,
            });
            return Ok(CandidateOutcome::Completed);
        }
    }

    // Git registration identifies the checkout but does not grant removal authority.
    let has_trusted_ownership = ownership.is_some()
        || ledger_rec
            .as_ref()
            .is_some_and(|r| r.state != ManagedResourceState::LegacyUnverified);
    if !has_trusted_ownership {
        if options.legacy_plan {
            let Some(entry) =
                build_legacy_backfill_entry_until(dir_path, &persisted_path, deadline)
            else {
                return Ok(CandidateOutcome::BudgetExpired);
            };
            report.legacy_plan.push(entry);
        }
        report.skipped.push(SkippedWorkspace {
            path: persisted_path,
            reason: "unregistered_workspace".into(),
            detail: "workspace ownership is unverified (LegacyUnverified); --force does not authorize deleting unrelated directories. Run `decapod workspace gc --legacy-plan` to inspect and adopt or archive explicitly".into(),
        });
        return Ok(CandidateOutcome::Completed);
    }

    if deadline_expired(deadline) {
        return Ok(CandidateOutcome::BudgetExpired);
    }

    // Determine merge & staleness eligibility across BOTH linked worktrees and standalone clones
    let is_standalone_clone = matching_wt.is_none() && dir_path.join(".git").is_dir();
    let (prune_reason, merge_evidence) = match evaluate_staleness_and_merge(
        main_repo,
        dir_path,
        &dir_name,
        matching_wt,
        is_standalone_clone,
        tasks,
        is_cloud,
        base_branch,
        pr_provider,
        deadline,
        canonical_refs_cache,
        &mut report.skipped,
        &persisted_path,
    ) {
        StalenessEvaluation::BudgetExpired => return Ok(CandidateOutcome::BudgetExpired),
        StalenessEvaluation::NotStale => return Ok(CandidateOutcome::Completed),
        StalenessEvaluation::Eligible {
            reason,
            merge_evidence,
        } => (reason, merge_evidence.map(|ev| *ev)),
    };

    // If standalone clone without explicit git worktree registration, ensure we hold
    // lifecycle ownership OR ledger registration (not an orphan unowned dir).
    if matching_wt.is_none() && !is_standalone_clone && !options.force {
        report.skipped.push(SkippedWorkspace {
            path: persisted_path,
            reason: "unregistered_workspace".to_string(),
            detail: "workspace directory is not registered with git; inspect it and preserve any needed files".to_string(),
        });
        return Ok(CandidateOutcome::Completed);
    }

    if deadline_expired(deadline) {
        return Ok(CandidateOutcome::BudgetExpired);
    }

    // Full uniqueness & liveness preservation suite on BOTH linked worktrees and standalone clones!
    match check_uniqueness_preservation(
        main_repo,
        dir_path,
        matching_wt,
        is_standalone_clone,
        base_branch,
        merge_evidence.as_ref(),
        deadline,
        canonical_refs_cache,
    ) {
        UniquenessCheck::BudgetExpired => return Ok(CandidateOutcome::BudgetExpired),
        UniquenessCheck::Preserve(reason, detail) => {
            report.skipped.push(SkippedWorkspace {
                path: persisted_path,
                reason,
                detail,
            });
            return Ok(CandidateOutcome::Completed);
        }
        UniquenessCheck::Clean => {}
    }

    if deadline_expired(deadline) {
        return Ok(CandidateOutcome::BudgetExpired);
    }

    let Some(usage) = workspace_storage::measure_directory_bytes_until(dir_path, deadline) else {
        return Ok(CandidateOutcome::BudgetExpired);
    };
    if deadline_expired(deadline) {
        return Ok(CandidateOutcome::BudgetExpired);
    }

    let kind_str = if matching_wt.is_some() {
        "linked_worktree"
    } else if is_standalone_clone {
        "standalone_clone"
    } else {
        "owned_directory"
    };

    if options.dry_run {
        report.would_reclaim.push(ReclaimedResourceSummary {
            path: persisted_path,
            kind: kind_str.to_string(),
            reason: prune_reason,
            physical_bytes: usage.physical_bytes,
            apparent_bytes: usage.apparent_bytes,
            resource_id: ledger_rec.as_ref().map(|r| r.resource_id.clone()),
            receipt_id: None,
            cleanup_effect_digest: None,
            merge_strategy: merge_evidence.as_ref().map(|e| e.strategy),
        });
        return Ok(CandidateOutcome::Completed);
    }

    // Container cleanup before removing workspace directory
    let container_cleanup = if let Some(owned) = ownership.as_ref() {
        if owned.container_expected() {
            owned.container_runtime().and_then(|runtime| {
                container_runtime::remove_workspace_containers_for_invocation(
                    runtime,
                    dir_path,
                    Some(owned.invocation()),
                )
            })
        } else {
            Ok(())
        }
    } else if dir_path
        .join(crate::plugins::container::MANAGED_DOCKERFILE_REL_PATH)
        .exists()
    {
        Err(DecapodError::ValidationError(
            "Container runtime provenance is unknown; preserve the workspace and recover its owning engine explicitly.".into(),
        ))
    } else {
        Ok(())
    };
    if let Err(error) = container_cleanup {
        report.skipped.push(SkippedWorkspace {
            path: persisted_path,
            reason: "container_cleanup_failed".to_string(),
            detail: format!(
                "workspace preserved because container cleanup could not be verified: {error}"
            ),
        });
        return Ok(CandidateOutcome::Completed);
    }

    // Advance durable fenced ledger state:
    // Active -> MergedObserved -> CustodyReconciled -> ReclaimEligible
    let mut active_ledger = ledger_rec;
    if let Some(rec) = active_ledger.take() {
        match advance_ledger_to_reclaim_eligible(canonical_main, rec, merge_evidence.clone()) {
            Ok(updated) => active_ledger = Some(updated),
            Err(error) => {
                report.skipped.push(SkippedWorkspace {
                    path: persisted_path,
                    reason: "ledger_fence_conflict".to_string(),
                    detail: error.to_string(),
                });
                return Ok(CandidateOutcome::Completed);
            }
        }
    }

    let observed_worktree_id = workspace::observe_checkout(dir_path).worktree_id;

    // Re-verify identity immediately before deletion!
    if let Some(owned) = ownership.as_ref()
        && let Err(error) = owned.verify()
    {
        report.skipped.push(SkippedWorkspace {
            path: persisted_path,
            reason: "identity_mismatch".to_string(),
            detail: error.to_string(),
        });
        return Ok(CandidateOutcome::Completed);
    }
    if let Some(rec) = active_ledger.as_ref()
        && let Err(error) = workspace_ledger::verify_record_identity(rec)
    {
        report.skipped.push(SkippedWorkspace {
            path: persisted_path,
            reason: "identity_mismatch".to_string(),
            detail: error.to_string(),
        });
        return Ok(CandidateOutcome::Completed);
    }

    // Remove linked worktree via git when registered
    if matching_wt.is_some() {
        let mut args = vec!["worktree", "remove"];
        if options.force {
            args.push("--force");
        }
        args.push(dir_path.to_str().unwrap_or("."));
        let remove_output = Command::new("git")
            .args(["-C", main_repo.to_str().unwrap_or(".")])
            .args(&args)
            .bounded_output(CONTROL_TIMEOUT);
        match remove_output {
            Ok(output) if output.status.success() => {}
            Ok(output) => {
                report.skipped.push(SkippedWorkspace {
                    path: persisted_path,
                    reason: "git_remove_failed".to_string(),
                    detail: format!(
                        "git refused worktree removal: {}; no files were deleted",
                        String::from_utf8_lossy(&output.stderr).trim()
                    ),
                });
                return Ok(CandidateOutcome::Completed);
            }
            Err(error) => {
                report.skipped.push(SkippedWorkspace {
                    path: persisted_path,
                    reason: "git_remove_failed".to_string(),
                    detail: format!(
                        "could not invoke git for worktree removal: {error}; no files were deleted"
                    ),
                });
                return Ok(CandidateOutcome::Completed);
            }
        }
    }

    let container_image_expected = ownership
        .as_ref()
        .is_some_and(|owned| owned.container_expected())
        || active_ledger
            .as_ref()
            .is_some_and(|rec| rec.container_runtime.is_some())
        || dir_path
            .join(crate::plugins::container::MANAGED_DOCKERFILE_REL_PATH)
            .exists();
    if container_image_expected
        && std::env::var_os("DECAPOD_VALIDATE_SKIP_CONTAINER_CLEANUP").is_none()
        && container_runtime::container_runtime_available()
    {
        let _ = container_runtime::remove_workspace_images_for_path(dir_path);
    }

    if dir_path.exists()
        && let Some(owned) = ownership.as_ref()
    {
        owned.verify()?;
    }
    if let Err(error) = fs::remove_dir_all(dir_path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        report.skipped.push(SkippedWorkspace {
            path: persisted_path,
            reason: "workspace_remove_failed".into(),
            detail: format!("workspace cleanup incomplete: {error}"),
        });
        return Ok(CandidateOutcome::Completed);
    }

    if !is_cloud && !observed_worktree_id.is_empty() {
        let _ = todo::release_authoring_binding(
            &main_repo.join(".decapod/data"),
            &observed_worktree_id,
            &crate::current_agent_id(),
            &options.trigger,
        );
    }

    // Persist immutable reclaim receipt (with privacy-sanitized Dactyl 0.24.0
    // CleanupEffectReceipt) on ledger record and report to Propodus #299 if applicable.
    let mut receipt_id = None;
    let resource_id_label = active_ledger
        .as_ref()
        .map(|r| r.resource_id.clone())
        .unwrap_or_else(|| {
            workspace_ledger::deterministic_resource_id(
                if is_standalone_clone {
                    &ManagedResourceKind::StandaloneClone
                } else {
                    &ManagedResourceKind::LinkedWorktree
                },
                dir_path,
            )
        });
    let trigger_digest = merge_evidence
        .as_ref()
        .and_then(|e| e.forge_observation_digest.clone());
    let cleanup_effect = workspace_ledger::build_sanitized_cleanup_receipt(
        active_ledger.as_ref(),
        &resource_id_label,
        dactyl_db::RunnerBackendKind::LocalScratchFs,
        dactyl_db::RunnerStoreScope::HostFs,
        dactyl_db::CleanupTargetKind::ScratchDirectory,
        dactyl_db::CleanupEffectOutcome::CompletedVerified,
        &prune_reason,
        usage.physical_bytes,
        usage.apparent_bytes,
        trigger_digest,
        !dir_path.exists(),
        None,
    )
    .ok();
    let cleanup_effect_digest = cleanup_effect.as_ref().map(|e| e.effect_digest.clone());
    let sanitized_summary = cleanup_effect.as_ref().map(|eff| {
        workspace_ledger::sanitized_reclaim_summary(eff, kind_str, true, false, true, 0)
    });
    if let (Some(target), Some(eff)) = (cloud_retirement_target.as_ref(), cleanup_effect.as_ref()) {
        let _ = effective_cloud_resolver.record_reclaim_receipt(target, eff, true, false);
    }
    if let Some(rec) = active_ledger.as_ref() {
        let rid = crate::core::ulid::new_ulid();
        let receipt = ReclaimReceipt {
            receipt_id: rid.clone(),
            reclaimed_at: time::now_epoch_z(),
            reason: prune_reason.clone(),
            physical_bytes_reclaimed: usage.physical_bytes,
            apparent_bytes_reclaimed: usage.apparent_bytes,
            actor: crate::current_agent_id(),
            generation: rec.generation.saturating_add(1),
            merge_evidence: merge_evidence.clone(),
            cleanup_effect_receipt: cleanup_effect,
            sanitized_summary,
        };
        let _ = workspace_ledger::transition_state(
            canonical_main,
            &rec.resource_id,
            rec.generation,
            ManagedResourceState::Reclaimed,
            TransitionPayload {
                merge_evidence: merge_evidence.clone(),
                reclaim_receipt: Some(receipt),
                ..Default::default()
            },
        );
        receipt_id = Some(rid);
    }

    report.physical_bytes_reclaimed = report
        .physical_bytes_reclaimed
        .saturating_add(usage.physical_bytes);
    report.apparent_bytes_reclaimed = report
        .apparent_bytes_reclaimed
        .saturating_add(usage.apparent_bytes);
    report.reclaimed.push(ReclaimedResourceSummary {
        path: persisted_path,
        kind: kind_str.to_string(),
        reason: prune_reason,
        physical_bytes: usage.physical_bytes,
        apparent_bytes: usage.apparent_bytes,
        resource_id: active_ledger.as_ref().map(|r| r.resource_id.clone()),
        receipt_id,
        cleanup_effect_digest,
        merge_strategy: merge_evidence.as_ref().map(|e| e.strategy),
    });
    Ok(CandidateOutcome::Completed)
}

fn reclaim_build_scratch_candidate(
    canonical_main: &Path,
    rec: &ManagedResourceRecord,
    options: &GcOptions,
    cutoff_epoch: Option<u64>,
    deadline: Option<Instant>,
    report: &mut GcReport,
) -> CandidateOutcome {
    if deadline_expired(deadline) {
        return CandidateOutcome::BudgetExpired;
    }

    let path = &rec.canonical_path;
    let display_path = path.to_string_lossy().to_string();
    if !path.exists() {
        if !options.dry_run {
            if deadline_expired(deadline) {
                return CandidateOutcome::BudgetExpired;
            }
            let mut cur = rec.clone();
            if cur.state == ManagedResourceState::Active
                && let Ok(next) = workspace_ledger::transition_state(
                    canonical_main,
                    &cur.resource_id,
                    cur.generation,
                    ManagedResourceState::ReclaimEligible,
                    TransitionPayload::default(),
                )
            {
                cur = next;
            }
            let absent_effect = workspace_ledger::build_sanitized_cleanup_receipt(
                Some(&cur),
                &cur.resource_id,
                dactyl_db::RunnerBackendKind::LocalScratchFs,
                dactyl_db::RunnerStoreScope::HostFs,
                dactyl_db::CleanupTargetKind::ScratchDirectory,
                dactyl_db::CleanupEffectOutcome::AlreadyAbsentIdempotent,
                "scratch_already_removed",
                0,
                0,
                None,
                true,
                None,
            )
            .ok();
            let sanitized_summary = absent_effect.as_ref().map(|eff| {
                workspace_ledger::sanitized_reclaim_summary(
                    eff,
                    "build_scratch",
                    false,
                    false,
                    true,
                    0,
                )
            });
            let receipt = ReclaimReceipt {
                receipt_id: crate::core::ulid::new_ulid(),
                reclaimed_at: time::now_epoch_z(),
                reason: "scratch_already_removed".to_string(),
                physical_bytes_reclaimed: 0,
                apparent_bytes_reclaimed: 0,
                actor: crate::current_agent_id(),
                generation: cur.generation.saturating_add(1),
                merge_evidence: None,
                cleanup_effect_receipt: absent_effect,
                sanitized_summary,
            };
            let _ = workspace_ledger::transition_state(
                canonical_main,
                &cur.resource_id,
                cur.generation,
                ManagedResourceState::Reclaimed,
                TransitionPayload {
                    reclaim_receipt: Some(receipt),
                    ..Default::default()
                },
            );
        }
        return CandidateOutcome::Completed;
    }

    if let Some(cutoff) = cutoff_epoch {
        let mtime = fs::symlink_metadata(path)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(u64::MAX);
        if mtime > cutoff {
            return CandidateOutcome::Completed;
        }
    }

    // Preserve while owning process is still live unless explicitly marked ReclaimEligible
    if rec.state != ManagedResourceState::ReclaimEligible
        && is_owner_process_alive(rec.owner.owner_pid)
    {
        report.skipped.push(SkippedWorkspace {
            path: display_path,
            reason: "scratch_owner_active".to_string(),
            detail: format!(
                "build scratch owner process {} is still active",
                rec.owner.owner_pid.unwrap_or_default()
            ),
        });
        return CandidateOutcome::Completed;
    }

    if let Err(error) = workspace_ledger::verify_record_identity(rec) {
        report.skipped.push(SkippedWorkspace {
            path: display_path,
            reason: "identity_mismatch".to_string(),
            detail: error.to_string(),
        });
        return CandidateOutcome::Completed;
    }

    let Some(usage) = workspace_storage::measure_directory_bytes_until(path, deadline) else {
        return CandidateOutcome::BudgetExpired;
    };
    if deadline_expired(deadline) {
        return CandidateOutcome::BudgetExpired;
    }

    if options.dry_run {
        report.would_reclaim.push(ReclaimedResourceSummary {
            path: display_path,
            kind: "build_scratch".to_string(),
            reason: "build_scratch_finished".to_string(),
            physical_bytes: usage.physical_bytes,
            apparent_bytes: usage.apparent_bytes,
            resource_id: Some(rec.resource_id.clone()),
            receipt_id: None,
            cleanup_effect_digest: None,
            merge_strategy: None,
        });
        return CandidateOutcome::Completed;
    }

    let mut cur = rec.clone();
    if cur.state == ManagedResourceState::Active {
        match workspace_ledger::transition_state(
            canonical_main,
            &cur.resource_id,
            cur.generation,
            ManagedResourceState::ReclaimEligible,
            TransitionPayload::default(),
        ) {
            Ok(next) => cur = next,
            Err(error) => {
                report.skipped.push(SkippedWorkspace {
                    path: display_path,
                    reason: "ledger_fence_conflict".to_string(),
                    detail: error.to_string(),
                });
                return CandidateOutcome::Completed;
            }
        }
    }

    // Prefer Dactyl 0.24.0 LocalScratchDriver when ownership sidecar is present;
    // otherwise execute identity-verified removal and seal a sanitized CleanupEffectReceipt.
    let cleanup_effect = if path.join(dactyl_db::SCRATCH_OWNERSHIP_SIDECAR).is_file() {
        match retire_scratch_via_dactyl_driver(&cur, None) {
            Ok(eff) => Some(eff),
            Err(error) => {
                report.skipped.push(SkippedWorkspace {
                    path: display_path,
                    reason: "dactyl_scratch_driver_refused".to_string(),
                    detail: error.to_string(),
                });
                return CandidateOutcome::Completed;
            }
        }
    } else {
        if let Err(error) = fs::remove_dir_all(path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            report.skipped.push(SkippedWorkspace {
                path: display_path,
                reason: "scratch_remove_failed".to_string(),
                detail: error.to_string(),
            });
            return CandidateOutcome::Completed;
        }
        workspace_ledger::build_sanitized_cleanup_receipt(
            Some(&cur),
            &cur.resource_id,
            dactyl_db::RunnerBackendKind::LocalScratchFs,
            dactyl_db::RunnerStoreScope::HostFs,
            dactyl_db::CleanupTargetKind::ScratchDirectory,
            dactyl_db::CleanupEffectOutcome::CompletedVerified,
            "build_scratch_finished",
            usage.physical_bytes,
            usage.apparent_bytes,
            None,
            !path.exists(),
            None,
        )
        .ok()
    };
    let cleanup_effect_digest = cleanup_effect.as_ref().map(|e| e.effect_digest.clone());
    let sanitized_summary = cleanup_effect.as_ref().map(|eff| {
        workspace_ledger::sanitized_reclaim_summary(eff, "build_scratch", false, false, true, 0)
    });

    let rid = crate::core::ulid::new_ulid();
    let receipt = ReclaimReceipt {
        receipt_id: rid.clone(),
        reclaimed_at: time::now_epoch_z(),
        reason: "build_scratch_finished".to_string(),
        physical_bytes_reclaimed: usage.physical_bytes,
        apparent_bytes_reclaimed: usage.apparent_bytes,
        actor: crate::current_agent_id(),
        generation: cur.generation.saturating_add(1),
        merge_evidence: None,
        cleanup_effect_receipt: cleanup_effect,
        sanitized_summary,
    };
    let _ = workspace_ledger::transition_state(
        canonical_main,
        &cur.resource_id,
        cur.generation,
        ManagedResourceState::Reclaimed,
        TransitionPayload {
            reclaim_receipt: Some(receipt),
            ..Default::default()
        },
    );

    report.physical_bytes_reclaimed = report
        .physical_bytes_reclaimed
        .saturating_add(usage.physical_bytes);
    report.apparent_bytes_reclaimed = report
        .apparent_bytes_reclaimed
        .saturating_add(usage.apparent_bytes);
    report.reclaimed.push(ReclaimedResourceSummary {
        path: display_path,
        kind: "build_scratch".to_string(),
        reason: "build_scratch_finished".to_string(),
        physical_bytes: usage.physical_bytes,
        apparent_bytes: usage.apparent_bytes,
        resource_id: Some(cur.resource_id),
        receipt_id: Some(rid),
        cleanup_effect_digest,
        merge_strategy: None,
    });
    CandidateOutcome::Completed
}

fn advance_ledger_to_reclaim_eligible(
    canonical_main: &Path,
    mut rec: ManagedResourceRecord,
    merge_evidence: Option<MergeEvidence>,
) -> Result<ManagedResourceRecord, DecapodError> {
    if rec.state == ManagedResourceState::Blocked {
        rec = workspace_ledger::transition_state(
            canonical_main,
            &rec.resource_id,
            rec.generation,
            ManagedResourceState::Active,
            TransitionPayload::default(),
        )?;
    }
    if rec.state == ManagedResourceState::Active {
        rec = workspace_ledger::transition_state(
            canonical_main,
            &rec.resource_id,
            rec.generation,
            ManagedResourceState::MergedObserved,
            TransitionPayload {
                merge_evidence: merge_evidence.clone(),
                ..Default::default()
            },
        )?;
    }
    if rec.state == ManagedResourceState::MergedObserved {
        rec = workspace_ledger::transition_state(
            canonical_main,
            &rec.resource_id,
            rec.generation,
            ManagedResourceState::CustodyReconciled,
            TransitionPayload {
                merge_evidence: merge_evidence.clone(),
                ..Default::default()
            },
        )?;
    }
    if rec.state == ManagedResourceState::CustodyReconciled {
        rec = workspace_ledger::transition_state(
            canonical_main,
            &rec.resource_id,
            rec.generation,
            ManagedResourceState::ReclaimEligible,
            TransitionPayload {
                merge_evidence,
                ..Default::default()
            },
        )?;
    }
    Ok(rec)
}

#[allow(clippy::too_many_arguments)]
fn evaluate_staleness_and_merge(
    main_repo: &Path,
    dir_path: &Path,
    dir_name: &str,
    matching_wt: Option<&WorktreeInfo>,
    is_standalone_clone: bool,
    tasks: &[todo::Task],
    is_cloud: bool,
    base_branch: &str,
    pr_provider: Option<&dyn PrMergeProvider>,
    deadline: Option<Instant>,
    canonical_refs_cache: &mut Option<Result<HashMap<String, String>, String>>,
    skipped: &mut Vec<SkippedWorkspace>,
    persisted_path: &str,
) -> StalenessEvaluation {
    if deadline_expired(deadline) {
        return StalenessEvaluation::BudgetExpired;
    }
    if (matching_wt.is_some() || is_standalone_clone) && canonical_refs_cache.is_none() {
        match load_canonical_refs(main_repo, deadline) {
            BoundedResult::BudgetExpired => return StalenessEvaluation::BudgetExpired,
            BoundedResult::Ready(loaded) => *canonical_refs_cache = Some(loaded),
        }
    }
    let canonical_refs = canonical_refs_cache
        .as_ref()
        .and_then(|res| res.as_ref().ok());

    if let Some(wt) = matching_wt {
        if let Some(ref_name) = &wt.branch {
            let (branch_exists, ref_head_oid) = if let Some(refs) = canonical_refs {
                match refs.get(ref_name) {
                    Some(oid) => (true, Some(oid.clone())),
                    None => (false, None),
                }
            } else {
                let Some(timeout) = remaining_timeout(deadline, CONTROL_TIMEOUT) else {
                    return StalenessEvaluation::BudgetExpired;
                };
                let show_ref_out = Command::new("git")
                    .args([
                        "-C",
                        main_repo.to_str().unwrap_or("."),
                        "show-ref",
                        "--verify",
                        "--quiet",
                        ref_name,
                    ])
                    .bounded_output(timeout);
                let exists = match show_ref_out {
                    Ok(out) if out.status.success() => true,
                    Ok(out) if out.status.code() == Some(1) => false,
                    result => {
                        if deadline_expired(deadline) {
                            return StalenessEvaluation::BudgetExpired;
                        }
                        let detail = match result {
                            Ok(out) => String::from_utf8_lossy(&out.stderr).into_owned(),
                            Err(error) => error.to_string(),
                        };
                        skipped.push(SkippedWorkspace {
                            path: persisted_path.to_string(),
                            reason: "branch_status_unavailable".into(),
                            detail: format!(
                                "could not establish branch state; workspace preserved: {detail}"
                            ),
                        });
                        return StalenessEvaluation::NotStale;
                    }
                };
                (exists, None)
            };
            if deadline_expired(deadline) {
                return StalenessEvaluation::BudgetExpired;
            }

            if !branch_exists {
                // Even if the branch ref was deleted, verify the checkout HEAD is merged
                // so a deleted ref never silently discards unmerged local commits!
                let head_oid = match wt.head.clone() {
                    Some(head) => Some(head),
                    None => match git_rev_parse_bounded(dir_path, "HEAD", deadline) {
                        BoundedResult::Ready(head) => head,
                        BoundedResult::BudgetExpired => return StalenessEvaluation::BudgetExpired,
                    },
                };
                if let Some(head) = head_oid {
                    match verify_merge_checked(
                        main_repo,
                        dir_path,
                        ref_name.strip_prefix("refs/heads/").unwrap_or(ref_name),
                        &head,
                        base_branch,
                        pr_provider,
                        true,
                        deadline,
                        canonical_refs,
                    ) {
                        MergeCheck::BudgetExpired => return StalenessEvaluation::BudgetExpired,
                        MergeCheck::Verification(verification) => match *verification {
                            MergeVerification::Verified(ev) => {
                                return StalenessEvaluation::Eligible {
                                    reason: "branch_deleted".to_string(),
                                    merge_evidence: Some(Box::new(ev)),
                                };
                            }
                            MergeVerification::NotMerged(reason) => {
                                skipped.push(SkippedWorkspace {
                                    path: persisted_path.to_string(),
                                    reason: "unmerged_deleted_branch".into(),
                                    detail: format!(
                                        "branch ref was deleted but HEAD {head} is not verified merged into {base_branch}: {reason}"
                                    ),
                                });
                                return StalenessEvaluation::NotStale;
                            }
                            MergeVerification::Unavailable(reason) => {
                                skipped.push(SkippedWorkspace {
                                    path: persisted_path.to_string(),
                                    reason: "merge_verification_unavailable".into(),
                                    detail: reason,
                                });
                                return StalenessEvaluation::NotStale;
                            }
                        },
                    }
                }
                return StalenessEvaluation::Eligible {
                    reason: "branch_deleted".to_string(),
                    merge_evidence: None,
                };
            }

            let (potential_stale, prune_reason) =
                classify_task_staleness(tasks, is_cloud, dir_name, Some(ref_name));
            if !potential_stale {
                return StalenessEvaluation::NotStale;
            }

            let short_branch = ref_name.strip_prefix("refs/heads/").unwrap_or(ref_name);
            let head_oid = match ref_head_oid {
                Some(head) => head,
                None => match git_rev_parse_bounded(main_repo, ref_name, deadline) {
                    BoundedResult::Ready(Some(head)) => head,
                    BoundedResult::Ready(None) => return StalenessEvaluation::NotStale,
                    BoundedResult::BudgetExpired => return StalenessEvaluation::BudgetExpired,
                },
            };
            match verify_merge_checked(
                main_repo,
                dir_path,
                short_branch,
                &head_oid,
                base_branch,
                pr_provider,
                true,
                deadline,
                canonical_refs,
            ) {
                MergeCheck::BudgetExpired => StalenessEvaluation::BudgetExpired,
                MergeCheck::Verification(verification) => match *verification {
                    MergeVerification::Verified(ev) => StalenessEvaluation::Eligible {
                        reason: prune_reason,
                        merge_evidence: Some(Box::new(ev)),
                    },
                    MergeVerification::NotMerged(_) => StalenessEvaluation::NotStale,
                    MergeVerification::Unavailable(reason) => {
                        skipped.push(SkippedWorkspace {
                            path: persisted_path.to_string(),
                            reason: "merge_verification_unavailable".into(),
                            detail: reason,
                        });
                        StalenessEvaluation::NotStale
                    }
                },
            }
        } else {
            // Detached HEAD worktree
            let (potential_stale, prune_reason) =
                classify_task_staleness(tasks, is_cloud, dir_name, None);
            if !potential_stale {
                return StalenessEvaluation::NotStale;
            }
            let head_oid = match wt.head.clone() {
                Some(head) => head,
                None => match git_rev_parse_bounded(dir_path, "HEAD", deadline) {
                    BoundedResult::Ready(Some(head)) => head,
                    BoundedResult::Ready(None) => return StalenessEvaluation::NotStale,
                    BoundedResult::BudgetExpired => return StalenessEvaluation::BudgetExpired,
                },
            };
            match verify_merge_checked(
                main_repo,
                dir_path,
                "HEAD",
                &head_oid,
                base_branch,
                pr_provider,
                true,
                deadline,
                canonical_refs,
            ) {
                MergeCheck::BudgetExpired => StalenessEvaluation::BudgetExpired,
                MergeCheck::Verification(verification) => match *verification {
                    MergeVerification::Verified(ev) => StalenessEvaluation::Eligible {
                        reason: prune_reason,
                        merge_evidence: Some(Box::new(ev)),
                    },
                    MergeVerification::NotMerged(_) => StalenessEvaluation::NotStale,
                    MergeVerification::Unavailable(reason) => {
                        skipped.push(SkippedWorkspace {
                            path: persisted_path.to_string(),
                            reason: "merge_verification_unavailable".into(),
                            detail: reason,
                        });
                        StalenessEvaluation::NotStale
                    }
                },
            }
        }
    } else if is_standalone_clone {
        // Standalone clone: inspect its own HEAD and current branch, check task & merge!
        let clone_branch = match git_current_branch_optional_bounded(dir_path, deadline) {
            BoundedResult::Ready(branch) => branch,
            BoundedResult::BudgetExpired => return StalenessEvaluation::BudgetExpired,
        };
        let (potential_stale, prune_reason) =
            classify_task_staleness(tasks, is_cloud, dir_name, clone_branch.as_deref());
        if !potential_stale {
            return StalenessEvaluation::NotStale;
        }
        let head_oid = match git_rev_parse_bounded(dir_path, "HEAD", deadline) {
            BoundedResult::Ready(Some(head)) => head,
            BoundedResult::Ready(None) => {
                skipped.push(SkippedWorkspace {
                    path: persisted_path.to_string(),
                    reason: "branch_status_unavailable".into(),
                    detail: "could not resolve HEAD in standalone clone; preserving workspace"
                        .into(),
                });
                return StalenessEvaluation::NotStale;
            }
            BoundedResult::BudgetExpired => return StalenessEvaluation::BudgetExpired,
        };
        let branch_label = clone_branch.as_deref().unwrap_or("HEAD");
        match verify_merge_checked(
            main_repo,
            dir_path,
            branch_label,
            &head_oid,
            base_branch,
            pr_provider,
            false,
            deadline,
            canonical_refs,
        ) {
            MergeCheck::BudgetExpired => StalenessEvaluation::BudgetExpired,
            MergeCheck::Verification(verification) => match *verification {
                MergeVerification::Verified(ev) => StalenessEvaluation::Eligible {
                    reason: prune_reason,
                    merge_evidence: Some(Box::new(ev)),
                },
                MergeVerification::NotMerged(_) => StalenessEvaluation::NotStale,
                MergeVerification::Unavailable(reason) => {
                    skipped.push(SkippedWorkspace {
                        path: persisted_path.to_string(),
                        reason: "merge_verification_unavailable".into(),
                        detail: reason,
                    });
                    StalenessEvaluation::NotStale
                }
            },
        }
    } else {
        // Owned non-git residue directory (e.g. interrupted reserve before git worktree/clone)
        StalenessEvaluation::Eligible {
            reason: "not_registered".to_string(),
            merge_evidence: None,
        }
    }
}

fn classify_task_staleness(
    tasks: &[todo::Task],
    is_cloud: bool,
    dir_name: &str,
    ref_name: Option<&str>,
) -> (bool, String) {
    if is_cloud {
        // Cloud custody was already explicitly verified as Released before reaching here.
        return (true, "cloud_custody_released".to_string());
    }
    let dir_lower = dir_name.to_lowercase();
    let branch_lower = ref_name.map(|r| r.to_lowercase());
    let mut matched_tasks = Vec::new();
    for t in tasks {
        if !t.hash.is_empty() {
            let hash_lower = t.hash.to_lowercase();
            let id_lower = t.id.to_lowercase();
            let in_dir = dir_lower.contains(&hash_lower) || dir_lower.contains(&id_lower);
            let in_branch = branch_lower
                .as_deref()
                .is_some_and(|b| b.contains(&hash_lower) || b.contains(&id_lower));
            if in_dir || in_branch {
                matched_tasks.push(t);
            }
        }
    }
    if matched_tasks.is_empty() {
        return (true, "no_matching_task".to_string());
    }
    let all_completed = matched_tasks
        .iter()
        .all(|t| t.status == "done" || t.status == "archived");
    if all_completed {
        return (true, "task_completed".to_string());
    }
    let no_active_claim = matched_tasks.iter().all(|t| t.assigned_to.is_empty());
    if no_active_claim {
        return (true, "no_active_claim".to_string());
    }
    (false, String::new())
}

/// Verify whether `head_oid` from `candidate_dir` has been authentically merged
/// into `base_branch` of `main_repo`.
///
/// Supports:
/// 1. Fast-forward & merge-commit ancestry (`git merge-base --is-ancestor`).
/// 2. Rebase patch-equivalence (`git cherry <base_oid> <head_oid>`).
/// 3. Authenticated PR squash/merge verification via `PrMergeProvider`, rejecting
///    closed-unmerged, draft, fork collisions, head OID mismatches, and offline errors.
pub fn verify_merge(
    main_repo: &Path,
    candidate_dir: &Path,
    branch: &str,
    head_oid: &str,
    base_branch: &str,
    pr_provider: Option<&dyn PrMergeProvider>,
) -> MergeVerification {
    match verify_merge_checked(
        main_repo,
        candidate_dir,
        branch,
        head_oid,
        base_branch,
        pr_provider,
        true,
        None,
        None,
    ) {
        MergeCheck::Verification(verification) => *verification,
        MergeCheck::BudgetExpired => {
            MergeVerification::Unavailable("merge verification deadline expired".to_string())
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn verify_merge_checked(
    main_repo: &Path,
    candidate_dir: &Path,
    branch: &str,
    head_oid: &str,
    base_branch: &str,
    pr_provider: Option<&dyn PrMergeProvider>,
    allow_local_only: bool,
    deadline: Option<Instant>,
    canonical_refs: Option<&HashMap<String, String>>,
) -> MergeCheck {
    if deadline_expired(deadline) {
        return MergeCheck::BudgetExpired;
    }
    if !allow_local_only && pr_provider.is_none() {
        return MergeCheck::of(MergeVerification::Unavailable(
            "standalone clone requires authenticated pull request merge evidence".to_string(),
        ));
    }
    let repo_slug = workspace_ledger::canonical_repo_id(main_repo);
    let protected_base_oids = if allow_local_only {
        if let Some(refs) = canonical_refs {
            collect_verified_base_oids_from_refs(refs, base_branch)
        } else {
            match collect_verified_base_oids_bounded(main_repo, base_branch, deadline) {
                BoundedResult::Ready(oids) => oids,
                BoundedResult::BudgetExpired => return MergeCheck::BudgetExpired,
            }
        }
    } else {
        let origin_ref = format!("refs/remotes/origin/{base_branch}");
        if let Some(refs) = canonical_refs {
            refs.get(&origin_ref)
                .map(|oid| (origin_ref, oid.clone()))
                .into_iter()
                .collect()
        } else {
            match git_rev_parse_bounded(main_repo, &origin_ref, deadline) {
                BoundedResult::Ready(oid) => oid.map(|oid| (origin_ref, oid)).into_iter().collect(),
                BoundedResult::BudgetExpired => return MergeCheck::BudgetExpired,
            }
        }
    };
    if protected_base_oids.is_empty() {
        return MergeCheck::of(MergeVerification::Unavailable(format!(
            "cannot resolve verified base commit for {base_branch}"
        )));
    }

    let (primary_base_label, primary_base_oid) = &protected_base_oids[0];

    if allow_local_only {
        // 1. Direct Git ancestry check against verified base OIDs (merge commit or fast-forward)
        for (ref_label, base_oid) in &protected_base_oids {
            let is_ancestor = if head_oid == base_oid {
                true
            } else {
                match git_is_ancestor_bounded(main_repo, head_oid, base_oid, deadline) {
                    BoundedResult::Ready(value) => value,
                    BoundedResult::BudgetExpired => return MergeCheck::BudgetExpired,
                }
            };
            if is_ancestor {
                let strategy = if head_oid == base_oid {
                    MergeStrategy::FastForward
                } else {
                    MergeStrategy::MergeCommit
                };
                return MergeCheck::of(MergeVerification::Verified(MergeEvidence {
                    repo: repo_slug,
                    pr_number: None,
                    head_oid: head_oid.to_string(),
                    base_branch: ref_label.clone(),
                    base_oid: base_oid.clone(),
                    merge_commit_oid: Some(base_oid.clone()),
                    strategy,
                    patch_equivalence: true,
                    observed_at: time::now_epoch_z(),
                    source: "git_ancestry_verified".to_string(),
                    forge_observation_digest: None,
                }));
            }
        }

        // 2. Rebase patch-equivalence via `git cherry` (works when commits are reachable in main_repo,
        //    or via patch-id comparison for standalone clones).
        let commit_in_main = match git_commit_exists_bounded(main_repo, head_oid, deadline) {
            BoundedResult::Ready(exists) => exists,
            BoundedResult::BudgetExpired => return MergeCheck::BudgetExpired,
        };
        if commit_in_main {
            let cherry_applied = match verify_git_cherry_all_applied_bounded(
                main_repo,
                primary_base_oid,
                head_oid,
                deadline,
            ) {
                BoundedResult::Ready(applied) => applied,
                BoundedResult::BudgetExpired => return MergeCheck::BudgetExpired,
            };
            if cherry_applied {
                return MergeCheck::of(MergeVerification::Verified(MergeEvidence {
                    repo: repo_slug,
                    pr_number: None,
                    head_oid: head_oid.to_string(),
                    base_branch: primary_base_label.clone(),
                    base_oid: primary_base_oid.clone(),
                    merge_commit_oid: None,
                    strategy: MergeStrategy::Rebase,
                    patch_equivalence: true,
                    observed_at: time::now_epoch_z(),
                    source: "git_cherry_patch_equivalent".to_string(),
                    forge_observation_digest: None,
                }));
            }
        }

        // For standalone clones whose commits are only in the clone object DB, compare patch-ids
        // between clone's `origin/<base>..HEAD` and `main_repo`'s recent base commits!
        if !commit_in_main && candidate_dir.join(".git").is_dir() {
            let equivalent = match verify_standalone_clone_patch_equivalence_bounded(
                main_repo,
                candidate_dir,
                primary_base_oid,
                head_oid,
                deadline,
            ) {
                BoundedResult::Ready(eq) => eq,
                BoundedResult::BudgetExpired => return MergeCheck::BudgetExpired,
            };
            if equivalent {
                return MergeCheck::of(MergeVerification::Verified(MergeEvidence {
                    repo: repo_slug,
                    pr_number: None,
                    head_oid: head_oid.to_string(),
                    base_branch: primary_base_label.clone(),
                    base_oid: primary_base_oid.clone(),
                    merge_commit_oid: None,
                    strategy: MergeStrategy::Rebase,
                    patch_equivalence: true,
                    observed_at: time::now_epoch_z(),
                    source: "git_patch_id_equivalent".to_string(),
                    forge_observation_digest: None,
                }));
            }
        }
    }

    // 3. Authenticated PR merge verification (squash / merge commit via PR metadata)
    if let Some(provider) = pr_provider {
        if deadline_expired(deadline) {
            return MergeCheck::BudgetExpired;
        }
        let lookup = provider.lookup_pr(&repo_slug, branch, head_oid);
        if deadline_expired(deadline) {
            return MergeCheck::BudgetExpired;
        }
        match lookup {
            Err(error) => {
                return MergeCheck::of(MergeVerification::Unavailable(format!(
                    "authenticated PR merge verification unavailable (fail-closed): {error}"
                )));
            }
            Ok(None) => {
                return MergeCheck::of(MergeVerification::NotMerged(
                    "no authenticated merged PR found for head commit".to_string(),
                ));
            }
            Ok(Some(pr)) => {
                if !allow_local_only
                    && (pr.number == 0
                        || pr.head_repo.is_none()
                        || pr
                            .observation_digest
                            .as_deref()
                            .is_none_or(|digest| digest.trim().is_empty()))
                {
                    return MergeCheck::of(MergeVerification::Unavailable(
                        "standalone clone requires a complete authenticated forge observation"
                            .to_string(),
                    ));
                }
                // Reject fork / repository collision!
                if !pr.repo.eq_ignore_ascii_case(&repo_slug) {
                    return MergeCheck::of(MergeVerification::NotMerged(format!(
                        "pr_repo_mismatch: expected {repo_slug}, got {}",
                        pr.repo
                    )));
                }
                if let Some(head_repo) = pr.head_repo.as_deref()
                    && !head_repo.eq_ignore_ascii_case(&repo_slug)
                {
                    return MergeCheck::of(MergeVerification::NotMerged(format!(
                        "fork_collision: PR #{} head repo {head_repo} does not match canonical repo {repo_slug}",
                        pr.number
                    )));
                }
                if pr.is_draft {
                    return MergeCheck::of(MergeVerification::NotMerged(format!(
                        "pr_is_draft: PR #{} is a draft",
                        pr.number
                    )));
                }
                if !pr.merged || !pr.state.eq_ignore_ascii_case("MERGED") || pr.merged_at.is_none()
                {
                    return MergeCheck::of(MergeVerification::NotMerged(format!(
                        "pr_not_merged: PR #{} state={} merged={}",
                        pr.number, pr.state, pr.merged
                    )));
                }
                if pr.head_oid != head_oid {
                    return MergeCheck::of(MergeVerification::NotMerged(format!(
                        "pr_head_oid_mismatch: PR #{} merged head {} != local head {head_oid}",
                        pr.number, pr.head_oid
                    )));
                }
                if pr.base_ref != base_branch {
                    return MergeCheck::of(MergeVerification::NotMerged(format!(
                        "pr_base_ref_mismatch: PR #{} targeted {} != {base_branch}",
                        pr.number, pr.base_ref
                    )));
                }
                let Some(merge_commit) = pr.merge_commit_oid.as_deref() else {
                    return MergeCheck::of(MergeVerification::NotMerged(format!(
                        "pr_missing_merge_commit: PR #{} has no merge_commit_oid",
                        pr.number
                    )));
                };
                let merge_in_base = match git_is_ancestor_bounded(
                    main_repo,
                    merge_commit,
                    primary_base_oid,
                    deadline,
                ) {
                    BoundedResult::Ready(value) => value,
                    BoundedResult::BudgetExpired => return MergeCheck::BudgetExpired,
                };
                if !merge_in_base {
                    return MergeCheck::of(MergeVerification::Unavailable(format!(
                        "merge commit {merge_commit} for PR #{} is not yet in local base {primary_base_oid}; fetch base before reclaiming",
                        pr.number
                    )));
                }
<<<<<<< HEAD
                // Verify patch equivalence between the branch diff and the squash/merge commit!
                let patch_equiv = match verify_squash_or_merge_patch_equivalence_bounded(
||||||| 8fd6a0de1
                // Verify patch equivalence between the branch diff and the squash/merge commit!
                let patch_equiv = verify_squash_or_merge_patch_equivalence(
=======
                // Check the branch changes against the authenticated integration tree.
                let patch_equiv = verify_squash_or_merge_patch_equivalence(
>>>>>>> origin/master
                    main_repo,
                    candidate_dir,
                    base_branch,
                    primary_base_oid,
                    head_oid,
                    merge_commit,
                    deadline,
                ) {
                    BoundedResult::Ready(value) => value,
                    BoundedResult::BudgetExpired => return MergeCheck::BudgetExpired,
                };
                if !patch_equiv {
                    return MergeCheck::of(MergeVerification::NotMerged(format!(
                        "patch_equivalence_failed: local head {head_oid} contains changes not represented in merge commit {merge_commit}"
                    )));
                }
                let head_in_merge =
                    match git_is_ancestor_bounded(main_repo, head_oid, merge_commit, deadline) {
                        BoundedResult::Ready(value) => value,
                        BoundedResult::BudgetExpired => return MergeCheck::BudgetExpired,
                    };
                let strategy = if head_in_merge {
                    MergeStrategy::MergeCommit
                } else {
                    MergeStrategy::Squash
                };
                return MergeCheck::of(MergeVerification::Verified(MergeEvidence {
                    repo: repo_slug,
                    pr_number: Some(pr.number),
                    head_oid: head_oid.to_string(),
                    base_branch: base_branch.to_string(),
                    base_oid: primary_base_oid.clone(),
                    merge_commit_oid: Some(merge_commit.to_string()),
                    strategy,
                    patch_equivalence: true,
                    observed_at: time::now_epoch_z(),
                    source: "authenticated_pr_verified".to_string(),
                    forge_observation_digest: pr.observation_digest.clone(),
                }));
            }
        }
    }

    MergeCheck::of(MergeVerification::NotMerged(format!(
        "commit {head_oid} is not verified merged into {base_branch}"
    )))
}

fn collect_verified_base_oids(main_repo: &Path, base_branch: &str) -> Vec<(String, String)> {
    match collect_verified_base_oids_bounded(main_repo, base_branch, None) {
        BoundedResult::Ready(oids) => oids,
        BoundedResult::BudgetExpired => Vec::new(),
    }
}

fn collect_verified_base_oids_from_refs(
    canonical_refs: &HashMap<String, String>,
    base_branch: &str,
) -> Vec<(String, String)> {
    let mut candidates = vec![
        format!("refs/remotes/origin/{base_branch}"),
        format!("refs/heads/{base_branch}"),
    ];
    for fallback in ["main", "master"] {
        if fallback != base_branch {
            candidates.push(format!("refs/remotes/origin/{fallback}"));
            candidates.push(format!("refs/heads/{fallback}"));
        }
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for r in candidates {
        if let Some(oid) = canonical_refs.get(&r)
            && seen.insert(oid.clone())
        {
            out.push((r, oid.clone()));
        }
    }
    out
}

fn collect_verified_base_oids_bounded(
    main_repo: &Path,
    base_branch: &str,
    deadline: Option<Instant>,
) -> BoundedResult<Vec<(String, String)>> {
    let mut candidates = vec![
        format!("refs/remotes/origin/{base_branch}"),
        format!("refs/heads/{base_branch}"),
    ];
    for fallback in ["main", "master"] {
        if fallback != base_branch {
            candidates.push(format!("refs/remotes/origin/{fallback}"));
            candidates.push(format!("refs/heads/{fallback}"));
        }
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for r in candidates {
        match git_rev_parse_bounded(main_repo, &r, deadline) {
            BoundedResult::BudgetExpired => return BoundedResult::BudgetExpired,
            BoundedResult::Ready(Some(oid)) => {
                if seen.insert(oid.clone()) {
                    out.push((r, oid));
                }
            }
            BoundedResult::Ready(None) => {}
        }
    }
    BoundedResult::Ready(out)
}

fn git_rev_parse_bounded(
    repo: &Path,
    rev: &str,
    deadline: Option<Instant>,
) -> BoundedResult<Option<String>> {
    let Some(timeout) = remaining_timeout(deadline, CONTROL_TIMEOUT) else {
        return BoundedResult::BudgetExpired;
    };
    let out = match Command::new("git")
        .args([
            "-C",
            repo.to_str().unwrap_or("."),
            "rev-parse",
            "--verify",
            "--quiet",
            rev,
        ])
        .bounded_output(timeout)
    {
        Ok(out) => out,
        Err(_) => {
            return if deadline_expired(deadline) {
                BoundedResult::BudgetExpired
            } else {
                BoundedResult::Ready(None)
            };
        }
    };
    if deadline_expired(deadline) {
        return BoundedResult::BudgetExpired;
    }
    if !out.status.success() {
        return BoundedResult::Ready(None);
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    BoundedResult::Ready(if s.is_empty() { None } else { Some(s) })
}

<<<<<<< HEAD
fn git_commit_exists_bounded(
    repo: &Path,
    oid: &str,
    deadline: Option<Instant>,
) -> BoundedResult<bool> {
    let Some(timeout) = remaining_timeout(deadline, CONTROL_TIMEOUT) else {
        return BoundedResult::BudgetExpired;
    };
    let result = Command::new("git")
||||||| 8fd6a0de1
fn git_commit_exists(repo: &Path, oid: &str) -> bool {
    Command::new("git")
=======
fn git_commit_exists(repo: &Path, oid: &str) -> bool {
    Command::new("git")
        .arg("--no-replace-objects")
>>>>>>> origin/master
        .args([
            "-C",
            repo.to_str().unwrap_or("."),
            "cat-file",
            "-e",
            &format!("{oid}^{{commit}}"),
        ])
        .bounded_output(timeout);
    if deadline_expired(deadline) {
        return BoundedResult::BudgetExpired;
    }
    BoundedResult::Ready(result.is_ok_and(|o| o.status.success()))
}

fn git_is_ancestor(repo: &Path, ancestor: &str, descendant: &str) -> bool {
<<<<<<< HEAD
    match git_is_ancestor_bounded(repo, ancestor, descendant, None) {
        BoundedResult::Ready(value) => value,
        BoundedResult::BudgetExpired => false,
    }
}

fn git_is_ancestor_bounded(
    repo: &Path,
    ancestor: &str,
    descendant: &str,
    deadline: Option<Instant>,
) -> BoundedResult<bool> {
    let Some(timeout) = remaining_timeout(deadline, CONTROL_TIMEOUT) else {
        return BoundedResult::BudgetExpired;
    };
    let result = Command::new("git")
||||||| 8fd6a0de1
    Command::new("git")
=======
    Command::new("git")
        .arg("--no-replace-objects")
>>>>>>> origin/master
        .args([
            "-C",
            repo.to_str().unwrap_or("."),
            "merge-base",
            "--is-ancestor",
            ancestor,
            descendant,
        ])
        .bounded_output(timeout);
    if deadline_expired(deadline) {
        return BoundedResult::BudgetExpired;
    }
    BoundedResult::Ready(result.is_ok_and(|o| o.status.success()))
}

fn git_current_branch_optional_bounded(
    repo: &Path,
    deadline: Option<Instant>,
) -> BoundedResult<Option<String>> {
    let Some(timeout) = remaining_timeout(deadline, CONTROL_TIMEOUT) else {
        return BoundedResult::BudgetExpired;
    };
    let out = match Command::new("git")
        .args([
            "-C",
            repo.to_str().unwrap_or("."),
            "symbolic-ref",
            "--quiet",
            "--short",
            "HEAD",
        ])
        .bounded_output(timeout)
    {
        Ok(out) => out,
        Err(_) => {
            return if deadline_expired(deadline) {
                BoundedResult::BudgetExpired
            } else {
                BoundedResult::Ready(None)
            };
        }
    };
    if deadline_expired(deadline) {
        return BoundedResult::BudgetExpired;
    }
    if !out.status.success() {
        return BoundedResult::Ready(None);
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    BoundedResult::Ready(if s.is_empty() { None } else { Some(s) })
}

fn verify_git_cherry_all_applied_bounded(
    repo: &Path,
    base_oid: &str,
    head_oid: &str,
    deadline: Option<Instant>,
) -> BoundedResult<bool> {
    let Some(timeout) = remaining_timeout(deadline, CONTROL_TIMEOUT) else {
        return BoundedResult::BudgetExpired;
    };
    let out = match Command::new("git")
        .args([
            "-C",
            repo.to_str().unwrap_or("."),
            "cherry",
            base_oid,
            head_oid,
        ])
        .bounded_output(timeout)
    {
        Ok(out) => out,
        Err(_) => {
            return if deadline_expired(deadline) {
                BoundedResult::BudgetExpired
            } else {
                BoundedResult::Ready(false)
            };
        }
    };
    if deadline_expired(deadline) {
        return BoundedResult::BudgetExpired;
    }
    if !out.status.success() {
        return BoundedResult::Ready(false);
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<&str> = stdout.lines().filter(|l| !l.trim().is_empty()).collect();
    BoundedResult::Ready(!lines.is_empty() && lines.iter().all(|l| l.starts_with("- ")))
}

fn compute_patch_id_bounded(
    repo: &Path,
    diff_args: &[&str],
    deadline: Option<Instant>,
) -> BoundedResult<Option<String>> {
    let Some(timeout) = remaining_timeout(deadline, CONTROL_TIMEOUT) else {
        return BoundedResult::BudgetExpired;
    };
    let diff = match Command::new("git")
        .args(["-C", repo.to_str().unwrap_or(".")])
        .args(diff_args)
        .bounded_output(timeout)
    {
        Ok(diff) => diff,
        Err(_) => {
            return if deadline_expired(deadline) {
                BoundedResult::BudgetExpired
            } else {
                BoundedResult::Ready(None)
            };
        }
    };
    if deadline_expired(deadline) {
        return BoundedResult::BudgetExpired;
    }
    if !diff.status.success() || diff.stdout.is_empty() {
        return BoundedResult::Ready(None);
    }
    let mut child = match Command::new("git")
        .args(["patch-id", "--stable"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(_) => return BoundedResult::Ready(None),
    };
    if let Some(mut stdin) = child.stdin.take() {
        use std::io::Write;
        let _ = stdin.write_all(&diff.stdout);
    }
    let out = match child.wait_with_output() {
        Ok(out) => out,
        Err(_) => return BoundedResult::Ready(None),
    };
    if deadline_expired(deadline) {
        return BoundedResult::BudgetExpired;
    }
    if !out.status.success() {
        return BoundedResult::Ready(None);
    }
    BoundedResult::Ready(
        String::from_utf8_lossy(&out.stdout)
            .split_whitespace()
            .next()
            .map(str::to_string),
    )
}

fn verify_standalone_clone_patch_equivalence_bounded(
    main_repo: &Path,
    clone_dir: &Path,
    main_base_oid: &str,
    head_oid: &str,
    deadline: Option<Instant>,
) -> BoundedResult<bool> {
    let mut clone_base = None;
    for rev in [
        "refs/decapod/base",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/main",
        "refs/remotes/origin/master",
    ] {
        match git_rev_parse_bounded(clone_dir, rev, deadline) {
            BoundedResult::BudgetExpired => return BoundedResult::BudgetExpired,
            BoundedResult::Ready(Some(oid)) => {
                clone_base = Some(oid);
                break;
            }
            BoundedResult::Ready(None) => {}
        }
    }
    let Some(clone_base) = clone_base else {
        return BoundedResult::Ready(false);
    };
    if clone_base == head_oid {
        return git_is_ancestor_bounded(main_repo, &clone_base, main_base_oid, deadline);
    }
    let clone_patch = match compute_patch_id_bounded(
        clone_dir,
        &["diff", &format!("{clone_base}..{head_oid}")],
        deadline,
    ) {
        BoundedResult::BudgetExpired => return BoundedResult::BudgetExpired,
        BoundedResult::Ready(Some(pid)) => pid,
        BoundedResult::Ready(None) => return BoundedResult::Ready(false),
    };
    // Compare against commits in `clone_base..main_base_oid` in main_repo (bounded to last 64 commits)
    let Some(timeout) = remaining_timeout(deadline, CONTROL_TIMEOUT) else {
        return BoundedResult::BudgetExpired;
    };
    let log_out = match Command::new("git")
        .args([
            "-C",
            main_repo.to_str().unwrap_or("."),
            "rev-list",
            "--max-count=64",
            main_base_oid,
        ])
        .bounded_output(timeout)
    {
        Ok(out) => out,
        Err(_) => {
            return if deadline_expired(deadline) {
                BoundedResult::BudgetExpired
            } else {
                BoundedResult::Ready(false)
            };
        }
    };
    if deadline_expired(deadline) {
        return BoundedResult::BudgetExpired;
    }
    if !log_out.status.success() {
        return BoundedResult::Ready(false);
    }
    for commit in String::from_utf8_lossy(&log_out.stdout).lines() {
        if deadline_expired(deadline) {
            return BoundedResult::BudgetExpired;
        }
        let c = commit.trim();
        if c.is_empty() {
            continue;
        }
        match compute_patch_id_bounded(main_repo, &["show", "--format=", c], deadline) {
            BoundedResult::BudgetExpired => return BoundedResult::BudgetExpired,
            BoundedResult::Ready(Some(pid)) if pid == clone_patch => {
                return BoundedResult::Ready(true);
            }
            BoundedResult::Ready(_) => {}
        }
    }
    BoundedResult::Ready(false)
}

fn verify_squash_or_merge_patch_equivalence(
    main_repo: &Path,
    candidate_dir: &Path,
    base_branch: &str,
    base_oid: &str,
    head_oid: &str,
    merge_commit: &str,
) -> bool {
<<<<<<< HEAD
    match verify_squash_or_merge_patch_equivalence_bounded(
        main_repo,
        candidate_dir,
        base_oid,
        head_oid,
        merge_commit,
        None,
    ) {
        BoundedResult::Ready(value) => value,
        BoundedResult::BudgetExpired => false,
    }
}

fn verify_squash_or_merge_patch_equivalence_bounded(
    main_repo: &Path,
    candidate_dir: &Path,
    base_oid: &str,
    head_oid: &str,
    merge_commit: &str,
    deadline: Option<Instant>,
) -> BoundedResult<bool> {
    // 1. Direct ancestry: merge commit literally contains head_oid
    match git_is_ancestor_bounded(main_repo, head_oid, merge_commit, deadline) {
        BoundedResult::BudgetExpired => return BoundedResult::BudgetExpired,
        BoundedResult::Ready(true) => return BoundedResult::Ready(true),
        BoundedResult::Ready(false) => {}
||||||| 8fd6a0de1
    // 1. Direct ancestry: merge commit literally contains head_oid
    if git_is_ancestor(main_repo, head_oid, merge_commit) {
        return true;
=======
    if git_is_ancestor(main_repo, head_oid, merge_commit) {
        return true;
>>>>>>> origin/master
    }
<<<<<<< HEAD
    // 2. Patch-id equivalence between branch cumulative diff and squash commit diff
    let merge_patch =
        match compute_patch_id_bounded(main_repo, &["show", "--format=", merge_commit], deadline) {
            BoundedResult::BudgetExpired => return BoundedResult::BudgetExpired,
            BoundedResult::Ready(pid) => pid,
        };
    let head_in_main = match git_commit_exists_bounded(main_repo, head_oid, deadline) {
        BoundedResult::BudgetExpired => return BoundedResult::BudgetExpired,
        BoundedResult::Ready(exists) => exists,
    };
    let branch_repo = if head_in_main {
||||||| 8fd6a0de1
    // 2. Patch-id equivalence between branch cumulative diff and squash commit diff
    let merge_patch = compute_patch_id(main_repo, &["show", "--format=", merge_commit]);
    let branch_repo = if git_commit_exists(main_repo, head_oid) {
=======
    let branch_repo = if git_commit_exists(main_repo, head_oid) {
>>>>>>> origin/master
        main_repo
    } else {
        candidate_dir
    };
<<<<<<< HEAD
    let branch_base = match git_merge_base_bounded(branch_repo, base_oid, head_oid, deadline) {
        BoundedResult::BudgetExpired => return BoundedResult::BudgetExpired,
        BoundedResult::Ready(Some(base)) => base,
        BoundedResult::Ready(None) => {
            match git_rev_parse_bounded(branch_repo, "refs/decapod/base", deadline) {
                BoundedResult::BudgetExpired => return BoundedResult::BudgetExpired,
                BoundedResult::Ready(Some(base)) => base,
                BoundedResult::Ready(None) => base_oid.to_string(),
            }
        }
    };
    let branch_patch = match compute_patch_id_bounded(
        branch_repo,
        &["diff", &format!("{branch_base}..{head_oid}")],
        deadline,
    ) {
        BoundedResult::BudgetExpired => return BoundedResult::BudgetExpired,
        BoundedResult::Ready(pid) => pid,
    };
    if merge_patch.is_some() && merge_patch == branch_patch {
        return BoundedResult::Ready(true);
    }
    // 3. Tree equivalence check: diff between head_oid and base_oid has zero unmerged changes
    //    if merge-tree or file diff shows every changed path in branch matches merge_commit tree
    let Some(timeout) = remaining_timeout(deadline, CONTROL_TIMEOUT) else {
        return BoundedResult::BudgetExpired;
    };
    let changed = match Command::new("git")
||||||| 8fd6a0de1
    let branch_base = git_merge_base(branch_repo, base_oid, head_oid)
        .or_else(|| git_rev_parse(branch_repo, "refs/decapod/base"))
        .unwrap_or_else(|| base_oid.to_string());
    let branch_patch = compute_patch_id(
        branch_repo,
        &["diff", &format!("{branch_base}..{head_oid}")],
    );
    if merge_patch.is_some() && merge_patch == branch_patch {
        return true;
    }
    // 3. Tree equivalence check: diff between head_oid and base_oid has zero unmerged changes
    //    if merge-tree or file diff shows every changed path in branch matches merge_commit tree
    if let Ok(changed) = Command::new("git")
=======

    // A no-local historical clone may never have received the accepted merge
    // or current base. Its recorded fork is useful only if both object stores
    // can verify it as an ancestor of the authenticated integration and head.
    let branch_base = git_merge_base(branch_repo, merge_commit, head_oid).or_else(|| {
        let remote_base = format!("refs/remotes/origin/{base_branch}");
        ["refs/decapod/base", remote_base.as_str()]
            .into_iter()
            .filter_map(|reference| git_rev_parse(branch_repo, reference))
            .filter_map(|tip| git_merge_base(branch_repo, &tip, head_oid))
            .find(|fork| {
                git_is_ancestor(main_repo, fork, merge_commit)
                    && git_is_ancestor(main_repo, fork, base_oid)
            })
    });
    let Some(branch_base) = branch_base else {
        return false;
    };
    let Ok(changed_paths) = Command::new("git")
        .arg("--no-replace-objects")
        .arg("-C")
        .arg(branch_repo)
>>>>>>> origin/master
        .args([
            "diff-tree",
            "--no-commit-id",
            "--name-only",
            "--no-renames",
            "-r",
            "-z",
            &branch_base,
            head_oid,
        ])
<<<<<<< HEAD
        .bounded_output(timeout)
    {
        Ok(changed) => changed,
        Err(_) => {
            return if deadline_expired(deadline) {
                BoundedResult::BudgetExpired
            } else {
                BoundedResult::Ready(false)
            };
        }
    };
    if deadline_expired(deadline) {
        return BoundedResult::BudgetExpired;
    }
    if changed.status.success() {
        let files: Vec<String> = String::from_utf8_lossy(&changed.stdout)
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect();
        if !files.is_empty() && head_in_main {
            let mut all_match = true;
            for f in &files {
                let b_blob =
                    match git_rev_parse_bounded(main_repo, &format!("{head_oid}:{f}"), deadline) {
                        BoundedResult::BudgetExpired => return BoundedResult::BudgetExpired,
                        BoundedResult::Ready(blob) => blob,
                    };
                let m_blob = match git_rev_parse_bounded(
                    main_repo,
                    &format!("{merge_commit}:{f}"),
                    deadline,
                ) {
                    BoundedResult::BudgetExpired => return BoundedResult::BudgetExpired,
                    BoundedResult::Ready(blob) => blob,
                };
                if b_blob != m_blob {
                    all_match = false;
                    break;
                }
            }
            if all_match {
                return BoundedResult::Ready(true);
            }
        }
||||||| 8fd6a0de1
        .bounded_output(CONTROL_TIMEOUT)
        && changed.status.success()
    {
        let files: Vec<String> = String::from_utf8_lossy(&changed.stdout)
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect();
        if !files.is_empty() && git_commit_exists(main_repo, head_oid) {
            let all_match = files.iter().all(|f| {
                let b_blob = git_rev_parse(main_repo, &format!("{head_oid}:{f}"));
                let m_blob = git_rev_parse(main_repo, &format!("{merge_commit}:{f}"));
                b_blob == m_blob
            });
            if all_match {
                return true;
            }
        }
=======
        .bounded_output(CONTROL_TIMEOUT)
    else {
        return false;
    };
    let Some(paths) = changed_paths.stdout.strip_suffix(&[0]) else {
        return false;
    };
    if !changed_paths.status.success() || paths.is_empty() {
        return false;
>>>>>>> origin/master
    }
<<<<<<< HEAD
    BoundedResult::Ready(false)
||||||| 8fd6a0de1
    false
=======

    let Some(head_entries) = git_tree_entries(branch_repo, head_oid) else {
        return false;
    };
    let Some(merged_entries) = git_tree_entries(main_repo, merge_commit) else {
        return false;
    };
    // Compare the mode, kind, and object ID at each changed path. Patch IDs
    // normalize whitespace and one rebased commit need not be the whole PR.
    paths
        .split(|byte| *byte == 0)
        .all(|path| !path.is_empty() && head_entries.get(path) == merged_entries.get(path))
}

fn git_tree_entries(repo: &Path, commit: &str) -> Option<HashMap<Vec<u8>, Vec<u8>>> {
    let output = Command::new("git")
        .arg("--no-replace-objects")
        .arg("-C")
        .arg(repo)
        .args(["ls-tree", "--full-tree", "-r", "-z", commit])
        .bounded_output(CONTROL_TIMEOUT)
        .ok()?;
    if !output.status.success() {
        return None;
    }
    if output.stdout.is_empty() {
        return Some(HashMap::new());
    }
    output
        .stdout
        .strip_suffix(&[0])?
        .split(|byte| *byte == 0)
        .map(|entry| {
            let mut fields = entry.splitn(2, |byte| *byte == b'\t');
            let metadata = fields.next()?;
            let path = fields.next()?;
            Some((path.to_vec(), metadata.to_vec()))
        })
        .collect()
>>>>>>> origin/master
}

<<<<<<< HEAD
fn git_merge_base_bounded(
    repo: &Path,
    a: &str,
    b: &str,
    deadline: Option<Instant>,
) -> BoundedResult<Option<String>> {
    let Some(timeout) = remaining_timeout(deadline, CONTROL_TIMEOUT) else {
        return BoundedResult::BudgetExpired;
    };
    let out = match Command::new("git")
||||||| 8fd6a0de1
fn git_merge_base(repo: &Path, a: &str, b: &str) -> Option<String> {
    let out = Command::new("git")
=======
fn git_merge_base(repo: &Path, a: &str, b: &str) -> Option<String> {
    let out = Command::new("git")
        .arg("--no-replace-objects")
>>>>>>> origin/master
        .args(["-C", repo.to_str().unwrap_or("."), "merge-base", a, b])
        .bounded_output(timeout)
    {
        Ok(out) => out,
        Err(_) => {
            return if deadline_expired(deadline) {
                BoundedResult::BudgetExpired
            } else {
                BoundedResult::Ready(None)
            };
        }
    };
    if deadline_expired(deadline) {
        return BoundedResult::BudgetExpired;
    }
    if !out.status.success() {
        return BoundedResult::Ready(None);
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    BoundedResult::Ready(if s.is_empty() { None } else { Some(s) })
}

/// Full uniqueness & liveness preservation suite on BOTH linked worktrees and standalone clones.
<<<<<<< HEAD
/// Returns `UniquenessCheck::Preserve(reason, detail)` when the workspace MUST be preserved,
/// or `UniquenessCheck::BudgetExpired` when the cooperative planning deadline expires.
#[allow(clippy::too_many_arguments)]
||||||| 8fd6a0de1
/// Returns `Some((reason, detail))` when the workspace MUST be preserved.
=======
/// Returns `Some((reason, detail))` when the workspace MUST be preserved.
fn checkout_state_blocker(path: &Path, is_cloud: bool) -> Option<(String, String)> {
    use workspace_storage::CheckoutStateProtection;
    match workspace_storage::checkout_state_protection(path, is_cloud) {
        Ok(None) => None,
        Ok(Some(CheckoutStateProtection::GovernanceState)) => Some((
            "workspace_governance_state".into(),
            "checkout contains local governance state or database sidecars; preserve their evidence before retirement".into(),
        )),
        Ok(Some(CheckoutStateProtection::NestedWorkspaces)) => Some((
            "nested_managed_workspaces".into(),
            "checkout contains nested managed workspaces; their custody must be resolved independently".into(),
        )),
        Err(error) => Some((
            "workspace_governance_unavailable".into(),
            format!("checkout-local state could not be verified as empty: {error}"),
        )),
    }
}

>>>>>>> origin/master
fn check_uniqueness_preservation(
    main_repo: &Path,
    dir_path: &Path,
    matching_wt: Option<&WorktreeInfo>,
    is_standalone_clone: bool,
    base_branch: &str,
    merge_evidence: Option<&MergeEvidence>,
<<<<<<< HEAD
    deadline: Option<Instant>,
    canonical_refs_cache: &mut Option<Result<HashMap<String, String>, String>>,
) -> UniquenessCheck {
||||||| 8fd6a0de1
) -> Option<(String, String)> {
=======
    can_recover_index: bool,
) -> Result<Option<Vec<u8>>, (String, String)> {
>>>>>>> origin/master
    if matching_wt.is_none() && !is_standalone_clone {
<<<<<<< HEAD
        return UniquenessCheck::Clean;
    }
    if deadline_expired(deadline) {
        return UniquenessCheck::BudgetExpired;
||||||| 8fd6a0de1
        return None;
=======
        return Ok(None);
>>>>>>> origin/master
    }

<<<<<<< HEAD
    // Dirty and untracked data always prevent reclamation.
    let Some(status_timeout) = remaining_timeout(deadline, CONTROL_TIMEOUT) else {
        return UniquenessCheck::BudgetExpired;
    };
    match workspace::worktree_is_dirty_with_timeout(dir_path, status_timeout) {
        Ok(_) if deadline_expired(deadline) => return UniquenessCheck::BudgetExpired,
||||||| 8fd6a0de1
    // Dirty and untracked data always prevent reclamation.
    match workspace::worktree_is_dirty(dir_path) {
=======
    let index_proof = match workspace::worktree_is_dirty(dir_path) {
>>>>>>> origin/master
        Ok(true) => {
<<<<<<< HEAD
            return UniquenessCheck::Preserve(
                "dirty_workspace".to_string(),
                "workspace contains tracked or untracked changes; preserve or review them before reclamation".to_string(),
            );
||||||| 8fd6a0de1
            return Some((
                "dirty_workspace".to_string(),
                "workspace contains tracked or untracked changes; preserve or review them before reclamation".to_string(),
            ));
=======
            let proven = merge_evidence
                .filter(|_| can_recover_index)
                .and_then(|merge| reconstructable_standalone_index(dir_path, &merge.head_oid))
                .filter(|_| index_recovery_is_quiescent(dir_path));
            if proven.is_none() {
                return Err((
                    "dirty_workspace".to_string(),
                    "workspace contains tracked or untracked changes without exact index recovery proof; preserving workspace".to_string(),
                ));
            }
            proven
>>>>>>> origin/master
        }
        Ok(false) => None,
        Err(error) => {
<<<<<<< HEAD
            if deadline_expired(deadline) {
                return UniquenessCheck::BudgetExpired;
            }
            return UniquenessCheck::Preserve(
||||||| 8fd6a0de1
            return Some((
=======
            return Err((
>>>>>>> origin/master
                "workspace_status_unavailable".to_string(),
                format!("could not establish that the workspace is clean: {error}"),
            );
        }
    };

    // 2. Hidden index flags (`git ls-files -v`: assume-unchanged `h`, skip-worktree `S`)
<<<<<<< HEAD
    match check_hidden_index_flags(dir_path, deadline) {
        BoundedResult::BudgetExpired => return UniquenessCheck::BudgetExpired,
        BoundedResult::Ready(Some(flagged)) => {
            return UniquenessCheck::Preserve(
                "hidden_index_flags".to_string(),
                format!(
                    "workspace index has hidden assume-unchanged/skip-worktree entries ({flagged}); --force never discards hidden index state"
                ),
            );
        }
        BoundedResult::Ready(None) => {}
||||||| 8fd6a0de1
    if let Some(flagged) = check_hidden_index_flags(dir_path) {
        return Some((
            "hidden_index_flags".to_string(),
            format!(
                "workspace index has hidden assume-unchanged/skip-worktree entries ({flagged}); --force never discards hidden index state"
            ),
        ));
=======
    if let Some(flagged) = check_hidden_index_flags(dir_path) {
        return Err((
            "hidden_index_flags".to_string(),
            format!(
                "workspace index has hidden assume-unchanged/skip-worktree entries ({flagged}); --force never discards hidden index state"
            ),
        ));
>>>>>>> origin/master
    }

    // 3. Submodule changes
<<<<<<< HEAD
    match check_dirty_submodules(dir_path, deadline) {
        BoundedResult::BudgetExpired => return UniquenessCheck::BudgetExpired,
        BoundedResult::Ready(Some(sub)) => {
            return UniquenessCheck::Preserve(
                "dirty_submodule".to_string(),
                format!(
                    "workspace contains modified or uninitialized submodule state ({sub}); preserving workspace"
                ),
            );
        }
        BoundedResult::Ready(None) => {}
||||||| 8fd6a0de1
    if let Some(sub) = check_dirty_submodules(dir_path) {
        return Some((
            "dirty_submodule".to_string(),
            format!(
                "workspace contains modified or uninitialized submodule state ({sub}); preserving workspace"
            ),
        ));
=======
    if let Some(sub) = check_dirty_submodules(dir_path) {
        return Err((
            "dirty_submodule".to_string(),
            format!(
                "workspace contains modified or uninitialized submodule state ({sub}); preserving workspace"
            ),
        ));
>>>>>>> origin/master
    }

    // 4. Stashes (`refs/stash`): NEVER bypassed by --force.
    let wt_branch = match matching_wt
        .and_then(|w| w.branch.as_deref())
        .map(|b| b.strip_prefix("refs/heads/").unwrap_or(b))
        .map(str::to_string)
    {
<<<<<<< HEAD
        Some(branch) => Some(branch),
        None => match git_current_branch_optional_bounded(dir_path, deadline) {
            BoundedResult::BudgetExpired => return UniquenessCheck::BudgetExpired,
            BoundedResult::Ready(branch) => branch,
        },
    };
    let linked_repo_has_no_stash = !is_standalone_clone
        && canonical_refs_cache
            .as_ref()
            .and_then(|res| res.as_ref().ok())
            .is_some_and(|refs| !refs.contains_key("refs/stash"));
    if !linked_repo_has_no_stash {
        match check_unclaimed_stashes(
            dir_path,
            is_standalone_clone,
            wt_branch.as_deref(),
            deadline,
        ) {
            BoundedResult::BudgetExpired => return UniquenessCheck::BudgetExpired,
            BoundedResult::Ready(Some(stash_detail)) => {
                return UniquenessCheck::Preserve(
                    "unclaimed_stash".to_string(),
                    format!(
                        "workspace has unapplied stash entries ({stash_detail}); --force never discards stashes"
                    ),
                );
            }
            BoundedResult::Ready(None) => {}
        }
||||||| 8fd6a0de1
        return Some((
            "unclaimed_stash".to_string(),
            format!(
                "workspace has unapplied stash entries ({stash_detail}); --force never discards stashes"
            ),
        ));
=======
        return Err((
            "unclaimed_stash".to_string(),
            format!(
                "workspace has unapplied stash entries ({stash_detail}); --force never discards stashes"
            ),
        ));
>>>>>>> origin/master
    }

    // 5. Extra local refs / tags in standalone clones: NEVER bypassed by --force.
    let verified_base_oid = match merge_evidence.map(|e| e.base_oid.clone()) {
        Some(oid) => Some(oid),
        None => match collect_verified_base_oids_bounded(main_repo, base_branch, deadline) {
            BoundedResult::BudgetExpired => return UniquenessCheck::BudgetExpired,
            BoundedResult::Ready(oids) => oids.into_iter().next().map(|(_, oid)| oid),
        },
    };
    let merged_head_oid = match merge_evidence.map(|e| e.head_oid.clone()) {
        Some(oid) => Some(oid),
        None => match git_rev_parse_bounded(dir_path, "HEAD", deadline) {
            BoundedResult::BudgetExpired => return UniquenessCheck::BudgetExpired,
            BoundedResult::Ready(oid) => oid,
        },
    };
    if is_standalone_clone {
        match check_extra_local_refs(
            main_repo,
            dir_path,
            verified_base_oid.as_deref(),
            merged_head_oid.as_deref(),
<<<<<<< HEAD
            deadline,
            canonical_refs_cache,
        ) {
            BoundedResult::BudgetExpired => return UniquenessCheck::BudgetExpired,
            BoundedResult::Ready(Some(extra)) => {
                return UniquenessCheck::Preserve(
                    "extra_local_refs".to_string(),
                    format!(
                        "standalone clone contains unmerged local branches or tags ({extra}); --force never discards unique refs"
                    ),
                );
            }
            BoundedResult::Ready(None) => {}
        }
||||||| 8fd6a0de1
        )
    {
        return Some((
            "extra_local_refs".to_string(),
            format!(
                "standalone clone contains unmerged local branches or tags ({extra}); --force never discards unique refs"
            ),
        ));
=======
        )
    {
        return Err((
            "extra_local_refs".to_string(),
            format!(
                "standalone clone contains unmerged local branches or tags ({extra}); --force never discards unique refs"
            ),
        ));
>>>>>>> origin/master
    }

    // 6. Reflog-only unique commits (e.g. commits orphaned by `git reset --hard`): NEVER bypassed.
    match check_reflog_unique_commits(
        main_repo,
        dir_path,
        verified_base_oid.as_deref(),
        merged_head_oid.as_deref(),
        is_standalone_clone,
        deadline,
    ) {
<<<<<<< HEAD
        BoundedResult::BudgetExpired => return UniquenessCheck::BudgetExpired,
        BoundedResult::Ready(Some(reflog_oid)) => {
            return UniquenessCheck::Preserve(
                "reflog_unique_commits".to_string(),
                format!(
                    "workspace reflog could not be verified redundant ({reflog_oid}); preserving reflog-only work"
                ),
            );
        }
        BoundedResult::Ready(None) => {}
||||||| 8fd6a0de1
        return Some((
            "reflog_unique_commits".to_string(),
            format!(
                "workspace reflog could not be verified redundant ({reflog_oid}); preserving reflog-only work"
            ),
        ));
=======
        return Err((
            "reflog_unique_commits".to_string(),
            format!(
                "workspace reflog could not be verified redundant ({reflog_oid}); preserving reflog-only work"
            ),
        ));
>>>>>>> origin/master
    }

    // 7. Ignored non-reproducible assets (signing keys, offline models, evidence, .env, user data): NEVER bypassed.
    let Some(ignored_assets) =
        workspace_storage::find_ignored_nonreproducible_assets_until(dir_path, deadline)
    else {
        return UniquenessCheck::BudgetExpired;
    };
    if !ignored_assets.is_empty() {
        let preview: Vec<String> = ignored_assets
            .iter()
            .take(4)
            .map(|a| format!("{} ({})", a.relative_path, a.reason))
            .collect();
<<<<<<< HEAD
        return UniquenessCheck::Preserve(
||||||| 8fd6a0de1
        return Some((
=======
        return Err((
>>>>>>> origin/master
            "ignored_nonreproducible_assets".to_string(),
            format!(
                "workspace contains ignored non-reproducible assets [{}]; --force never deletes non-reproducible assets",
                preview.join(", ")
            ),
        );
    }

<<<<<<< HEAD
    if deadline_expired(deadline) {
        return UniquenessCheck::BudgetExpired;
    }

    UniquenessCheck::Clean
||||||| 8fd6a0de1
    None
=======
    Ok(index_proof)
}

#[cfg(unix)]
fn reconstructable_standalone_index(repo: &Path, head: &str) -> Option<Vec<u8>> {
    use std::io::Read;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let git_dir = repo.join(".git");
    if !fs::symlink_metadata(&git_dir).ok()?.is_dir()
        || [
            "index.lock",
            "MERGE_HEAD",
            "REBASE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "rebase-apply",
            "rebase-merge",
            "sequencer",
        ]
        .iter()
        .any(|name| {
            !matches!(
                fs::symlink_metadata(git_dir.join(name)),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound
            )
        })
    {
        return None;
    }
    for entry in fs::read_dir(&git_dir).ok()? {
        if entry
            .ok()?
            .file_name()
            .as_encoded_bytes()
            .starts_with(b"sharedindex.")
        {
            return None;
        }
    }
    let read_index = || {
        let index = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(git_dir.join("index"))
            .ok()?;
        const MAX_INDEX_BYTES: u64 = 16 * 1024 * 1024;
        let metadata = index.metadata().ok()?;
        if !metadata.is_file() || metadata.len() > MAX_INDEX_BYTES {
            return None;
        }
        let mut bytes = Vec::new();
        index
            .take(MAX_INDEX_BYTES + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        (bytes.starts_with(b"DIRC") && bytes.len() as u64 <= MAX_INDEX_BYTES).then_some(bytes)
    };
    let original = read_index()?;
    let git = |arguments: &[&str]| {
        let output = Command::new("git")
            .arg("--no-replace-objects")
            .args(["-c", "core.fsmonitor=false", "-c", "core.ignoreStat=false"])
            .env("GIT_OPTIONAL_LOCKS", "0")
            .current_dir(repo)
            .args(arguments)
            .bounded_output(CONTROL_TIMEOUT)
            .ok()?;
        output.status.success().then_some(output.stdout)
    };
    if std::str::from_utf8(&git(&["rev-parse", "--verify", "HEAD^{commit}"])?)
        .ok()?
        .trim()
        != head
    {
        return None;
    }

    let status = git(&[
        "status",
        "--porcelain=v1",
        "-z",
        "--untracked-files=all",
        "--ignore-submodules=none",
    ])?;
    let mut deleted = HashSet::new();
    let mut untracked = HashSet::new();
    for entry in status.strip_suffix(&[0])?.split(|byte| *byte == 0) {
        if let Some(path) = entry.strip_prefix(b"D  ") {
            if path.is_empty() || !deleted.insert(path) {
                return None;
            }
        } else if let Some(path) = entry.strip_prefix(b"?? ") {
            if path.is_empty() || !untracked.insert(path) {
                return None;
            }
        } else {
            return None;
        }
    }
    if deleted.is_empty() || deleted != untracked {
        return None;
    }

    let index_flags = git(&["ls-files", "-v", "-z"])?;
    if index_flags
        .split(|byte| *byte == 0)
        .filter_map(|entry| entry.first())
        .any(|flag| *flag == b'S' || flag.is_ascii_lowercase())
    {
        return None;
    }
    let tree = git(&["ls-tree", "--full-tree", "-rz", head])?;
    let root = repo.canonicalize().ok()?;
    let mut entries = Vec::new();
    let mut matched_deletions = 0;
    let mut total_bytes = 0u64;
    for entry in tree.strip_suffix(&[0])?.split(|byte| *byte == 0) {
        let mut parts = entry.splitn(2, |byte| *byte == b'\t');
        let metadata = parts.next()?;
        let name = parts.next()?;
        if deleted.contains(name) {
            matched_deletions += 1;
        }
        let (mode, oid) = metadata.split_at_checked(12)?;
        let executable = match mode {
            b"100644 blob " => false,
            b"100755 blob " => true,
            _ => return None,
        };
        let name = std::str::from_utf8(name).ok()?;
        let relative = Path::new(name);
        if !relative
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
        {
            return None;
        }
        let path = root.join(relative);
        let metadata = fs::symlink_metadata(&path).ok()?;
        if !metadata.is_file()
            || path.canonicalize().ok()? != path
            || (metadata.permissions().mode() & 0o100 != 0) != executable
        {
            return None;
        }
        total_bytes = total_bytes.checked_add(metadata.len())?;
        if total_bytes > 64 * 1024 * 1024 {
            return None;
        }
        entries.push((name, std::str::from_utf8(oid).ok()?));
    }
    if matched_deletions != deleted.len() {
        return None;
    }
    for batch in entries.chunks(64) {
        let mut arguments = vec!["hash-object", "--no-filters", "--"];
        arguments.extend(batch.iter().map(|(name, _)| *name));
        let hashes = git(&arguments)?;
        if !std::str::from_utf8(&hashes)
            .ok()?
            .lines()
            .eq(batch.iter().map(|(_, oid)| *oid))
        {
            return None;
        }
    }
    (read_index()? == original).then_some(original)
}

#[cfg(not(unix))]
fn reconstructable_standalone_index(_repo: &Path, _head: &str) -> Option<Vec<u8>> {
    None
>>>>>>> origin/master
}

<<<<<<< HEAD
fn check_hidden_index_flags(
    dir_path: &Path,
    deadline: Option<Instant>,
) -> BoundedResult<Option<String>> {
    let Some(timeout) = remaining_timeout(deadline, CONTROL_TIMEOUT) else {
        return BoundedResult::BudgetExpired;
    };
    let out = match Command::new("git")
||||||| 8fd6a0de1
fn check_hidden_index_flags(dir_path: &Path) -> Option<String> {
    let out = Command::new("git")
=======
// The per-workspace lifecycle lease protects managed producers. An additional
// host observation preserves a checkout used by a live external process.
fn index_recovery_is_quiescent(repo: &Path) -> bool {
    let excluded = format!("^{}", std::process::id());
    Command::new("lsof")
        .args(["-nP", "-t", "-a", "-p", &excluded, "+D"])
        .arg(repo)
        .bounded_output(Duration::from_secs(2))
        .is_ok_and(|result| {
            result.status.code() == Some(1) && result.stdout.is_empty() && result.stderr.is_empty()
        })
}

fn retain_index_proof(
    root: &Path,
    cloud: bool,
    resource: &ManagedResourceRecord,
    original: &[u8],
) -> Result<String, DecapodError> {
    let storage = if cloud {
        workspace_lifecycle::cloud_lifecycle_dir(root)?
    } else {
        root.join(".decapod/data")
    }
    .join("workspace-index-proof");
    fs_permissions::ensure_private_dir(&storage)?;
    let identity = format!(
        "{:x}",
        Sha256::digest(format!(
            "{}:{}",
            resource.resource_id, resource.invocation_id
        ))
    );
    let digest = format!("{:x}", Sha256::digest(original));
    let path = storage.join(format!("{identity}-{digest}.index"));
    fs_permissions::write_private(&path, original)?;
    if fs::read(&path)? != original {
        return Err(DecapodError::ValidationError(
            "WORKSPACE_INDEX_PROOF_UNAVAILABLE: retained index failed readback".to_string(),
        ));
    }
    Ok(format!("sha256:{digest}"))
}

fn check_hidden_index_flags(dir_path: &Path) -> Option<String> {
    let out = Command::new("git")
>>>>>>> origin/master
        .args(["-C", dir_path.to_str().unwrap_or("."), "ls-files", "-v"])
        .bounded_output(timeout)
    {
        Ok(out) => out,
        Err(_) => {
            return if deadline_expired(deadline) {
                BoundedResult::BudgetExpired
            } else {
                BoundedResult::Ready(None)
            };
        }
    };
    if deadline_expired(deadline) {
        return BoundedResult::BudgetExpired;
    }
    if !out.status.success() {
        return BoundedResult::Ready(None);
    }
    let Ok(stdout) = std::str::from_utf8(&out.stdout) else {
        return BoundedResult::Ready(None);
    };
    let flagged: Vec<&str> = stdout
        .lines()
        .filter(|line| {
            let mut chars = line.chars();
            match chars.next() {
                Some('S') => true,                         // skip-worktree
                Some(c) if c.is_ascii_lowercase() => true, // assume-unchanged (h, m, r, c, k, s)
                _ => false,
            }
        })
        .take(5)
        .collect();
    BoundedResult::Ready(if flagged.is_empty() {
        None
    } else {
        Some(flagged.join(", "))
    })
}

fn check_dirty_submodules(
    dir_path: &Path,
    deadline: Option<Instant>,
) -> BoundedResult<Option<String>> {
    if deadline_expired(deadline) {
        return BoundedResult::BudgetExpired;
    }
    if !dir_path.join(".gitmodules").is_file() {
        return BoundedResult::Ready(None);
    }
    let Some(timeout) = remaining_timeout(deadline, CONTROL_TIMEOUT) else {
        return BoundedResult::BudgetExpired;
    };
    let out = match Command::new("git")
        .args([
            "-C",
            dir_path.to_str().unwrap_or("."),
            "submodule",
            "status",
            "--recursive",
        ])
        .bounded_output(timeout)
    {
        Ok(out) => out,
        Err(_) => {
            return if deadline_expired(deadline) {
                BoundedResult::BudgetExpired
            } else {
                BoundedResult::Ready(None)
            };
        }
    };
    if deadline_expired(deadline) {
        return BoundedResult::BudgetExpired;
    }
    if !out.status.success() {
        return BoundedResult::Ready(Some("submodule status unavailable".to_string()));
    }
    let Ok(stdout) = std::str::from_utf8(&out.stdout) else {
        return BoundedResult::Ready(None);
    };
    let dirty: Vec<&str> = stdout
        .lines()
        .filter(|line| line.starts_with('+') || line.starts_with('U'))
        .take(4)
        .collect();
    BoundedResult::Ready(if dirty.is_empty() {
        None
    } else {
        Some(dirty.join(", "))
    })
}

fn check_unclaimed_stashes(
    dir_path: &Path,
    is_standalone_clone: bool,
    branch_name: Option<&str>,
    deadline: Option<Instant>,
) -> BoundedResult<Option<String>> {
    let Some(timeout) = remaining_timeout(deadline, CONTROL_TIMEOUT) else {
        return BoundedResult::BudgetExpired;
    };
    let out = match Command::new("git")
        .args(["-C", dir_path.to_str().unwrap_or("."), "stash", "list"])
        .bounded_output(timeout)
    {
        Ok(out) => out,
        Err(_) => {
            return if deadline_expired(deadline) {
                BoundedResult::BudgetExpired
            } else {
                BoundedResult::Ready(None)
            };
        }
    };
    if deadline_expired(deadline) {
        return BoundedResult::BudgetExpired;
    }
    if !out.status.success() || out.stdout.is_empty() {
        return BoundedResult::Ready(None);
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<&str> = stdout.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.is_empty() {
        return BoundedResult::Ready(None);
    }
    if is_standalone_clone {
        return BoundedResult::Ready(Some(lines[0].to_string()));
    }
    // In a linked worktree, `refs/stash` is shared with the main repo. Only block
    // if a stash references this worktree's branch (e.g. `WIP on <branch>:` or `On <branch>:`).
    if let Some(branch) = branch_name {
        for line in &lines {
            if line.contains(&format!("WIP on {branch}:"))
                || line.contains(&format!("On {branch}:"))
            {
                return BoundedResult::Ready(Some((*line).to_string()));
            }
        }
    }
    BoundedResult::Ready(None)
}

fn load_canonical_refs(
    main_repo: &Path,
    deadline: Option<Instant>,
) -> BoundedResult<Result<HashMap<String, String>, String>> {
    let unavailable =
        || "could not read the complete canonical repository Git ref inventory".to_string();
    let Some(timeout) = remaining_timeout(deadline, CONTROL_TIMEOUT) else {
        return BoundedResult::BudgetExpired;
    };
    let output = match Command::new("git")
        .arg("--no-replace-objects")
        .arg("-C")
        .arg(main_repo)
        .args(["for-each-ref", "--format=%(refname) %(objectname)"])
        .bounded_output(timeout)
    {
        Ok(output) => output,
        Err(_) => {
            return if deadline_expired(deadline) {
                BoundedResult::BudgetExpired
            } else {
                BoundedResult::Ready(Err(unavailable()))
            };
        }
    };
    if deadline_expired(deadline) {
        return BoundedResult::BudgetExpired;
    }
    if !output.status.success() || !output.stderr.is_empty() {
        return BoundedResult::Ready(Err(unavailable()));
    }
    let Ok(stdout) = std::str::from_utf8(&output.stdout) else {
        return BoundedResult::Ready(Err(unavailable()));
    };
    let mut refs = HashMap::new();
    for line in stdout.lines() {
        if deadline_expired(deadline) {
            return BoundedResult::BudgetExpired;
        }
        let mut fields = line.split_whitespace();
        let (Some(reference), Some(oid), None) = (fields.next(), fields.next(), fields.next())
        else {
            return BoundedResult::Ready(Err(unavailable()));
        };
        refs.insert(reference.to_string(), oid.to_string());
    }
    BoundedResult::Ready(Ok(refs))
}

fn check_extra_local_refs(
    main_repo: &Path,
    clone_dir: &Path,
    verified_base_oid: Option<&str>,
    merged_head_oid: Option<&str>,
    deadline: Option<Instant>,
    canonical_refs_cache: &mut Option<Result<HashMap<String, String>, String>>,
) -> BoundedResult<Option<String>> {
    let unavailable = || "could not read the complete standalone Git ref inventory".to_string();
    if canonical_refs_cache.is_none() {
        match load_canonical_refs(main_repo, deadline) {
            BoundedResult::BudgetExpired => return BoundedResult::BudgetExpired,
            BoundedResult::Ready(loaded) => *canonical_refs_cache = Some(loaded),
        }
    }
    let canonical_refs = match canonical_refs_cache.as_ref() {
        Some(Ok(refs)) => refs,
        Some(Err(err)) => return BoundedResult::Ready(Some(err.clone())),
        None => return BoundedResult::Ready(Some(unavailable())),
    };

    let Some(timeout) = remaining_timeout(deadline, CONTROL_TIMEOUT) else {
        return BoundedResult::BudgetExpired;
    };
    let output = match Command::new("git")
        .arg("--no-replace-objects")
        .arg("-C")
        .arg(clone_dir)
        .args([
            "for-each-ref",
            "--format=%(refname) %(objectname) %(objecttype)",
        ])
        .bounded_output(timeout)
    {
        Ok(output) => output,
        Err(_) => {
            return if deadline_expired(deadline) {
                BoundedResult::BudgetExpired
            } else {
                BoundedResult::Ready(Some(unavailable()))
            };
        }
    };
    if deadline_expired(deadline) {
        return BoundedResult::BudgetExpired;
    }
    if !output.status.success() || !output.stderr.is_empty() {
        return BoundedResult::Ready(Some(unavailable()));
    }
    let Ok(stdout) = std::str::from_utf8(&output.stdout) else {
        return BoundedResult::Ready(Some(unavailable()));
    };
    let mut extras = Vec::new();
    for line in stdout.lines() {
        if deadline_expired(deadline) {
            return BoundedResult::BudgetExpired;
        }
        let fields = line.split_whitespace().collect::<Vec<_>>();
        let &[reference, oid, object_type] = fields.as_slice() else {
            return BoundedResult::Ready(Some(unavailable()));
        };
        // Fast path: exact (refname, objectname) match in the canonical repository
        // covers inherited tags, mirrored branches, and mirrored custom refs in O(1).
        if canonical_refs.get(reference).map(String::as_str) == Some(oid) {
            continue;
        }
        // Tags and custom namespaces can hold unique metadata even if they
        // point into integrated history. Preserve them unless already mirrored above.
        let locally_integrated = if object_type == "commit"
            && (reference.starts_with("refs/heads/")
                || reference.starts_with("refs/remotes/origin/")
                || reference == "refs/decapod/base")
        {
            if merged_head_oid.is_some_and(|head| head == oid)
                || verified_base_oid.is_some_and(|base| base == oid)
            {
                true
            } else if let Some(base) = verified_base_oid {
                match git_is_ancestor_bounded(main_repo, oid, base, deadline) {
                    BoundedResult::BudgetExpired => return BoundedResult::BudgetExpired,
                    BoundedResult::Ready(is_ancestor) => is_ancestor,
                }
            } else {
                false
            }
        } else {
            false
        };
        if locally_integrated {
            continue;
        }
        extras.push(format!("{reference}@{oid:.8}"));
        if extras.len() >= 4 {
            break;
        }
    }
    BoundedResult::Ready((!extras.is_empty()).then(|| extras.join(", ")))
}

fn check_reflog_unique_commits(
    main_repo: &Path,
    dir_path: &Path,
    verified_base_oid: Option<&str>,
    merged_head_oid: Option<&str>,
    is_standalone_clone: bool,
    deadline: Option<Instant>,
) -> BoundedResult<Option<String>> {
    let unavailable = || "could not read the complete workspace reflog inventory".to_string();
    let Some(timeout) = remaining_timeout(deadline, CONTROL_TIMEOUT) else {
        return BoundedResult::BudgetExpired;
    };
    let mut command = Command::new("git");
    command
        .arg("--no-replace-objects")
        .arg("-C")
        .arg(dir_path)
        .args(["log", "-g", "--max-count=129", "--format=%H"]);
    if is_standalone_clone {
        command.arg("--all");
    }
    let output = match command.arg("HEAD").bounded_output(timeout) {
        Ok(output) => output,
        Err(_) => {
            return if deadline_expired(deadline) {
                BoundedResult::BudgetExpired
            } else {
                BoundedResult::Ready(Some(unavailable()))
            };
        }
    };
    if deadline_expired(deadline) {
        return BoundedResult::BudgetExpired;
    }
    if !output.status.success() || !output.stderr.is_empty() {
        return BoundedResult::Ready(Some(unavailable()));
    }
    let Ok(stdout) = std::str::from_utf8(&output.stdout) else {
        return BoundedResult::Ready(Some(unavailable()));
    };
    // A truncated history gives no uniqueness proof. Linked checkouts use
    // their checkout-specific HEAD reflog, while clones own all their reflogs.
    if stdout.lines().count() > 128 {
        return BoundedResult::Ready(Some(
            "workspace reflog exceeds the bounded verification limit".to_string(),
        ));
    }
    let mut seen = HashSet::new();
    for line in stdout.lines() {
        if deadline_expired(deadline) {
            return BoundedResult::BudgetExpired;
        }
        let oid = line.trim();
        if oid.is_empty() || !seen.insert(oid.to_string()) {
            continue;
        }
        if merged_head_oid.is_some_and(|h| h == oid) {
            continue;
        }
        if let Some(base) = verified_base_oid {
            if oid == base {
                continue;
            }
            match git_is_ancestor_bounded(main_repo, oid, base, deadline) {
                BoundedResult::BudgetExpired => return BoundedResult::BudgetExpired,
                BoundedResult::Ready(true) => continue,
                BoundedResult::Ready(false) => {}
            }
        }
        // Also check ancestry in candidate dir against merged_head_oid (if merged_head_oid
        // was verified merged, its ancestors are part of the merged PR history!)
        if let Some(head) = merged_head_oid {
            match git_is_ancestor_bounded(dir_path, oid, head, deadline) {
                BoundedResult::BudgetExpired => return BoundedResult::BudgetExpired,
                BoundedResult::Ready(true) => continue,
                BoundedResult::Ready(false) => {}
            }
        }
        return BoundedResult::Ready(Some(oid.to_string()));
    }
    BoundedResult::Ready(None)
}

<<<<<<< HEAD
fn build_legacy_backfill_entry_until(
    dir_path: &Path,
    persisted_path: &str,
    deadline: Option<Instant>,
) -> Option<LegacyBackfillEntry> {
    if deadline_expired(deadline) {
        return None;
    }
||||||| 8fd6a0de1
fn build_legacy_backfill_entry(dir_path: &Path, persisted_path: &str) -> LegacyBackfillEntry {
=======
fn build_legacy_backfill_entry(
    dir_path: &Path,
    persisted_path: &str,
    is_cloud: bool,
) -> LegacyBackfillEntry {
>>>>>>> origin/master
    let detected_kind = if dir_path.join(".git").is_file() {
        "linked_worktree"
    } else if dir_path.join(".git").is_dir() {
        "standalone_clone"
    } else {
        "plain_directory"
    };
    let branch = match git_current_branch_optional_bounded(dir_path, deadline) {
        BoundedResult::Ready(branch) => branch,
        BoundedResult::BudgetExpired => return None,
    };
    let dirty_timeout = remaining_timeout(deadline, CONTROL_TIMEOUT)?;
    let dirty = match workspace::worktree_is_dirty_with_timeout(dir_path, dirty_timeout) {
        Ok(dirty) => {
            if deadline_expired(deadline) {
                return None;
            }
            dirty
        }
        Err(_) => {
            if deadline_expired(deadline) {
                return None;
            }
            true
        }
    };
    let ignored_assets =
        !workspace_storage::find_ignored_nonreproducible_assets_until(dir_path, deadline)?
            .is_empty();
    let usage = workspace_storage::measure_directory_bytes_until(dir_path, deadline)?;
    if deadline_expired(deadline) {
        return None;
    }
    Some(LegacyBackfillEntry {
        path: persisted_path.to_string(),
        detected_kind: detected_kind.to_string(),
        state: ManagedResourceState::LegacyUnverified,
        physical_bytes: usage.physical_bytes,
        branch,
        has_uncommitted_or_unique_work: dirty
            || ignored_assets
            || checkout_state_blocker(dir_path, is_cloud).is_some(),
        operator_steps: vec![
            format!(
                "Inspect contents and git status under `{persisted_path}` (no receipt was forged)."
            ),
            "Verify no unpushed commits, stashes, or ignored non-reproducible assets remain."
                .to_string(),
            format!(
                "Archive needed artifacts, then remove `{persisted_path}` explicitly if no longer required."
            ),
        ],
    })
}

fn load_worktree_index_bounded(
    main_repo: &Path,
    deadline: Option<Instant>,
) -> Result<BoundedResult<HashMap<PathBuf, WorktreeInfo>>, DecapodError> {
    let Some(timeout) = remaining_timeout(deadline, CONTROL_TIMEOUT) else {
        return Ok(BoundedResult::BudgetExpired);
    };
    let worktrees_output = match Command::new("git")
        .args([
            "-C",
            main_repo.to_str().unwrap_or("."),
            "worktree",
            "list",
            "--porcelain",
        ])
        .bounded_output(timeout)
    {
        Ok(out) => out,
        Err(error) => {
            if deadline_expired(deadline) {
                return Ok(BoundedResult::BudgetExpired);
            }
            return Err(DecapodError::IoError(error));
        }
    };
    if deadline_expired(deadline) {
        return Ok(BoundedResult::BudgetExpired);
    }

    if !worktrees_output.status.success() {
        return Err(DecapodError::ValidationError(format!(
            "Failed to list git worktrees: {}",
            String::from_utf8_lossy(&worktrees_output.stderr)
        )));
    }

    // Index the Git snapshot once instead of resolving every registered path
    // again for each directory entry. Keep the first record for any alias (PR #2072).
    let mut worktrees = HashMap::new();
    let mut current_path = None;
    let mut current_branch = None;
    let mut current_head = None;

    for line in String::from_utf8_lossy(&worktrees_output.stdout).lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            if let Some(path) = current_path.take() {
                worktrees.entry(path).or_insert(WorktreeInfo {
                    branch: current_branch.take(),
                    head: current_head.take(),
                });
            }
            current_path = Some(normalize_path_for_compare(Path::new(p.trim())));
        } else if let Some(b) = line.strip_prefix("branch ") {
            current_branch = Some(b.trim().to_string());
        } else if let Some(h) = line.strip_prefix("HEAD ") {
            current_head = Some(h.trim().to_string());
        }
    }
    if let Some(path) = current_path {
        worktrees.entry(path).or_insert(WorktreeInfo {
            branch: current_branch,
            head: current_head,
        });
    }
    Ok(BoundedResult::Ready(worktrees))
}

fn normalize_path_for_compare(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

fn process_is_inside_workspace(process_dir: Option<&Path>, workspace_dir: &Path) -> bool {
    let Some(current) = process_dir else {
        return false;
    };
    let current = normalize_path_for_compare(current);
    let workspace = normalize_path_for_compare(workspace_dir);
    current == workspace || current.starts_with(&workspace)
}

fn branch_contains_any_todo_id_or_hash(name: &str, active_refs: &[AssignedTodoRef]) -> bool {
    let lower = name.to_lowercase();
    active_refs.iter().any(|r| {
        (!r.id.is_empty() && lower.contains(&r.id.to_lowercase()))
            || (!r.hash.is_empty() && lower.contains(&r.hash.to_lowercase()))
    })
}

fn budget_exceeded(deadline: Option<Instant>, evaluated: usize, options: &GcOptions) -> bool {
    if deadline_expired(deadline) {
        return true;
    }
    if let Some(max_cands) = options.max_candidates
        && evaluated >= max_cands
    {
        return true;
    }
    false
}

fn configured_debounce_seconds(main_repo: &Path) -> u64 {
    crate::cli::DecapodProjectConfig::load(main_repo)
        .ok()
        .and_then(|c| c.workspace.gc_debounce_seconds)
        .unwrap_or(DEFAULT_GC_DEBOUNCE_SECONDS)
}

fn debounce_stamp_path(main_repo: &Path) -> Option<PathBuf> {
    if is_cloud_workspace_root(main_repo) {
        cloud_lifecycle_dir(main_repo)
            .ok()
            .map(|dir| dir.join("workspace-gc.last"))
    } else {
        Some(main_repo.join(".decapod/data/maintenance/workspace-gc.last"))
    }
}

fn is_debounced(main_repo: &Path, debounce_secs: u64) -> bool {
    let Some(path) = debounce_stamp_path(main_repo) else {
        return false;
    };
    let Ok(raw) = fs::read_to_string(&path) else {
        return false;
    };
    let Ok(last_epoch) = raw.trim().parse::<u64>() else {
        return false;
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    now.saturating_sub(last_epoch) < debounce_secs
}

fn record_debounce_stamp(main_repo: &Path) {
    let Some(path) = debounce_stamp_path(main_repo) else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs_permissions::ensure_private_dir(parent);
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let _ = fs_permissions::write_private(&path, now.to_string().into_bytes());
}

fn parse_yyyy_mm_dd_end_of_day(raw: &str) -> Result<u64, DecapodError> {
    let format = ::time::format_description::parse_borrowed::<2>("[year]-[month]-[day]")
        .map_err(|e| DecapodError::ValidationError(format!("invalid date format: {e}")))?;
    let date = ::time::Date::parse(raw.trim(), &format).map_err(|e| {
        DecapodError::ValidationError(format!(
            "WORKSPACE_GC_INVALID_DATE: expected YYYY-MM-DD for --before, got {raw:?}: {e}"
        ))
    })?;
    let dt = date
        .with_hms(23, 59, 59)
        .map_err(|e| DecapodError::ValidationError(e.to_string()))?
        .assume_utc();
    let ts = dt.unix_timestamp();
    if ts < 0 {
        return Ok(0);
    }
    Ok(ts as u64)
}
