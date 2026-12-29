//! Strictly read-only, bounded source-led provenance tracing (#2394).
//!
//! Starting from an immutable accepted Git commit and exact repository-relative
//! file path (plus optional content SHA-256 and line range), traces recorded
//! contributions, checkpoints, intents, decisions, tasks, custody roles, and
//! historical proof evidence strictly anchored to that revision without
//! requiring task IDs as inputs and without mutating Git or SQLite state.
//!
//! Guardrail invariants:
//! - Strictly read-only (`read_only = true`, `authoritative = false`).
//! - Never discloses raw file contents (`discloses_file_contents = false`).
//! - Never mutates Git, SQLite/WAL/SHM, or governance files.
//! - Rejects partial SHAs, branch names, traversal, and Git pathspec magic.
//! - Never follows renames (`--no-renames`) or attributes equal bytes across
//!   unrelated paths or later path reuse.
//! - Keeps `author`, `executor`, and `custody_holder` strictly distinct.
//! - Separates file-level attribution from line-level proof and separates
//!   historical validity from current applicability (`grants_current_readiness = false`).

pub mod knowledge_trace;

use crate::core::error::DecapodError;
use crate::core::governance_document::GOVERNANCE_PATH;
use crate::core::observability_projections::provenance::redact_provenance_text;
use crate::core::observability_projections::snapshot::{
    OBSERVE_SCHEMA_VERSION, ObservationSnapshot, capture_observation_with, is_cloud_backend,
    is_secret_sensitive_path, load_raw_governance_json_readonly, open_sqlite_readonly,
    run_git_readonly, run_git_stdout_trimmed, sha256_hex,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

pub const SOURCE_PROVENANCE_SCHEMA_VERSION: &str = "decapod.observe-source-provenance.v1";
pub const DEFAULT_SOURCE_PROVENANCE_LIMIT: usize = 16;
pub const HARD_SOURCE_PROVENANCE_LIMIT: usize = 64;
pub const DEFAULT_MAX_COMMITS_SCANNED: usize = 64;
pub const HARD_MAX_COMMITS_SCANNED: usize = 256;
const MAX_DECISIONS_SCANNED: usize = 256;

/// Caller-supplied immutable source selector for source-led provenance tracing (#2394).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SourceProvenanceQuery {
    /// Full immutable 40-char (SHA-1) or 64-char (SHA-256) hex commit OID.
    pub commit: String,
    /// Exact repo-relative file path (no leading `/`, no `..`, no Git pathspec magic).
    pub path: String,
    /// Optional expected `sha256:<64hex>` content digest of `<commit>:<path>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_sha256: Option<String>,
    /// Optional 1-based inclusive start line (reported honestly as file-level-only when unsupported).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_start: Option<usize>,
    /// Optional 1-based inclusive end line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_end: Option<usize>,
    /// Optional expected canonical `repo_id` scope guard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_repo_id: Option<String>,
    /// Page size (clamped to `1..=HARD_SOURCE_PROVENANCE_LIMIT`).
    #[serde(default = "default_page_limit")]
    pub limit: usize,
    /// Opaque pagination cursor binding offset and observation watermark.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// Maximum commits scanned along `<commit>` history (clamped to `1..=HARD_MAX_COMMITS_SCANNED`).
    #[serde(default = "default_max_commits_scanned")]
    pub max_commits_scanned: usize,
}

fn default_page_limit() -> usize {
    DEFAULT_SOURCE_PROVENANCE_LIMIT
}

fn default_max_commits_scanned() -> usize {
    DEFAULT_MAX_COMMITS_SCANNED
}

/// Resolution status for source-led provenance queries.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SourceProvenanceStatus {
    Resolved,
    Partial,
    Unavailable,
    Denied,
    RestartRequired,
}

/// Strict separation of actor roles observed on a contribution or link.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ActorRoleAttribution {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub committer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custody_holder: Option<String>,
}

/// Exact immutable target identity resolved at `<commit>:<path>`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SourceTargetIdentity {
    pub commit_sha: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree_sha: Option<String>,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blob_oid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_byte_length: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_line_start: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_line_end: Option<usize>,
    pub granularity: String,
    pub line_granularity_supported: bool,
    pub is_current_head: bool,
}

/// Distinguishes explicit verified links from unverified heuristic candidates.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum ProvenanceLinkClass {
    Explicit,
    Candidate,
}

/// One typed provenance link from the requested source target to a contribution,
/// checkpoint, intent, decision, task, trajectory, or historical proof record.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SourceProvenanceLink {
    /// Deterministic stable link identifier.
    pub link_id: String,
    /// `explicit` (direct commit/trailer/path/proof_ref binding) vs `candidate` (co-located context).
    pub link_class: ProvenanceLinkClass,
    /// One of `contribution`, `revert`, `checkpoint`, `intent`, `claim`, `decision`, `task`, `proof_evidence`.
    pub relationship_kind: String,
    /// Logical identifier of the linked entity (commit SHA, checkpoint ID, decision ID, task ID, etc.).
    pub target_id: String,
    /// Exact evidence basis justifying this link (never proximity or byte-similarity alone).
    pub basis: String,
    /// Observation scope (`immutable_git_commit`, `historical_governance_json`, `local_sqlite_readonly`).
    pub observation_scope: String,
    /// Granularity attested by this link (`file_level_only`, `commit_level_only`, `task_level_only`).
    pub granularity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_sha: Option<String>,
    pub commit_depth_from_target: usize,
    pub roles: ActorRoleAttribution,
    pub is_revert: bool,
    pub summary: String,
}

/// Historical validity vs current applicability separation (#2239 / #2394).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SourceProvenanceApplicability {
    /// Whether the requested revision carried recorded governance checkpoints or proof receipts.
    pub historical_governance_present: bool,
    pub historical_checkpoint_count: usize,
    pub historical_proof_receipt_present: bool,
    pub historical_proof_passed: Option<bool>,
    /// Current checkout & policy comparison — kept strictly distinct from historical result.
    pub current_head_sha: Option<String>,
    pub superseded_by_current_head: bool,
    pub revision_policy_sha256: Option<String>,
    pub current_policy_sha256: Option<String>,
    pub policy_changed_since_revision: bool,
    /// Always `false`: historical source provenance inspection NEVER grants current validation readiness.
    pub grants_current_readiness: bool,
    pub applicability_summary: String,
}

/// Explicit coverage, multi-actor, revert, and gap disclosures.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SourceProvenanceCoverage {
    pub commits_scanned: usize,
    pub max_commits_scanned: usize,
    pub scan_truncated: bool,
    pub total_links_available: usize,
    pub returned_links: usize,
    pub explicit_link_count: usize,
    pub candidate_link_count: usize,
    pub distinct_authors: Vec<String>,
    pub multi_actor_file: bool,
    pub revert_commits_observed: usize,
    pub missing_or_unsupported_notes: Vec<String>,
}

/// Deterministic pagination metadata with observation-change restart detection.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SourceProvenancePagination {
    pub limit: usize,
    pub offset: usize,
    pub has_more: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub observation_watermark: String,
    pub restart_required: bool,
}

/// Top-level strictly read-only source-led provenance projection (#2394).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SourceProvenanceProjection {
    pub schema_version: String,
    pub projection_schema_version: String,
    pub read_only: bool,
    pub authoritative: bool,
    pub reference_is_not_authority: bool,
    pub reference_is_not_proof: bool,
    pub discloses_file_contents: bool,
    pub status: SourceProvenanceStatus,
    pub reason_code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_hint: Option<String>,
    pub snapshot: ObservationSnapshot,
    pub target: SourceTargetIdentity,
    pub applicability: SourceProvenanceApplicability,
    pub coverage: SourceProvenanceCoverage,
    pub pagination: SourceProvenancePagination,
    pub links: Vec<SourceProvenanceLink>,
    pub response_digest: String,
}

fn is_valid_full_commit_oid(raw: &str) -> bool {
    let s = raw.trim();
    (s.len() == 40 || s.len() == 64)
        && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        && s.bytes().any(|b| b != b'0')
}

fn is_valid_sha256_prefixed(raw: &str) -> bool {
    let Some(hex) = raw.trim().strip_prefix("sha256:") else {
        return false;
    };
    hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn validate_exact_source_path(raw: &str) -> Result<String, (&'static str, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 1024 {
        return Err((
            "SOURCE_PROVENANCE_INVALID_PATH",
            "Source path must be a non-empty repo-relative path (<= 1024 bytes).".into(),
        ));
    }
    // Reject absolute paths, backslashes, NUL/control chars, traversal, and Git pathspec magic.
    if trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || trimmed.starts_with(':')
        || trimmed.starts_with('-')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
        || trimmed.chars().any(|c| c.is_control())
        || trimmed.contains(":(")
        || trimmed.contains(":/")
        || trimmed.contains(":!")
        || trimmed.contains(":^")
    {
        return Err((
            "SOURCE_PROVENANCE_INVALID_PATH",
            "Source path must be an exact repo-relative path without absolute prefixes, traversal, or Git pathspec magic.".into(),
        ));
    }
    let mut normalized = Vec::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err((
                "SOURCE_PROVENANCE_INVALID_PATH",
                "Source path must not contain empty, '.', or '..' path segments.".into(),
            ));
        }
        normalized.push(seg);
    }
    let rel = normalized.join("/");
    if is_secret_sensitive_path(&rel) {
        return Err((
            "SOURCE_PROVENANCE_SECRET_PATH_DENIED",
            "Secret-sensitive paths are denied by read-only source provenance inspection.".into(),
        ));
    }
    Ok(rel)
}

fn encode_cursor(offset: usize, watermark: &str) -> String {
    format!("spv1:{offset}:{watermark}")
}

fn decode_cursor(raw: &str) -> Result<(usize, String), String> {
    let trimmed = raw.trim();
    let rest = trimmed
        .strip_prefix("spv1:")
        .ok_or_else(|| "invalid cursor prefix; expected 'spv1:'".to_string())?;
    let (off_str, wm) = rest
        .split_once(':')
        .ok_or_else(|| "malformed cursor payload".to_string())?;
    let offset = off_str
        .parse::<usize>()
        .map_err(|_| "invalid cursor offset".to_string())?;
    if wm.is_empty() || wm.len() > 128 {
        return Err("invalid cursor watermark".to_string());
    }
    Ok((offset, wm.to_string()))
}

fn read_git_bytes_at_commit(repo_root: &Path, commit: &str, rel_path: &str) -> Option<Vec<u8>> {
    let spec = format!("{commit}:{rel_path}");
    run_git_readonly(repo_root, &["show", &spec])
}

fn read_git_json_at_commit(repo_root: &Path, commit: &str, rel_path: &str) -> Option<Value> {
    let bytes = read_git_bytes_at_commit(repo_root, commit, rel_path)?;
    serde_json::from_slice(&bytes).ok()
}

fn read_git_blob_oid_at_commit(repo_root: &Path, commit: &str, rel_path: &str) -> Option<String> {
    let entry = run_git_stdout_trimmed(repo_root, &["ls-tree", commit, "--", rel_path])?;
    if !entry.starts_with("100644 blob ") {
        return None;
    }
    entry.split_whitespace().nth(2).map(str::to_string)
}

fn first_parent_at_commit(repo_root: &Path, commit: &str) -> Option<String> {
    let line = run_git_stdout_trimmed(repo_root, &["rev-list", "--parents", "-n", "1", commit])?;
    line.split_whitespace().nth(1).map(str::to_string)
}

enum HistoricalGovernanceAtCommit {
    Canonical {
        doc: Box<crate::core::governance_document::GovernanceDocument>,
    },
    Legacy(Value),
}

fn read_historical_governance_at_commit(
    repo_root: &Path,
    commit: &str,
) -> Option<HistoricalGovernanceAtCommit> {
    let bytes = read_git_bytes_at_commit(repo_root, commit, GOVERNANCE_PATH)?;
    let raw: Value = serde_json::from_slice(&bytes).ok()?;
    match crate::core::governance_document::parse_historical_bytes(&bytes) {
        Ok(doc) => Some(HistoricalGovernanceAtCommit::Canonical { doc: Box::new(doc) }),
        Err(_) => Some(HistoricalGovernanceAtCommit::Legacy(raw)),
    }
}

fn read_git_blob_sha256_at_commit(
    repo_root: &Path,
    commit: &str,
    rel_path: &str,
) -> Option<String> {
    let bytes = read_git_bytes_at_commit(repo_root, commit, rel_path)?;
    Some(sha256_hex(&bytes))
}

fn qualify_historical_validation_section(
    val_sec: &Value,
    commit_sha: &str,
    target_roles: ActorRoleAttribution,
    historical_proof_receipt_present: &mut bool,
    historical_proof_passed: &mut Option<bool>,
    links: &mut Vec<SourceProvenanceLink>,
    missing_notes: &mut Vec<String>,
) {
    match serde_json::from_value::<crate::core::validate::ValidationReceipt>(val_sec.clone()) {
        Ok(receipt) => {
            *historical_proof_receipt_present = true;
            let expected_hash = receipt
                .with_recomputed_hash()
                .ok()
                .map(|recomputed| recomputed.receipt_hash);
            let schema_and_kind_ok =
                receipt.schema_version == "1.0.0" && receipt.kind == "validation_receipt";
            let hash_matches = expected_hash.as_deref() == Some(receipt.receipt_hash.as_str());
            let integrity_ok = schema_and_kind_ok && hash_matches;
            let matches_target_commit = receipt.git_revision == commit_sha;

            let integrity_label = if !schema_and_kind_ok {
                "malformed_schema_or_kind"
            } else if !hash_matches {
                "malformed_digest"
            } else {
                "verified_integrity"
            };

            if !integrity_ok {
                *historical_proof_passed = Some(false);
                missing_notes.push(format!(
                    "Historical validation receipt at {commit_sha} failed integrity check ({integrity_label}); recorded status is not trusted."
                ));
            } else if receipt.status == "ok" && receipt.fail_count == 0 {
                *historical_proof_passed = Some(true);
            } else {
                *historical_proof_passed = Some(false);
            }

            if !matches_target_commit {
                missing_notes.push(format!(
                    "Historical validation receipt stored in {commit_sha}:.decapod/governance.json evaluated commit {} (not {commit_sha}); earlier receipt cannot grant pass to later containing commit.",
                    receipt.git_revision
                ));
            }

            let link_class = if integrity_ok && matches_target_commit {
                ProvenanceLinkClass::Explicit
            } else {
                ProvenanceLinkClass::Candidate
            };

            links.push(SourceProvenanceLink {
                link_id: format!("proof:validation:{commit_sha}"),
                link_class,
                relationship_kind: "proof_evidence".to_string(),
                target_id: format!("validation:{}", receipt.git_revision),
                basis: format!(
                    "Typed ValidationReceipt in {commit_sha}:.decapod/governance.json evaluating commit {} (integrity={integrity_label}, matches_target_commit={matches_target_commit}; historical result only; grants_current_readiness=false)",
                    receipt.git_revision
                ),
                observation_scope: "historical_governance_json".to_string(),
                granularity: "commit_level_only".to_string(),
                commit_sha: Some(commit_sha.to_string()),
                commit_depth_from_target: 0,
                roles: target_roles,
                is_revert: false,
                summary: format!(
                    "Typed validation receipt status={} fail_count={} integrity={integrity_label} evaluated_commit={} matches_target={matches_target_commit}",
                    receipt.status, receipt.fail_count, receipt.git_revision
                ),
            });
        }
        Err(_) => {
            if let Some(status_str) = val_sec.get("status").and_then(Value::as_str)
                && !status_str.trim().is_empty()
            {
                *historical_proof_receipt_present = false;
                *historical_proof_passed = None;
                missing_notes.push(format!(
                    "Validation section at {commit_sha} contains status-only text ('{status_str}') without a typed ValidationReceipt; bare status strings are never treated as verified receipts."
                ));
                links.push(SourceProvenanceLink {
                    link_id: format!("proof:validation:{commit_sha}"),
                    link_class: ProvenanceLinkClass::Candidate,
                    relationship_kind: "proof_evidence".to_string(),
                    target_id: format!("validation_status_only:{commit_sha}"),
                    basis: format!(
                        "Status-only validation object in {commit_sha}:.decapod/governance.json (no typed ValidationReceipt; unverified status text only)"
                    ),
                    observation_scope: "historical_governance_json".to_string(),
                    granularity: "commit_level_only".to_string(),
                    commit_sha: Some(commit_sha.to_string()),
                    commit_depth_from_target: 0,
                    roles: target_roles,
                    is_revert: false,
                    summary: format!(
                        "Unverified status-only validation text status={status_str} at {commit_sha} (not a typed receipt)"
                    ),
                });
            }
        }
    }
}

fn build_denied_or_unavailable(
    snapshot: ObservationSnapshot,
    query: &SourceProvenanceQuery,
    status: SourceProvenanceStatus,
    reason_code: &str,
    recovery_hint: impl Into<String>,
    missing_note: impl Into<String>,
) -> SourceProvenanceProjection {
    let current_head = snapshot.worktree.head_commit.clone();
    let limit = query.limit.clamp(1, HARD_SOURCE_PROVENANCE_LIMIT);
    let max_commits = query.max_commits_scanned.clamp(1, HARD_MAX_COMMITS_SCANNED);
    let target = SourceTargetIdentity {
        commit_sha: query.commit.trim().to_string(),
        tree_sha: None,
        path: query.path.trim().to_string(),
        blob_oid: None,
        content_sha256: None,
        content_byte_length: None,
        requested_line_start: query.line_start,
        requested_line_end: query.line_end,
        granularity: "file_level_only".to_string(),
        line_granularity_supported: false,
        is_current_head: false,
    };
    let applicability = SourceProvenanceApplicability {
        historical_governance_present: false,
        historical_checkpoint_count: 0,
        historical_proof_receipt_present: false,
        historical_proof_passed: None,
        current_head_sha: current_head,
        superseded_by_current_head: false,
        revision_policy_sha256: None,
        current_policy_sha256: None,
        policy_changed_since_revision: false,
        grants_current_readiness: false,
        applicability_summary:
            "Source target not resolved; no historical or current applicability established."
                .to_string(),
    };
    let coverage = SourceProvenanceCoverage {
        commits_scanned: 0,
        max_commits_scanned: max_commits,
        scan_truncated: false,
        total_links_available: 0,
        returned_links: 0,
        explicit_link_count: 0,
        candidate_link_count: 0,
        distinct_authors: Vec::new(),
        multi_actor_file: false,
        revert_commits_observed: 0,
        missing_or_unsupported_notes: vec![missing_note.into()],
    };
    let watermark = sha256_hex(
        format!(
            "unavailable:{}:{}:{}",
            target.commit_sha, target.path, reason_code
        )
        .as_bytes(),
    );
    let pagination = SourceProvenancePagination {
        limit,
        offset: 0,
        has_more: false,
        next_cursor: None,
        observation_watermark: watermark[..16].to_string(),
        restart_required: status == SourceProvenanceStatus::RestartRequired,
    };
    let mut proj = SourceProvenanceProjection {
        schema_version: SOURCE_PROVENANCE_SCHEMA_VERSION.to_string(),
        projection_schema_version: OBSERVE_SCHEMA_VERSION.to_string(),
        read_only: true,
        authoritative: false,
        reference_is_not_authority: true,
        reference_is_not_proof: true,
        discloses_file_contents: false,
        status,
        reason_code: reason_code.to_string(),
        recovery_hint: Some(recovery_hint.into()),
        snapshot,
        target,
        applicability,
        coverage,
        pagination,
        links: Vec::new(),
        response_digest: String::new(),
    };
    proj.response_digest = compute_projection_digest(&proj);
    proj
}

fn compute_projection_digest(proj: &SourceProvenanceProjection) -> String {
    let encoded = serde_json::to_vec(&(
        &proj.schema_version,
        &proj.status,
        &proj.reason_code,
        &proj.target,
        &proj.applicability,
        &proj.coverage,
        &proj.pagination,
        &proj.links,
    ))
    .unwrap_or_default();
    sha256_hex(&encoded)
}

/// Project bounded, strictly read-only source-led provenance for `(commit, path)` (#2394).
pub fn project_source_provenance(
    repo_root: &Path,
    query: &SourceProvenanceQuery,
) -> Result<SourceProvenanceProjection, DecapodError> {
    let limit = query.limit.clamp(1, HARD_SOURCE_PROVENANCE_LIMIT);
    let max_commits = query.max_commits_scanned.clamp(1, HARD_MAX_COMMITS_SCANNED);

    let (snapshot, inner) = capture_observation_with(repo_root, |root, data_root| {
        Ok(collect_source_provenance_inner(
            root,
            data_root,
            query,
            limit,
            max_commits,
        ))
    })?;

    // Check expected_repo_id cross-scope guard fail-closed.
    if let Some(expected_repo) = query.expected_repo_id.as_deref()
        && expected_repo.trim() != snapshot.repository.repo_id
    {
        return Ok(build_denied_or_unavailable(
            snapshot,
            query,
            SourceProvenanceStatus::Denied,
            "SOURCE_PROVENANCE_REPO_SCOPE_MISMATCH",
            "Pass the canonical repo_id matching the observed repository.",
            "Caller-asserted repo_id did not match the observed repository.",
        ));
    }

    match inner {
        InnerOutcome::Immediate {
            status,
            reason_code,
            recovery_hint,
            missing_note,
        } => Ok(build_denied_or_unavailable(
            snapshot,
            query,
            status,
            reason_code,
            recovery_hint,
            missing_note,
        )),
        InnerOutcome::Collected(collected) => {
            let current_head = snapshot.worktree.head_commit.clone();
            let is_current_head = current_head.as_deref() == Some(collected.commit_sha.as_str());
            let superseded_by_current_head = !is_current_head && current_head.is_some();

            let policy_changed_since_revision = match (
                collected.revision_policy_sha256.as_deref(),
                collected.current_policy_sha256.as_deref(),
            ) {
                (Some(rev_p), Some(cur_p)) => rev_p != cur_p,
                (None, Some(_)) | (Some(_), None) => true,
                (None, None) => false,
            };

            let observation_watermark = sha256_hex(
                format!(
                    "wm:{}:{}:{}:{}:{}",
                    collected.commit_sha,
                    collected.blob_oid,
                    current_head.as_deref().unwrap_or("none"),
                    collected.current_policy_sha256.as_deref().unwrap_or("none"),
                    collected.links.len()
                )
                .as_bytes(),
            )[..16]
                .to_string();

            // Cursor validation & changed-observation restart detection.
            let mut offset = 0usize;
            if let Some(raw_cursor) = query.cursor.as_deref() {
                match decode_cursor(raw_cursor) {
                    Ok((cursor_offset, cursor_wm)) => {
                        if cursor_wm != observation_watermark {
                            return Ok(build_denied_or_unavailable(
                                snapshot,
                                query,
                                SourceProvenanceStatus::RestartRequired,
                                "SOURCE_PROVENANCE_OBSERVATION_CHANGED",
                                "Repository observation changed since the cursor was issued; restart pagination from offset 0 without cursor.",
                                format!(
                                    "Cursor watermark {cursor_wm} differs from current observation watermark {observation_watermark}."
                                ),
                            ));
                        }
                        offset = cursor_offset;
                    }
                    Err(err) => {
                        return Ok(build_denied_or_unavailable(
                            snapshot,
                            query,
                            SourceProvenanceStatus::Denied,
                            "SOURCE_PROVENANCE_INVALID_CURSOR",
                            "Provide a valid cursor returned by a prior observe.evidence_ref source_trace response, or omit cursor to start from page 0.",
                            err,
                        ));
                    }
                }
            }

            let total_links = collected.links.len();
            let page_end = (offset + limit).min(total_links);
            let page_links = if offset < total_links {
                collected.links[offset..page_end].to_vec()
            } else {
                Vec::new()
            };
            let has_more = page_end < total_links;
            let next_cursor = if has_more {
                Some(encode_cursor(page_end, &observation_watermark))
            } else {
                None
            };

            let explicit_count = collected
                .links
                .iter()
                .filter(|l| l.link_class == ProvenanceLinkClass::Explicit)
                .count();
            let candidate_count = total_links.saturating_sub(explicit_count);

            let mut missing_notes = collected.missing_notes;
            if query.line_start.is_some() || query.line_end.is_some() {
                missing_notes.push(
                    "Line-range granularity is unsupported: recorded checkpoints, decisions, and historical proof receipts attest file/commit/task scope only and do not prove individual lines."
                        .to_string(),
                );
            }
            if policy_changed_since_revision {
                missing_notes.push(
                    "Repository policy (.decapod/config.toml) changed between the requested historical revision and current HEAD; historical checks do not establish current applicability."
                        .to_string(),
                );
            }
            if collected.scan_truncated {
                missing_notes.push(format!(
                    "Commit history scan reached the configured bound ({max_commits} commits); earlier revisions were not scanned."
                ));
            }

            let applicability_summary = if collected.historical_proof_receipt_present {
                if policy_changed_since_revision || superseded_by_current_head {
                    "Historical governance proof receipt recorded at revision, but current HEAD and/or policy has moved; historical result does not grant current readiness."
                        .to_string()
                } else {
                    "Historical governance proof receipt recorded at revision; read-only inspection never grants current validation readiness."
                        .to_string()
                }
            } else {
                "No historical proof receipt recorded at this revision; file-level checkpoints and decisions alone do not constitute current proof."
                    .to_string()
            };

            let (status, reason_code) = if !missing_notes.is_empty()
                || collected.scan_truncated
                || query.line_start.is_some()
                || query.line_end.is_some()
            {
                (
                    SourceProvenanceStatus::Partial,
                    "SOURCE_PROVENANCE_RESOLVED_WITH_GAPS",
                )
            } else {
                (
                    SourceProvenanceStatus::Resolved,
                    "SOURCE_PROVENANCE_RESOLVED",
                )
            };

            let target = SourceTargetIdentity {
                commit_sha: collected.commit_sha,
                tree_sha: Some(collected.tree_sha),
                path: collected.path,
                blob_oid: Some(collected.blob_oid),
                content_sha256: Some(collected.content_sha256),
                content_byte_length: Some(collected.content_byte_length),
                requested_line_start: query.line_start,
                requested_line_end: query.line_end,
                granularity: "file_level_only".to_string(),
                line_granularity_supported: false,
                is_current_head,
            };

            let applicability = SourceProvenanceApplicability {
                historical_governance_present: collected.historical_governance_present,
                historical_checkpoint_count: collected.historical_checkpoint_count,
                historical_proof_receipt_present: collected.historical_proof_receipt_present,
                historical_proof_passed: collected.historical_proof_passed,
                current_head_sha: current_head,
                superseded_by_current_head,
                revision_policy_sha256: collected.revision_policy_sha256,
                current_policy_sha256: collected.current_policy_sha256,
                policy_changed_since_revision,
                grants_current_readiness: false,
                applicability_summary,
            };

            let coverage = SourceProvenanceCoverage {
                commits_scanned: collected.commits_scanned,
                max_commits_scanned: max_commits,
                scan_truncated: collected.scan_truncated,
                total_links_available: total_links,
                returned_links: page_links.len(),
                explicit_link_count: explicit_count,
                candidate_link_count: candidate_count,
                distinct_authors: collected.distinct_authors,
                multi_actor_file: collected.multi_actor_file,
                revert_commits_observed: collected.revert_commits_observed,
                missing_or_unsupported_notes: missing_notes,
            };

            let pagination = SourceProvenancePagination {
                limit,
                offset,
                has_more,
                next_cursor,
                observation_watermark,
                restart_required: false,
            };

            let mut proj = SourceProvenanceProjection {
                schema_version: SOURCE_PROVENANCE_SCHEMA_VERSION.to_string(),
                projection_schema_version: OBSERVE_SCHEMA_VERSION.to_string(),
                read_only: true,
                authoritative: false,
                reference_is_not_authority: true,
                reference_is_not_proof: true,
                discloses_file_contents: false,
                status,
                reason_code: reason_code.to_string(),
                recovery_hint: None,
                snapshot,
                target,
                applicability,
                coverage,
                pagination,
                links: page_links,
                response_digest: String::new(),
            };
            proj.response_digest = compute_projection_digest(&proj);
            Ok(proj)
        }
    }
}

struct CollectedProvenance {
    commit_sha: String,
    tree_sha: String,
    path: String,
    blob_oid: String,
    content_sha256: String,
    content_byte_length: usize,
    commits_scanned: usize,
    scan_truncated: bool,
    distinct_authors: Vec<String>,
    multi_actor_file: bool,
    revert_commits_observed: usize,
    historical_governance_present: bool,
    historical_checkpoint_count: usize,
    historical_proof_receipt_present: bool,
    historical_proof_passed: Option<bool>,
    revision_policy_sha256: Option<String>,
    current_policy_sha256: Option<String>,
    missing_notes: Vec<String>,
    links: Vec<SourceProvenanceLink>,
}

enum InnerOutcome {
    Immediate {
        status: SourceProvenanceStatus,
        reason_code: &'static str,
        recovery_hint: String,
        missing_note: String,
    },
    Collected(Box<CollectedProvenance>),
}

fn collect_source_provenance_inner(
    repo_root: &Path,
    data_root: &Path,
    query: &SourceProvenanceQuery,
    _limit: usize,
    max_commits: usize,
) -> InnerOutcome {
    // 1. Validate immutable commit selector fail-closed.
    let commit_sha = query.commit.trim().to_string();
    if !is_valid_full_commit_oid(&commit_sha) {
        return InnerOutcome::Immediate {
            status: SourceProvenanceStatus::Denied,
            reason_code: "SOURCE_PROVENANCE_IMMUTABLE_COMMIT_REQUIRED",
            recovery_hint: "Provide a full 40-char or 64-char lowercase hex commit OID (partial SHAs, branches, and HEAD are rejected)."
                .into(),
            missing_note: "Commit selector was not a full immutable Git commit OID.".into(),
        };
    }

    // 2. Validate exact repo-relative path fail-closed.
    let exact_path = match validate_exact_source_path(&query.path) {
        Ok(p) => p,
        Err((code, msg)) => {
            return InnerOutcome::Immediate {
                status: SourceProvenanceStatus::Denied,
                reason_code: code,
                recovery_hint:
                    "Pass an exact repo-relative path without traversal or Git pathspec magic."
                        .into(),
                missing_note: msg,
            };
        }
    };

    // 3. Validate optional line range.
    if let (Some(start), Some(end)) = (query.line_start, query.line_end)
        && (start == 0 || end < start)
    {
        return InnerOutcome::Immediate {
            status: SourceProvenanceStatus::Denied,
            reason_code: "SOURCE_PROVENANCE_INVALID_LINE_RANGE",
            recovery_hint: "Line range must satisfy 1 <= line_start <= line_end.".into(),
            missing_note: format!("Invalid requested line range {start}..={end}."),
        };
    }
    if query.line_start == Some(0) || query.line_end == Some(0) {
        return InnerOutcome::Immediate {
            status: SourceProvenanceStatus::Denied,
            reason_code: "SOURCE_PROVENANCE_INVALID_LINE_RANGE",
            recovery_hint: "Line numbers are 1-based.".into(),
            missing_note: "Requested line number 0 is invalid.".into(),
        };
    }

    // 4. Verify commit exists locally and is a commit object.
    let obj_type = run_git_stdout_trimmed(repo_root, &["cat-file", "-t", &commit_sha]);
    if obj_type.as_deref() != Some("commit") {
        return InnerOutcome::Immediate {
            status: SourceProvenanceStatus::Unavailable,
            reason_code: "SOURCE_PROVENANCE_REVISION_UNAVAILABLE",
            recovery_hint:
                "Ensure the requested immutable commit is present in the local Git object store."
                    .into(),
            missing_note: format!(
                "Commit {commit_sha} is unavailable in the local Git repository."
            ),
        };
    }

    let tree_spec = format!("{commit_sha}^{{tree}}");
    let Some(tree_sha) = run_git_stdout_trimmed(repo_root, &["rev-parse", "--verify", &tree_spec])
    else {
        return InnerOutcome::Immediate {
            status: SourceProvenanceStatus::Unavailable,
            reason_code: "SOURCE_PROVENANCE_REVISION_UNAVAILABLE",
            recovery_hint: "Commit tree object is missing from the local Git store.".into(),
            missing_note: format!("Tree for commit {commit_sha} could not be resolved."),
        };
    };

    // 5. Resolve exact `<commit>:<path>` blob identity without ever exposing contents.
    let blob_spec = format!("{commit_sha}:{exact_path}");
    let Some(blob_oid) = run_git_stdout_trimmed(repo_root, &["rev-parse", "--verify", &blob_spec])
    else {
        return InnerOutcome::Immediate {
            status: SourceProvenanceStatus::Unavailable,
            reason_code: "SOURCE_PROVENANCE_PATH_ABSENT_AT_REVISION",
            recovery_hint: "Verify the file existed at that exact path in the requested revision."
                .into(),
            missing_note: format!("Path '{exact_path}' does not exist at commit {commit_sha}."),
        };
    };
    let blob_type = run_git_stdout_trimmed(repo_root, &["cat-file", "-t", &blob_oid]);
    if blob_type.as_deref() != Some("blob") {
        return InnerOutcome::Immediate {
            status: SourceProvenanceStatus::Denied,
            reason_code: "SOURCE_PROVENANCE_NON_FILE_TARGET",
            recovery_hint:
                "Source provenance requires a regular file blob path, not a tree/directory.".into(),
            missing_note: format!(
                "Target '{exact_path}' at {commit_sha} is not a regular file blob."
            ),
        };
    }

    let Some(blob_bytes) = run_git_readonly(repo_root, &["cat-file", "blob", &blob_oid]) else {
        return InnerOutcome::Immediate {
            status: SourceProvenanceStatus::Unavailable,
            reason_code: "SOURCE_PROVENANCE_BLOB_UNAVAILABLE",
            recovery_hint: "Blob content is unavailable in the local Git object store.".into(),
            missing_note: format!("Blob {blob_oid} could not be read."),
        };
    };
    let content_byte_length = blob_bytes.len();
    let content_sha256 = sha256_hex(&blob_bytes);

    if let Some(expected_digest) = query.content_sha256.as_deref() {
        if !is_valid_sha256_prefixed(expected_digest) {
            return InnerOutcome::Immediate {
                status: SourceProvenanceStatus::Denied,
                reason_code: "SOURCE_PROVENANCE_INVALID_CONTENT_DIGEST",
                recovery_hint: "Pass content_sha256 formatted as 'sha256:<64-lowercase-hex>'."
                    .into(),
                missing_note: "Malformed content_sha256 selector.".into(),
            };
        }
        if expected_digest.trim() != content_sha256 {
            return InnerOutcome::Immediate {
                status: SourceProvenanceStatus::Denied,
                reason_code: "SOURCE_PROVENANCE_CONTENT_DIGEST_MISMATCH",
                recovery_hint:
                    "Caller-asserted content_sha256 did not match the exact blob at <commit>:<path>."
                        .into(),
                missing_note: format!(
                    "Expected content digest {} did not match actual blob digest {}.",
                    expected_digest.trim(),
                    content_sha256
                ),
            };
        }
    }

    // 6. Bounded, strictly `--no-renames` history walk anchored at `<commit>` for `<exact_path>`.
    //    Request `max_commits + 1` to detect truncation without unbounded scanning.
    let probe_limit_arg = format!("--max-count={}", max_commits + 1);
    let log_bytes = run_git_readonly(
        repo_root,
        &[
            "log",
            "--no-renames",
            &probe_limit_arg,
            "--format=%H%x1f%an <%ae>%x1f%cn <%ce>%x1f%s%x1f%b%x1e",
            &commit_sha,
            "--",
            &exact_path,
        ],
    )
    .unwrap_or_default();
    let log_str = String::from_utf8_lossy(&log_bytes);
    let mut raw_records: Vec<&str> = log_str
        .split('\x1e')
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .collect();
    let scan_truncated = raw_records.len() > max_commits;
    if scan_truncated {
        raw_records.truncate(max_commits);
    }

    let mut links: Vec<SourceProvenanceLink> = Vec::new();
    let mut distinct_authors_set: BTreeSet<String> = BTreeSet::new();
    let mut revert_commits_observed = 0usize;
    let mut explicit_task_ids: BTreeSet<String> = BTreeSet::new();
    let mut explicit_checkpoint_ids: BTreeSet<String> = BTreeSet::new();
    let mut missing_notes: Vec<String> = Vec::new();

    for (depth, rec) in raw_records.iter().enumerate() {
        let mut fields = rec.splitn(5, '\x1f');
        let c_sha = fields.next().unwrap_or("").trim().to_string();
        if c_sha.is_empty() {
            continue;
        }
        let author = fields.next().unwrap_or("").trim().to_string();
        let committer = fields.next().unwrap_or("").trim().to_string();
        let subject = redact_provenance_text(repo_root, fields.next().unwrap_or("").trim(), 200).0;
        let body = fields.next().unwrap_or("");

        if !author.is_empty() {
            distinct_authors_set.insert(author.clone());
        }
        let is_revert = subject.starts_with("Revert \"") || body.contains("This reverts commit ");
        if is_revert {
            revert_commits_observed += 1;
        }

        // Read historical `.decapod/governance.json` at THIS commit `c_sha` (never live HEAD).
        let gov_at_c = read_historical_governance_at_commit(repo_root, &c_sha);
        let first_parent = first_parent_at_commit(repo_root, &c_sha);
        let gov_blob_at_c = read_git_blob_oid_at_commit(repo_root, &c_sha, GOVERNANCE_PATH);
        let gov_blob_at_parent = first_parent
            .as_deref()
            .and_then(|p| read_git_blob_oid_at_commit(repo_root, p, GOVERNANCE_PATH));
        let gov_unchanged_from_parent = first_parent.is_some()
            && gov_blob_at_c.is_some()
            && gov_blob_at_c == gov_blob_at_parent;

        // Parse explicit `Decapod-Checkpoint:` trailers on this commit (structured JSON or legacy ID).
        let parsed_trailers =
            crate::core::governance_document::checkpoint_history::parse_commit_checkpoint_trailers(
                body,
            );
        let valid_commit_trailers: Vec<_> = parsed_trailers
            .iter()
            .filter(|t| {
                if t.structured {
                    match (&t.parent, &first_parent) {
                        (Some(tp), Some(fp)) => tp == fp,
                        _ => false,
                    }
                } else {
                    true
                }
            })
            .collect();
        let inherited_unchanged_without_trailer =
            gov_unchanged_from_parent && valid_commit_trailers.is_empty();

        if inherited_unchanged_without_trailer {
            missing_notes.push(format!(
                "Commit {c_sha} inherited unchanged .decapod/governance.json from parent without a new Decapod-Checkpoint trailer; prior executor, custody, task, and checkpoint records remain scoped to their own commit."
            ));
        }

        // Extract executor and custody ONLY when this commit is not an un-checkpointed
        // inherited unchanged governance document. Never infer from Git author/committer.
        let (executor_at_c, custody_at_c) = if inherited_unchanged_without_trailer {
            (None, None)
        } else {
            match gov_at_c.as_ref() {
                Some(HistoricalGovernanceAtCommit::Canonical { doc, .. }) => {
                    let traj = crate::core::governance_document::expand_historical_section(
                        doc,
                        "trajectory",
                    )
                    .ok()
                    .flatten();
                    let exec = traj
                        .as_ref()
                        .and_then(|t| {
                            t.get("agent_id")
                                .or_else(|| t.get("actor"))
                                .or_else(|| t.pointer("/custody/agent_id"))
                        })
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .map(str::to_string);
                    let cust = traj
                        .as_ref()
                        .and_then(|t| {
                            t.pointer("/custody/custody_holder")
                                .or_else(|| t.pointer("/custody/owner"))
                                .or_else(|| t.get("custody_holder"))
                        })
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .map(str::to_string);
                    (exec, cust)
                }
                Some(HistoricalGovernanceAtCommit::Legacy(g)) => {
                    let exec = g
                        .pointer("/change/agent_id")
                        .or_else(|| g.pointer("/change/actor"))
                        .and_then(|v| v.as_str())
                        .map(str::to_string);
                    let cust = g
                        .pointer("/change/custody_holder")
                        .or_else(|| g.pointer("/change/owner"))
                        .or_else(|| g.pointer("/change/assigned_to"))
                        .and_then(|v| v.as_str())
                        .map(str::to_string);
                    (exec, cust)
                }
                None => (None, None),
            }
        };

        let roles = ActorRoleAttribution {
            author: (!author.is_empty()).then_some(author),
            committer: (!committer.is_empty()).then_some(committer),
            executor: executor_at_c,
            custody_holder: custody_at_c,
        };

        links.push(SourceProvenanceLink {
            link_id: format!("contrib:{c_sha}"),
            link_class: ProvenanceLinkClass::Explicit,
            relationship_kind: if is_revert {
                "revert".to_string()
            } else {
                "contribution".to_string()
            },
            target_id: c_sha.clone(),
            basis: format!(
                "Exact --no-renames Git commit touching '{exact_path}' in history of {commit_sha}"
            ),
            observation_scope: "immutable_git_commit".to_string(),
            granularity: "file_level_only".to_string(),
            commit_sha: Some(c_sha.clone()),
            commit_depth_from_target: depth,
            roles: roles.clone(),
            is_revert,
            summary: subject.clone(),
        });

        // Do not attribute parent's task/run/checkpoint to a child commit that merely inherited
        // an unchanged `.decapod/governance.json` without a valid new `Decapod-Checkpoint:` trailer.
        if !inherited_unchanged_without_trailer {
            match gov_at_c.as_ref() {
                Some(HistoricalGovernanceAtCommit::Canonical { doc, .. }) => {
                    // Emit structured commit-trailer checkpoints bound directly to this commit.
                    for trailer in &valid_commit_trailers {
                        if trailer.structured
                            && !doc
                                .checkpoints
                                .iter()
                                .any(|cp| cp.id == trailer.checkpoint_id)
                        {
                            explicit_checkpoint_ids.insert(trailer.checkpoint_id.clone());
                            links.push(SourceProvenanceLink {
                                link_id: format!("checkpoint:{}:{c_sha}", trailer.checkpoint_id),
                                link_class: ProvenanceLinkClass::Explicit,
                                relationship_kind: "checkpoint".to_string(),
                                target_id: trailer.checkpoint_id.clone(),
                                basis: format!(
                                    "Commit {c_sha} touching '{exact_path}' carries structured Decapod-Checkpoint trailer bound to parent {}",
                                    trailer.parent.as_deref().unwrap_or("unknown")
                                ),
                                observation_scope: "immutable_git_commit_trailer".to_string(),
                                granularity: "file_level_only".to_string(),
                                commit_sha: Some(c_sha.clone()),
                                commit_depth_from_target: depth,
                                roles: roles.clone(),
                                is_revert: false,
                                summary: redact_provenance_text(
                                    repo_root,
                                    trailer
                                        .summary
                                        .as_deref()
                                        .unwrap_or("Commit trailer governance checkpoint"),
                                    180,
                                )
                                .0,
                            });
                        }
                    }

                    // Expand canonical trajectory for run_id, task_id, and modified_files.
                    match crate::core::governance_document::expand_historical_section(
                        doc,
                        "trajectory",
                    ) {
                        Ok(Some(traj)) => {
                            let modified_files: Vec<&str> = traj
                                .get("modified_files")
                                .and_then(Value::as_array)
                                .map(|arr| arr.iter().filter_map(Value::as_str).collect())
                                .unwrap_or_default();
                            let traj_modifies_path = modified_files.contains(&exact_path.as_str());
                            let link_class = if traj_modifies_path {
                                ProvenanceLinkClass::Explicit
                            } else {
                                ProvenanceLinkClass::Candidate
                            };
                            if let Some(run_id) = traj
                                .get("run_id")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                            {
                                links.push(SourceProvenanceLink {
                                    link_id: format!("run:{run_id}:{c_sha}"),
                                    link_class,
                                    relationship_kind: "run".to_string(),
                                    target_id: run_id.to_string(),
                                    basis: if traj_modifies_path {
                                        format!(
                                            "Canonical trajectory run {run_id} in {c_sha}:.decapod/governance.json records '{exact_path}' in modified_files"
                                        )
                                    } else {
                                        format!(
                                            "Canonical trajectory run {run_id} co-located in {c_sha}:.decapod/governance.json without '{exact_path}' in modified_files (candidate only)"
                                        )
                                    },
                                    observation_scope: "historical_governance_json".to_string(),
                                    granularity: if traj_modifies_path {
                                        "file_level_only".to_string()
                                    } else {
                                        "commit_level_only".to_string()
                                    },
                                    commit_sha: Some(c_sha.clone()),
                                    commit_depth_from_target: depth,
                                    roles: roles.clone(),
                                    is_revert: false,
                                    summary: redact_provenance_text(
                                        repo_root,
                                        traj.get("derived_intent")
                                            .or_else(|| traj.get("original_intent"))
                                            .and_then(Value::as_str)
                                            .unwrap_or("Recorded canonical trajectory run"),
                                        160,
                                    )
                                    .0,
                                });
                            }
                            if let Some(tid) = traj
                                .get("task_id")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                            {
                                if traj_modifies_path {
                                    explicit_task_ids.insert(tid.to_string());
                                }
                                links.push(SourceProvenanceLink {
                                    link_id: format!("task:{tid}:{c_sha}"),
                                    link_class,
                                    relationship_kind: "task".to_string(),
                                    target_id: tid.to_string(),
                                    basis: if traj_modifies_path {
                                        format!(
                                            "Canonical trajectory task_id {tid} in {c_sha}:.decapod/governance.json modifies '{exact_path}'"
                                        )
                                    } else {
                                        format!(
                                            "Canonical trajectory task_id {tid} co-located in {c_sha}:.decapod/governance.json (candidate only)"
                                        )
                                    },
                                    observation_scope: "historical_governance_json".to_string(),
                                    granularity: "commit_level_only".to_string(),
                                    commit_sha: Some(c_sha.clone()),
                                    commit_depth_from_target: depth,
                                    roles: roles.clone(),
                                    is_revert: false,
                                    summary: redact_provenance_text(
                                        repo_root,
                                        doc.sections
                                            .get("plan")
                                            .and_then(|p| p.get("title"))
                                            .and_then(Value::as_str)
                                            .unwrap_or("Recorded canonical governance task"),
                                        160,
                                    )
                                    .0,
                                });
                            }
                        }
                        Ok(None) => {}
                        Err(err) => {
                            missing_notes.push(format!(
                                "Canonical trajectory expansion failed at {c_sha}: {err}"
                            ));
                        }
                    }

                    // Canonical checkpoints bound via trailer or explicit proof_refs on this commit.
                    for cp in &doc.checkpoints {
                        let cp_id = cp.id.trim();
                        if cp_id.is_empty() {
                            continue;
                        }
                        let trailer_matches = valid_commit_trailers
                            .iter()
                            .any(|t| t.checkpoint_id == cp_id);
                        let path_in_proof_refs = cp.proof_refs.iter().any(|r| r == &exact_path);
                        if trailer_matches || (!gov_unchanged_from_parent && path_in_proof_refs) {
                            explicit_checkpoint_ids.insert(cp_id.to_string());
                            let basis = match (trailer_matches, path_in_proof_refs) {
                                (true, true) => format!(
                                    "Commit {c_sha} carries trailer Decapod-Checkpoint: {cp_id} and checkpoint proof_refs explicitly lists '{exact_path}'"
                                ),
                                (true, false) => format!(
                                    "Commit {c_sha} touching '{exact_path}' carries trailer Decapod-Checkpoint: {cp_id}"
                                ),
                                (false, true) => format!(
                                    "Checkpoint {cp_id} in {c_sha}:.decapod/governance.json explicitly cites '{exact_path}' in proof_refs"
                                ),
                                (false, false) => unreachable!(),
                            };
                            links.push(SourceProvenanceLink {
                                link_id: format!("checkpoint:{cp_id}:{c_sha}"),
                                link_class: ProvenanceLinkClass::Explicit,
                                relationship_kind: "checkpoint".to_string(),
                                target_id: cp_id.to_string(),
                                basis,
                                observation_scope: "historical_governance_json".to_string(),
                                granularity: "file_level_only".to_string(),
                                commit_sha: Some(c_sha.clone()),
                                commit_depth_from_target: depth,
                                roles: roles.clone(),
                                is_revert: false,
                                summary: redact_provenance_text(
                                    repo_root,
                                    if cp.summary.is_empty() {
                                        "Recorded governance checkpoint"
                                    } else {
                                        cp.summary.as_str()
                                    },
                                    180,
                                )
                                .0,
                            });
                        }
                    }
                }
                Some(HistoricalGovernanceAtCommit::Legacy(gov)) => {
                    if let Some(tid) = gov.pointer("/change/task_id").and_then(|v| v.as_str())
                        && !tid.trim().is_empty()
                    {
                        explicit_task_ids.insert(tid.trim().to_string());
                        links.push(SourceProvenanceLink {
                            link_id: format!("task:{}:{c_sha}", tid.trim()),
                            link_class: ProvenanceLinkClass::Explicit,
                            relationship_kind: "task".to_string(),
                            target_id: tid.trim().to_string(),
                            basis: format!(
                                "Legacy change.task_id recorded in .decapod/governance.json at commit {c_sha} touching '{exact_path}'"
                            ),
                            observation_scope: "historical_governance_json_legacy".to_string(),
                            granularity: "commit_level_only".to_string(),
                            commit_sha: Some(c_sha.clone()),
                            commit_depth_from_target: depth,
                            roles: roles.clone(),
                            is_revert: false,
                            summary: redact_provenance_text(
                                repo_root,
                                gov.pointer("/change/title")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("Recorded task change"),
                                160,
                            )
                            .0,
                        });
                    }

                    if let Some(checkpoints) = gov.get("checkpoints").and_then(|v| v.as_array()) {
                        for cp in checkpoints {
                            let cp_id = cp.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
                            if cp_id.is_empty() {
                                continue;
                            }
                            let trailer_matches = valid_commit_trailers
                                .iter()
                                .any(|t| t.checkpoint_id == cp_id);
                            let proof_refs: Vec<&str> = cp
                                .get("proof_refs")
                                .and_then(|v| v.as_array())
                                .map(|arr| arr.iter().filter_map(|v| v.as_str()).collect())
                                .unwrap_or_default();
                            let path_in_proof_refs = proof_refs.contains(&exact_path.as_str());

                            if trailer_matches || (!gov_unchanged_from_parent && path_in_proof_refs)
                            {
                                explicit_checkpoint_ids.insert(cp_id.to_string());
                                let basis = match (trailer_matches, path_in_proof_refs) {
                                    (true, true) => format!(
                                        "Commit {c_sha} carries trailer Decapod-Checkpoint: {cp_id} and checkpoint proof_refs explicitly lists '{exact_path}'"
                                    ),
                                    (true, false) => format!(
                                        "Commit {c_sha} touching '{exact_path}' carries trailer Decapod-Checkpoint: {cp_id}"
                                    ),
                                    (false, true) => format!(
                                        "Checkpoint {cp_id} in {c_sha}:.decapod/governance.json explicitly cites '{exact_path}' in proof_refs"
                                    ),
                                    (false, false) => unreachable!(),
                                };
                                links.push(SourceProvenanceLink {
                                    link_id: format!("checkpoint:{cp_id}:{c_sha}"),
                                    link_class: ProvenanceLinkClass::Explicit,
                                    relationship_kind: "checkpoint".to_string(),
                                    target_id: cp_id.to_string(),
                                    basis,
                                    observation_scope: "historical_governance_json_legacy"
                                        .to_string(),
                                    granularity: "file_level_only".to_string(),
                                    commit_sha: Some(c_sha.clone()),
                                    commit_depth_from_target: depth,
                                    roles: roles.clone(),
                                    is_revert: false,
                                    summary: redact_provenance_text(
                                        repo_root,
                                        cp.get("summary")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or("Recorded governance checkpoint"),
                                        180,
                                    )
                                    .0,
                                });
                            }
                        }
                    }
                }
                None => {}
            }
        }
    }

    // 7. Inspect `.decapod/governance.json` strictly at target `<commit_sha>` for intents,
    //    claims, and historical proof receipts.
    let gov_at_target = read_historical_governance_at_commit(repo_root, &commit_sha);
    let target_first_parent = first_parent_at_commit(repo_root, &commit_sha);
    let target_gov_blob = read_git_blob_oid_at_commit(repo_root, &commit_sha, GOVERNANCE_PATH);
    let target_parent_gov_blob = target_first_parent
        .as_deref()
        .and_then(|p| read_git_blob_oid_at_commit(repo_root, p, GOVERNANCE_PATH));
    let target_body = run_git_stdout_trimmed(
        repo_root,
        &[
            "show",
            "-s",
            "--no-show-signature",
            "--format=%B",
            &commit_sha,
        ],
    )
    .unwrap_or_default();
    let target_trailers =
        crate::core::governance_document::checkpoint_history::parse_commit_checkpoint_trailers(
            &target_body,
        );
    let target_inherited_unchanged_without_trailer = target_first_parent.is_some()
        && target_gov_blob.is_some()
        && target_gov_blob == target_parent_gov_blob
        && target_trailers.is_empty();

    let historical_governance_present = gov_at_target.is_some();
    let mut historical_checkpoint_count = 0usize;
    let mut historical_proof_receipt_present = false;
    let mut historical_proof_passed: Option<bool> = None;

    match gov_at_target.as_ref() {
        Some(HistoricalGovernanceAtCommit::Canonical { doc, .. }) => {
            historical_checkpoint_count = doc.checkpoints.len();

            let target_roles = ActorRoleAttribution {
                author: None,
                committer: None,
                executor: None,
                custody_holder: None,
            };

            let expanded_traj =
                crate::core::governance_document::expand_historical_section(doc, "trajectory")
                    .ok()
                    .flatten();
            let traj_intent_id = expanded_traj
                .as_ref()
                .and_then(|t| t.get("intent_id"))
                .and_then(Value::as_str);
            let traj_modifies_path = expanded_traj
                .as_ref()
                .and_then(|t| t.get("modified_files"))
                .and_then(Value::as_array)
                .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some(exact_path.as_str())));

            // Enumerate canonical keyed intents in deterministic sorted key order.
            for (intent_id, intent) in &doc.intents {
                let text = intent
                    .get("refined_intent")
                    .or_else(|| intent.get("raw_intent"))
                    .or_else(|| intent.get("statement"))
                    .or_else(|| intent.get("intent"))
                    .or_else(|| intent.get("summary"))
                    .and_then(Value::as_str)
                    .unwrap_or("Recorded canonical intent");
                let bound_via_traj =
                    traj_modifies_path && traj_intent_id == Some(intent_id.as_str());
                let explicit_path_mention = text.contains(&exact_path) || bound_via_traj;
                let link_class =
                    if explicit_path_mention && !target_inherited_unchanged_without_trailer {
                        ProvenanceLinkClass::Explicit
                    } else {
                        ProvenanceLinkClass::Candidate
                    };
                links.push(SourceProvenanceLink {
                    link_id: format!("intent:{intent_id}:{commit_sha}"),
                    link_class,
                    relationship_kind: "intent".to_string(),
                    target_id: intent_id.clone(),
                    basis: if link_class == ProvenanceLinkClass::Explicit {
                        format!(
                            "Canonical intent '{intent_id}' in {commit_sha}:.decapod/governance.json is bound to '{exact_path}'"
                        )
                    } else {
                        format!(
                            "Canonical intent '{intent_id}' present in {commit_sha}:.decapod/governance.json (candidate only)"
                        )
                    },
                    observation_scope: "historical_governance_json".to_string(),
                    granularity: "commit_level_only".to_string(),
                    commit_sha: Some(commit_sha.clone()),
                    commit_depth_from_target: 0,
                    roles: target_roles.clone(),
                    is_revert: false,
                    summary: redact_provenance_text(repo_root, text, 180).0,
                });
            }

            // Enumerate canonical keyed claims in deterministic sorted key order.
            for (claim_id, claim) in &doc.claims {
                let explicit = claim.proof_refs.iter().any(|r| r == &exact_path)
                    && !target_inherited_unchanged_without_trailer;
                links.push(SourceProvenanceLink {
                    link_id: format!("claim:{claim_id}:{commit_sha}"),
                    link_class: if explicit {
                        ProvenanceLinkClass::Explicit
                    } else {
                        ProvenanceLinkClass::Candidate
                    },
                    relationship_kind: "claim".to_string(),
                    target_id: claim_id.clone(),
                    basis: if explicit {
                        format!(
                            "Canonical claim '{claim_id}' in {commit_sha}:.decapod/governance.json explicitly lists '{exact_path}' in proof_refs"
                        )
                    } else {
                        format!(
                            "Canonical claim '{claim_id}' co-located in {commit_sha}:.decapod/governance.json without explicit '{exact_path}' proof_ref (candidate only)"
                        )
                    },
                    observation_scope: "historical_governance_json".to_string(),
                    granularity: "file_level_only".to_string(),
                    commit_sha: Some(commit_sha.clone()),
                    commit_depth_from_target: 0,
                    roles: target_roles.clone(),
                    is_revert: false,
                    summary: redact_provenance_text(repo_root, &claim.statement, 180).0,
                });
            }

            // Historical validation/proof evidence: expand compact epoch_ref and verify typed receipt integrity.
            match crate::core::governance_document::expand_historical_section(doc, "validation") {
                Ok(Some(val_sec)) => {
                    qualify_historical_validation_section(
                        &val_sec,
                        &commit_sha,
                        target_roles,
                        &mut historical_proof_receipt_present,
                        &mut historical_proof_passed,
                        &mut links,
                        &mut missing_notes,
                    );
                }
                Ok(None) => {}
                Err(err) => {
                    missing_notes.push(format!(
                        "Historical validation section expansion failed at {commit_sha} (e.g. missing/dangling epoch_ref): {err}"
                    ));
                }
            }
        }
        Some(HistoricalGovernanceAtCommit::Legacy(gov)) => {
            missing_notes.push(format!(
                "Historical .decapod/governance.json at {commit_sha} uses non-canonical legacy shape; canonical keyed resolution skipped."
            ));
            historical_checkpoint_count = gov
                .get("checkpoints")
                .and_then(|v| v.as_array())
                .map_or(0, Vec::len);

            let target_roles = if target_inherited_unchanged_without_trailer {
                ActorRoleAttribution {
                    author: None,
                    committer: None,
                    executor: None,
                    custody_holder: None,
                }
            } else {
                ActorRoleAttribution {
                    author: None,
                    committer: None,
                    executor: gov
                        .pointer("/change/agent_id")
                        .or_else(|| gov.pointer("/change/actor"))
                        .and_then(|v| v.as_str())
                        .map(str::to_string),
                    custody_holder: gov
                        .pointer("/change/custody_holder")
                        .or_else(|| gov.pointer("/change/assigned_to"))
                        .and_then(|v| v.as_str())
                        .map(str::to_string),
                }
            };

            if let Some(intents) = gov.get("intents").and_then(|v| v.as_array()) {
                for (idx, intent) in intents.iter().enumerate() {
                    let intent_id = intent
                        .get("id")
                        .and_then(|v| v.as_str())
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("intent-{idx}"));
                    let text = intent
                        .get("statement")
                        .or_else(|| intent.get("intent"))
                        .or_else(|| intent.get("summary"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("Recorded intent");
                    let explicit_path_mention =
                        text.contains(&exact_path) && !target_inherited_unchanged_without_trailer;
                    links.push(SourceProvenanceLink {
                        link_id: format!("intent:{intent_id}:{commit_sha}"),
                        link_class: if explicit_path_mention {
                            ProvenanceLinkClass::Explicit
                        } else {
                            ProvenanceLinkClass::Candidate
                        },
                        relationship_kind: "intent".to_string(),
                        target_id: intent_id,
                        basis: if explicit_path_mention {
                            format!(
                                "Legacy intent in {commit_sha}:.decapod/governance.json explicitly names '{exact_path}'"
                            )
                        } else {
                            format!(
                                "Branch-level intent present in {commit_sha}:.decapod/governance.json (candidate only; does not explicitly name '{exact_path}')"
                            )
                        },
                        observation_scope: "historical_governance_json_legacy".to_string(),
                        granularity: "commit_level_only".to_string(),
                        commit_sha: Some(commit_sha.clone()),
                        commit_depth_from_target: 0,
                        roles: target_roles.clone(),
                        is_revert: false,
                        summary: redact_provenance_text(repo_root, text, 180).0,
                    });
                }
            }

            let claims_arr = gov
                .pointer("/sections/claims/items")
                .or_else(|| gov.pointer("/sections/claims"))
                .or_else(|| gov.get("claims"))
                .and_then(|v| v.as_array());
            if let Some(claims) = claims_arr {
                for (idx, claim) in claims.iter().enumerate() {
                    let claim_id = claim
                        .get("id")
                        .and_then(|v| v.as_str())
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("claim-{idx}"));
                    let proof_refs: Vec<&str> = claim
                        .get("proof_refs")
                        .and_then(|v| v.as_array())
                        .map(|arr| arr.iter().filter_map(|v| v.as_str()).collect())
                        .unwrap_or_default();
                    let explicit = proof_refs.contains(&exact_path.as_str())
                        && !target_inherited_unchanged_without_trailer;
                    let statement = claim
                        .get("statement")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Recorded falsifiable claim");
                    links.push(SourceProvenanceLink {
                        link_id: format!("claim:{claim_id}:{commit_sha}"),
                        link_class: if explicit {
                            ProvenanceLinkClass::Explicit
                        } else {
                            ProvenanceLinkClass::Candidate
                        },
                        relationship_kind: "claim".to_string(),
                        target_id: claim_id,
                        basis: if explicit {
                            format!(
                                "Legacy claim in {commit_sha}:.decapod/governance.json explicitly lists '{exact_path}' in proof_refs"
                            )
                        } else {
                            format!(
                                "Legacy claim co-located in {commit_sha}:.decapod/governance.json without explicit '{exact_path}' proof_ref (candidate only)"
                            )
                        },
                        observation_scope: "historical_governance_json_legacy".to_string(),
                        granularity: "file_level_only".to_string(),
                        commit_sha: Some(commit_sha.clone()),
                        commit_depth_from_target: 0,
                        roles: target_roles.clone(),
                        is_revert: false,
                        summary: redact_provenance_text(repo_root, statement, 180).0,
                    });
                }
            }

            if let Some(val_sec) = gov.pointer("/sections/validation") {
                qualify_historical_validation_section(
                    val_sec,
                    &commit_sha,
                    target_roles,
                    &mut historical_proof_receipt_present,
                    &mut historical_proof_passed,
                    &mut links,
                    &mut missing_notes,
                );
            }
        }
        None => {
            missing_notes.push(format!(
                "No .decapod/governance.json recorded at commit {commit_sha}."
            ));
        }
    }

    // 8. Strictly read-only SQLite decision & custody lookup (Local backend only; zero SQLite in Cloud mode).
    if !is_cloud_backend(repo_root) {
        if let Ok(Some(conn)) = open_sqlite_readonly(data_root) {
            // Query decisions that explicitly reference the exact path, target commit,
            // or an explicit task/checkpoint ID linked to `<commit_sha>`.
            if let Ok(mut stmt) = conn.prepare(
                "SELECT id, question_text, chosen_label, COALESCE(rationale, ''), COALESCE(user_note, ''), COALESCE(actor, ''), created_at \
                 FROM decisions ORDER BY created_at ASC, id ASC LIMIT ?1",
            ) {
                let rows = stmt
                    .query_map(crate::core::db::params![MAX_DECISIONS_SCANNED as i64], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, String>(4)?,
                            r.get::<_, String>(5)?,
                            r.get::<_, String>(6)?,
                        ))
                    })
                    .ok();
                if let Some(iter) = rows {
                    for row in iter.flatten() {
                        let (id, question, chosen, rationale, note, actor, _created_at) = row;
                        let haystack = format!("{question}\n{chosen}\n{rationale}\n{note}");
                        let matches_commit = haystack.contains(&commit_sha);
                        let matches_path = haystack.contains(&exact_path);
                        let matched_task = explicit_task_ids
                            .iter()
                            .find(|tid| haystack.contains(tid.as_str()));
                        let matched_cp = explicit_checkpoint_ids
                            .iter()
                            .find(|cid| haystack.contains(cid.as_str()));

                        if matches_commit || matches_path || matched_task.is_some() || matched_cp.is_some() {
                            let (link_class, basis) = if matches_commit && matches_path {
                                (
                                    ProvenanceLinkClass::Explicit,
                                    format!(
                                        "Recorded decision {id} explicitly cites both commit {commit_sha} and path '{exact_path}'"
                                    ),
                                )
                            } else if let Some(cid) = matched_cp {
                                (
                                    ProvenanceLinkClass::Explicit,
                                    format!(
                                        "Recorded decision {id} explicitly references checkpoint {cid} from commit history of '{exact_path}'"
                                    ),
                                )
                            } else if let Some(tid) = matched_task {
                                (
                                    ProvenanceLinkClass::Explicit,
                                    format!(
                                        "Recorded decision {id} explicitly references task {tid} linked to '{exact_path}' at {commit_sha}"
                                    ),
                                )
                            } else {
                                // Path-only mention in a decision without commit/task/checkpoint binding
                                // is surfaced strictly as an unverified candidate so reused paths cannot
                                // falsely confer attribution!
                                (
                                    ProvenanceLinkClass::Candidate,
                                    format!(
                                        "Recorded decision {id} mentions path '{exact_path}' without commit/task/checkpoint binding (candidate only; path reuse may apply)"
                                    ),
                                )
                            };

                            links.push(SourceProvenanceLink {
                                link_id: format!("decision:{id}"),
                                link_class,
                                relationship_kind: "decision".to_string(),
                                target_id: id,
                                basis,
                                observation_scope: "local_sqlite_readonly".to_string(),
                                granularity: "task_level_only".to_string(),
                                commit_sha: if matches_commit {
                                    Some(commit_sha.clone())
                                } else {
                                    None
                                },
                                commit_depth_from_target: 0,
                                roles: ActorRoleAttribution {
                                    author: (!actor.is_empty()).then_some(actor),
                                    committer: None,
                                    executor: None,
                                    custody_holder: None,
                                },
                                is_revert: false,
                                summary: redact_provenance_text(
                                    repo_root,
                                    &format!("{question} => {chosen}"),
                                    180,
                                )
                                .0,
                            });
                        }
                    }
                }
            }
        }
    } else {
        missing_notes.push(
            "Cloud backend configured: local SQLite decision/task lookup skipped to preserve zero-SQLite Cloud isolation."
                .to_string(),
        );
    }

    // 9. Deterministic sort order: depth -> link_class (explicit before candidate) -> kind -> target_id -> link_id.
    links.sort_by(|a, b| {
        a.commit_depth_from_target
            .cmp(&b.commit_depth_from_target)
            .then_with(|| a.link_class.cmp(&b.link_class))
            .then_with(|| a.relationship_kind.cmp(&b.relationship_kind))
            .then_with(|| a.target_id.cmp(&b.target_id))
            .then_with(|| a.link_id.cmp(&b.link_id))
    });

    // 10. Policy digest comparison between requested `<commit_sha>` and live `HEAD`.
    let revision_policy_sha256 =
        read_git_blob_sha256_at_commit(repo_root, &commit_sha, ".decapod/config.toml");
    let current_policy_sha256 =
        read_git_blob_sha256_at_commit(repo_root, "HEAD", ".decapod/config.toml");

    let distinct_authors: Vec<String> = distinct_authors_set.into_iter().collect();
    let multi_actor_file = distinct_authors.len() > 1;

    InnerOutcome::Collected(Box::new(CollectedProvenance {
        commit_sha,
        tree_sha,
        path: exact_path,
        blob_oid,
        content_sha256,
        content_byte_length,
        commits_scanned: raw_records.len(),
        scan_truncated,
        distinct_authors,
        multi_actor_file,
        revert_commits_observed,
        historical_governance_present,
        historical_checkpoint_count,
        historical_proof_receipt_present,
        historical_proof_passed,
        revision_policy_sha256,
        current_policy_sha256,
        missing_notes,
        links,
    }))
}

// ============================================================================
// Offline Adopted Decision Version Reverse Trace (#2494)
//
// Starts strictly at an adopted repository decision version `(decision_id,
// decision_version)` with ZERO task IDs supplied. Strictly read-only, bounded,
// scope-isolated, and separates evaluated software `(commit, tree)` from
// governance revisions, historical passes from current applicability, and
// reassessment needs from independently observed failures.
// ============================================================================

pub const DECISION_VERSION_TRACE_SCHEMA_VERSION: &str = "decapod.observe-decision-version-trace.v1";
pub const DEFAULT_DECISION_TRACE_MAX_ROWS: usize = 256;
pub const HARD_DECISION_TRACE_MAX_ROWS: usize = 512;

fn default_decision_trace_max_rows() -> usize {
    DEFAULT_DECISION_TRACE_MAX_ROWS
}

/// Strictly read-only query starting at an adopted decision version with ZERO task IDs (#2494).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DecisionVersionTraceQuery {
    pub decision_id: String,
    pub decision_version: String,
    /// Optional scope qualifier (e.g. `"billing.eligibility"`). Prevents same-named definitions
    /// in another scope from colliding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// Optional canonical `repo_id` scope guard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_repo_id: Option<String>,
    /// Optional pinned evaluated software commit SHA (40 or 64 lowercase hex). Defaults to HEAD.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evaluated_commit_sha: Option<String>,
    /// Optional pinned evaluated software tree SHA. Defaults to `<evaluated_commit>^{tree}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evaluated_tree_sha: Option<String>,
    /// Page size (clamped `1..=HARD_SOURCE_PROVENANCE_LIMIT`).
    #[serde(default = "default_page_limit")]
    pub limit: usize,
    /// Opaque pagination cursor binding offset, `max_event_seq`, and observation watermark.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// Optional minimum event sequence expected by caller (detects out-of-order/stale replay).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_min_event_seq: Option<u64>,
    /// Bounded scan limit for verification events and obligation edges (`1..=HARD_DECISION_TRACE_MAX_ROWS`).
    #[serde(default = "default_decision_trace_max_rows")]
    pub max_rows_scanned: usize,
}

/// Resolved target adopted decision identity and active supersession state (#2494).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DecisionVersionTarget {
    pub repo_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record_id: Option<String>,
    pub decision_id: String,
    pub decision_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expiry: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issuer_principal: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority_domain: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes_decision_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by_record_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by_effective_at: Option<String>,
    /// Evaluated software coordinates kept strictly independent from governance revision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evaluated_commit_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evaluated_tree_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub governance_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub advisory_source: Option<crate::plugins::decide::AdvisorySourceRef>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum DependentWorkKind {
    BoundCheck,
    DependentObligation,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum DependentWorkDisposition {
    CurrentUnderActiveDecision,
    ReassessmentRequired,
    ObservedFailed,
    ReverifiedCurrent,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ObservedDecisionCheckOutcome {
    pub observation_id: String,
    pub decision_version: String,
    pub decision_digest: String,
    pub candidate_commit: String,
    pub candidate_tree: String,
    pub passed: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mismatch_details: Vec<String>,
    pub observation_digest: String,
    pub verdict_hash: String,
    pub evidence_ref: String,
    pub observed_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DecisionDependentItem {
    pub item_id: String,
    pub kind: DependentWorkKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof_id: Option<String>,
    pub obligation_id: String,
    pub scope: String,
    pub basis: String,
    pub bound_decision_id: String,
    pub bound_decision_version: String,
    pub bound_decision_digest: String,
    pub effective_at: String,
    pub candidate_commit: String,
    pub candidate_tree: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub governance_revision: Option<String>,
    pub historical_validity: String,
    pub historical_passed: bool,
    pub historical_evidence_ref: String,
    pub current_disposition: DependentWorkDisposition,
    pub observed_failure_recorded: bool,
    pub fabricated_test_failure: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_successor_observation: Option<ObservedDecisionCheckOutcome>,
    /// Always `false`: read-only trace never grants current validation readiness.
    pub grants_current_readiness: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DecisionVersionTraceCoverage {
    pub completeness: String,
    pub coverage_complete: bool,
    pub partial_response: bool,
    pub scan_truncated: bool,
    /// Strictly `false` unless `coverage_complete && dependents.is_empty()` on an untruncated page 0.
    /// An empty partial/incomplete page MUST NEVER establish that nothing depends on a decision.
    pub can_conclude_no_dependents: bool,
    pub cursor_or_snapshot_id: String,
    pub observation_watermark: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_max_event_seq: Option<u64>,
    pub returned: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<usize>,
    pub totals_semantics: String,
    pub has_more: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub restart_required: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub typed_diagnostics: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BoundedDiscrepancySummary {
    pub discrepancy_code: String,
    pub subject_id: String,
    pub obligation_id: String,
    pub summary: String,
    pub source_ref: String,
    pub required_action: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DecisionVersionTraceProjection {
    pub schema_version: String,
    pub projection_schema_version: String,
    pub read_only: bool,
    pub authoritative: bool,
    pub grants_current_readiness: bool,
    pub status: SourceProvenanceStatus,
    pub reason_code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_hint: Option<String>,
    pub snapshot: ObservationSnapshot,
    pub target: DecisionVersionTarget,
    pub coverage: DecisionVersionTraceCoverage,
    pub dependents: Vec<DecisionDependentItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smallest_discrepancy: Option<BoundedDiscrepancySummary>,
    pub response_digest: String,
}

fn encode_decision_trace_cursor(offset: usize, max_seq: u64, watermark: &str) -> String {
    format!("dtv1:{offset}:{max_seq}:{watermark}")
}

fn decode_decision_trace_cursor(raw: &str) -> Result<(usize, u64, String), String> {
    let trimmed = raw.trim();
    let rest = trimmed
        .strip_prefix("dtv1:")
        .ok_or_else(|| "invalid cursor prefix; expected 'dtv1:'".to_string())?;
    let mut parts = rest.splitn(3, ':');
    let off_str = parts
        .next()
        .ok_or_else(|| "missing cursor offset".to_string())?;
    let seq_str = parts
        .next()
        .ok_or_else(|| "missing cursor max_event_seq".to_string())?;
    let wm = parts
        .next()
        .ok_or_else(|| "missing cursor watermark".to_string())?;
    let offset = off_str
        .parse::<usize>()
        .map_err(|_| "invalid cursor offset".to_string())?;
    let max_seq = seq_str
        .parse::<u64>()
        .map_err(|_| "invalid cursor max_event_seq".to_string())?;
    if wm.is_empty() || wm.len() > 128 {
        return Err("invalid cursor watermark".to_string());
    }
    Ok((offset, max_seq, wm.to_string()))
}

fn ev_json_field<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    v.get(key)
        .or_else(|| v.get("payload").and_then(|p| p.get(key)))
}

fn ev_str(v: &Value, key: &str) -> String {
    ev_json_field(v, key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn ev_opt_str(v: &Value, key: &str) -> Option<String> {
    let s = ev_str(v, key);
    (!s.is_empty()).then_some(s)
}

fn ev_bool(v: &Value, key: &str) -> bool {
    ev_json_field(v, key)
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn ev_str_vec(v: &Value, key: &str) -> Vec<String> {
    ev_json_field(v, key)
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn compute_decision_trace_digest(proj: &DecisionVersionTraceProjection) -> String {
    let encoded = serde_json::to_vec(&(
        &proj.schema_version,
        &proj.status,
        &proj.reason_code,
        &proj.target,
        &proj.coverage,
        &proj.dependents,
        &proj.smallest_discrepancy,
    ))
    .unwrap_or_default();
    sha256_hex(&encoded)
}

fn build_decision_trace_error(
    snapshot: ObservationSnapshot,
    query: &DecisionVersionTraceQuery,
    status: SourceProvenanceStatus,
    reason_code: &str,
    recovery_hint: impl Into<String>,
    observed_max_event_seq: Option<u64>,
    diagnostics: Vec<String>,
) -> DecisionVersionTraceProjection {
    let repo_id = snapshot.repository.repo_id.clone();
    let snap_id = snapshot.snapshot_id.clone();
    let watermark = sha256_hex(
        format!(
            "dt_err:{}:{}:{}:{}",
            repo_id,
            query.decision_id.trim(),
            query.decision_version.trim(),
            reason_code
        )
        .as_bytes(),
    )[..16]
        .to_string();
    let completeness = match status {
        SourceProvenanceStatus::RestartRequired => "restart_required",
        SourceProvenanceStatus::Partial => "partial",
        _ => "unavailable",
    }
    .to_string();
    let target = DecisionVersionTarget {
        repo_id,
        record_id: None,
        decision_id: query.decision_id.trim().to_string(),
        decision_version: query.decision_version.trim().to_string(),
        decision_digest: None,
        scope: query.scope.clone(),
        status: None,
        effective_at: None,
        expiry: None,
        issuer_principal: None,
        authority_domain: None,
        supersedes_decision_id: None,
        superseded_by_record_id: None,
        superseded_by_version: None,
        superseded_by_digest: None,
        superseded_by_effective_at: None,
        evaluated_commit_sha: query.evaluated_commit_sha.clone(),
        evaluated_tree_sha: query.evaluated_tree_sha.clone(),
        governance_revision: None,
        advisory_source: None,
    };
    let coverage = DecisionVersionTraceCoverage {
        completeness,
        coverage_complete: false,
        partial_response: true,
        scan_truncated: false,
        can_conclude_no_dependents: false,
        cursor_or_snapshot_id: snap_id,
        observation_watermark: watermark,
        observed_max_event_seq,
        returned: 0,
        total: None,
        totals_semantics: "unknown".to_string(),
        has_more: false,
        next_cursor: None,
        restart_required: status == SourceProvenanceStatus::RestartRequired,
        typed_diagnostics: diagnostics,
    };
    let mut proj = DecisionVersionTraceProjection {
        schema_version: DECISION_VERSION_TRACE_SCHEMA_VERSION.to_string(),
        projection_schema_version: OBSERVE_SCHEMA_VERSION.to_string(),
        read_only: true,
        authoritative: false,
        grants_current_readiness: false,
        status,
        reason_code: reason_code.to_string(),
        recovery_hint: Some(recovery_hint.into()),
        snapshot,
        target,
        coverage,
        dependents: Vec::new(),
        smallest_discrepancy: None,
        response_digest: String::new(),
    };
    proj.response_digest = compute_decision_trace_digest(&proj);
    proj
}

struct CollectedDecisionTrace {
    target_record: crate::plugins::decide::AdoptedDecisionRecord,
    active_record: crate::plugins::decide::AdoptedDecisionRecord,
    evaluated_commit_sha: Option<String>,
    evaluated_tree_sha: Option<String>,
    observed_max_event_seq: Option<u64>,
    scan_truncated: bool,
    dependents: Vec<DecisionDependentItem>,
    diagnostics: Vec<String>,
}

enum DecisionTraceInner {
    Error {
        status: SourceProvenanceStatus,
        reason_code: &'static str,
        recovery_hint: String,
        observed_max_event_seq: Option<u64>,
        diagnostics: Vec<String>,
    },
    Collected(Box<CollectedDecisionTrace>),
}

/// Strictly read-only offline reverse trace starting ONLY at `(decision_id, decision_version)`
/// with zero task IDs supplied (#2494).
pub fn project_decision_version_trace(
    repo_root: &Path,
    query: &DecisionVersionTraceQuery,
) -> Result<DecisionVersionTraceProjection, DecapodError> {
    project_decision_version_trace_as_of(repo_root, query, None)
}

/// Strictly read-only offline reverse trace evaluated as of an optional RFC 3339 timestamp
/// `as_of_ts` so future-effective adoptions (`effective_at > as_of_ts`) do not prematurely
/// supersede the currently governing rule (#2494, #2725, #2737).
pub fn project_decision_version_trace_as_of(
    repo_root: &Path,
    query: &DecisionVersionTraceQuery,
    as_of_ts: Option<&str>,
) -> Result<DecisionVersionTraceProjection, DecapodError> {
    let limit = query.limit.clamp(1, HARD_SOURCE_PROVENANCE_LIMIT);
    let max_rows = query
        .max_rows_scanned
        .clamp(1, HARD_DECISION_TRACE_MAX_ROWS);

    let (snapshot, inner) = capture_observation_with(repo_root, |root, data_root| {
        Ok(collect_decision_version_trace_inner(
            root, data_root, query, max_rows, as_of_ts,
        ))
    })?;

    if let Some(expected_repo) = query.expected_repo_id.as_deref()
        && expected_repo.trim() != snapshot.repository.repo_id
    {
        return Ok(build_decision_trace_error(
            snapshot,
            query,
            SourceProvenanceStatus::Denied,
            "DECISION_TRACE_REPO_SCOPE_MISMATCH",
            "Pass the canonical repo_id matching the observed repository.",
            None,
            vec!["Caller-asserted repo_id did not match the observed repository.".to_string()],
        ));
    }

    match inner {
        DecisionTraceInner::Error {
            status,
            reason_code,
            recovery_hint,
            observed_max_event_seq,
            diagnostics,
        } => Ok(build_decision_trace_error(
            snapshot,
            query,
            status,
            reason_code,
            recovery_hint,
            observed_max_event_seq,
            diagnostics,
        )),
        DecisionTraceInner::Collected(collected) => {
            let repo_id = snapshot.repository.repo_id.clone();
            let snap_id = snapshot.snapshot_id.clone();
            let is_superseded =
                collected.active_record.record_id != collected.target_record.record_id;
            let observed_seq = collected.observed_max_event_seq.unwrap_or(0);

            // Out-of-order replay detection: caller expected a newer watermark than observed store.
            if let Some(expected_min) = query.expected_min_event_seq
                && observed_seq < expected_min
            {
                return Ok(build_decision_trace_error(
                    snapshot,
                    query,
                    SourceProvenanceStatus::RestartRequired,
                    "DECISION_TRACE_OUT_OF_ORDER_REPLAY",
                    "Observed event sequence lags expected_min_event_seq; refresh observation and restart from offset 0.",
                    collected.observed_max_event_seq,
                    vec![format!(
                        "out_of_order_replay: observed_max_event_seq={observed_seq} < expected_min_event_seq={expected_min}"
                    )],
                ));
            }

            let observation_watermark = sha256_hex(
                format!(
                    "dtwm:{}:{}:{}:{}:{}:{}:{}",
                    repo_id,
                    collected.target_record.record_id,
                    collected.active_record.record_id,
                    collected.evaluated_commit_sha.as_deref().unwrap_or("none"),
                    collected.evaluated_tree_sha.as_deref().unwrap_or("none"),
                    observed_seq,
                    collected.dependents.len()
                )
                .as_bytes(),
            )[..16]
                .to_string();

            let mut offset = 0usize;
            if let Some(raw_cursor) = query.cursor.as_deref() {
                match decode_decision_trace_cursor(raw_cursor) {
                    Ok((cursor_offset, cursor_seq, cursor_wm)) => {
                        if cursor_wm != observation_watermark || cursor_seq != observed_seq {
                            return Ok(build_decision_trace_error(
                                snapshot,
                                query,
                                SourceProvenanceStatus::RestartRequired,
                                "DECISION_TRACE_OBSERVATION_CHANGED",
                                "Repository observation changed or replayed out of order since cursor issue; restart pagination from offset 0.",
                                collected.observed_max_event_seq,
                                vec![format!(
                                    "cursor_watermark_or_seq_mismatch: cursor=({cursor_seq},{cursor_wm}) observed=({observed_seq},{observation_watermark})"
                                )],
                            ));
                        }
                        offset = cursor_offset;
                    }
                    Err(err) => {
                        return Ok(build_decision_trace_error(
                            snapshot,
                            query,
                            SourceProvenanceStatus::Denied,
                            "DECISION_TRACE_INVALID_CURSOR",
                            "Provide a valid cursor returned by a prior decision-version trace response, or omit cursor.",
                            collected.observed_max_event_seq,
                            vec![err],
                        ));
                    }
                }
            }

            let total_items = collected.dependents.len();
            let page_end = (offset + limit).min(total_items);
            let page_items = if offset < total_items {
                collected.dependents[offset..page_end].to_vec()
            } else {
                Vec::new()
            };
            let has_more = page_end < total_items;
            let next_cursor = if has_more {
                Some(encode_decision_trace_cursor(
                    page_end,
                    observed_seq,
                    &observation_watermark,
                ))
            } else {
                None
            };

            let mut diagnostics = collected.diagnostics;
            let snapshot_consistent = snapshot.consistency.consistent;
            if !snapshot_consistent {
                diagnostics.push("snapshot_inconsistent_during_read".to_string());
            }
            if collected.scan_truncated {
                diagnostics.push(format!(
                    "scan_truncated_at_max_rows={max_rows}: incomplete scan cannot establish absence of dependents"
                ));
            }
            if has_more || offset > 0 {
                diagnostics.push(format!(
                    "partial_page: offset={offset} returned={} total_observed={total_items} has_more={has_more}",
                    page_items.len()
                ));
            }

            let partial_response =
                collected.scan_truncated || has_more || offset > 0 || !snapshot_consistent;
            let coverage_complete = !partial_response && !collected.scan_truncated;
            let can_conclude_no_dependents = coverage_complete && total_items == 0;

            let (status, reason_code, completeness) = if !snapshot_consistent {
                (
                    SourceProvenanceStatus::RestartRequired,
                    "DECISION_TRACE_SNAPSHOT_INCONSISTENT",
                    "restart_required",
                )
            } else if partial_response {
                (
                    SourceProvenanceStatus::Partial,
                    "DECISION_TRACE_PARTIAL_COVERAGE",
                    "partial",
                )
            } else {
                (
                    SourceProvenanceStatus::Resolved,
                    "DECISION_TRACE_RESOLVED",
                    "complete",
                )
            };

            // Smallest actionable discrepancy + canonical source ref for bounded self-correction (#2494).
            let smallest_discrepancy = collected
                .dependents
                .iter()
                .filter(|d| {
                    matches!(
                        d.current_disposition,
                        DependentWorkDisposition::ObservedFailed
                            | DependentWorkDisposition::ReassessmentRequired
                    )
                })
                .min_by_key(|d| {
                    let sev = match d.current_disposition {
                        DependentWorkDisposition::ObservedFailed => 0u8,
                        DependentWorkDisposition::ReassessmentRequired => 1u8,
                        _ => 2u8,
                    };
                    (sev, d.kind, d.obligation_id.clone(), d.item_id.clone())
                })
                .map(|d| {
                    let (code, source_ref, action) = match d.current_disposition {
                        DependentWorkDisposition::ObservedFailed => (
                            "DECISION_CHECK_OBSERVED_FAILED".to_string(),
                            d.latest_successor_observation
                                .as_ref()
                                .map(|o| o.evidence_ref.clone())
                                .unwrap_or_else(|| d.historical_evidence_ref.clone()),
                            format!(
                                "Repair candidate for '{}' under active decision {}@{} and record fresh independent verification evidence.",
                                d.obligation_id,
                                collected.active_record.account.decision_id,
                                collected.active_record.account.decision_version
                            ),
                        ),
                        _ => (
                            "DECISION_DEPENDENT_REASSESSMENT_REQUIRED".to_string(),
                            format!(
                                "decision:{}@{}#{}",
                                collected.active_record.account.decision_id,
                                collected.active_record.account.decision_version,
                                collected.active_record.record_id
                            ),
                            format!(
                                "Reassess '{}' against active decision {}@{} without assuming failure before independent observation.",
                                d.obligation_id,
                                collected.active_record.account.decision_id,
                                collected.active_record.account.decision_version
                            ),
                        ),
                    };
                    BoundedDiscrepancySummary {
                        discrepancy_code: code,
                        subject_id: d.item_id.clone(),
                        obligation_id: d.obligation_id.clone(),
                        summary: format!(
                            "{} bound to {}@{} requires {} under {}@{}",
                            d.item_id,
                            d.bound_decision_id,
                            d.bound_decision_version,
                            if d.current_disposition == DependentWorkDisposition::ObservedFailed {
                                "repair"
                            } else {
                                "reassessment"
                            },
                            collected.active_record.account.decision_id,
                            collected.active_record.account.decision_version
                        ),
                        source_ref,
                        required_action: action,
                    }
                });

            let target = DecisionVersionTarget {
                repo_id: collected.target_record.account.repo_id.clone(),
                record_id: Some(collected.target_record.record_id.clone()),
                decision_id: collected.target_record.account.decision_id.clone(),
                decision_version: collected.target_record.account.decision_version.clone(),
                decision_digest: Some(collected.target_record.account.decision_digest.clone()),
                scope: Some(collected.target_record.account.scope.clone()),
                status: Some(
                    serde_json::to_value(collected.target_record.effective_status)
                        .ok()
                        .and_then(|v| v.as_str().map(str::to_string))
                        .unwrap_or_else(|| "unknown".to_string()),
                ),
                effective_at: Some(collected.target_record.account.effective_at.clone()),
                expiry: collected.target_record.account.expiry.clone(),
                issuer_principal: Some(collected.target_record.account.issuer_principal.clone()),
                authority_domain: Some(collected.target_record.account.authority_domain.clone()),
                supersedes_decision_id: collected
                    .target_record
                    .account
                    .supersedes_decision_id
                    .clone(),
                superseded_by_record_id: is_superseded
                    .then(|| collected.active_record.record_id.clone()),
                superseded_by_version: is_superseded
                    .then(|| collected.active_record.account.decision_version.clone()),
                superseded_by_digest: is_superseded
                    .then(|| collected.active_record.account.decision_digest.clone()),
                superseded_by_effective_at: is_superseded
                    .then(|| collected.active_record.account.effective_at.clone()),
                evaluated_commit_sha: collected.evaluated_commit_sha,
                evaluated_tree_sha: collected.evaluated_tree_sha,
                governance_revision: collected
                    .active_record
                    .account
                    .governance_revision
                    .clone()
                    .or_else(|| collected.target_record.account.governance_revision.clone()),
                advisory_source: collected.target_record.account.advisory_source.clone(),
            };

            let coverage = DecisionVersionTraceCoverage {
                completeness: completeness.to_string(),
                coverage_complete,
                partial_response,
                scan_truncated: collected.scan_truncated,
                can_conclude_no_dependents,
                cursor_or_snapshot_id: query.cursor.clone().unwrap_or_else(|| snap_id.clone()),
                observation_watermark,
                observed_max_event_seq: collected.observed_max_event_seq,
                returned: page_items.len(),
                total: if collected.scan_truncated {
                    None
                } else {
                    Some(total_items)
                },
                totals_semantics: if collected.scan_truncated {
                    "lower_bound".to_string()
                } else {
                    "exact".to_string()
                },
                has_more,
                next_cursor,
                restart_required: status == SourceProvenanceStatus::RestartRequired,
                typed_diagnostics: diagnostics,
            };

            let mut proj = DecisionVersionTraceProjection {
                schema_version: DECISION_VERSION_TRACE_SCHEMA_VERSION.to_string(),
                projection_schema_version: OBSERVE_SCHEMA_VERSION.to_string(),
                read_only: true,
                authoritative: false,
                grants_current_readiness: false,
                status,
                reason_code: reason_code.to_string(),
                recovery_hint: if partial_response {
                    Some(
                        "Coverage is partial; paginate to completion or increase max_rows_scanned before concluding no dependents exist."
                            .to_string(),
                    )
                } else {
                    None
                },
                snapshot,
                target,
                coverage,
                dependents: page_items,
                smallest_discrepancy,
                response_digest: String::new(),
            };
            proj.response_digest = compute_decision_trace_digest(&proj);
            Ok(proj)
        }
    }
}

fn collect_decision_version_trace_inner(
    repo_root: &Path,
    data_root: &Path,
    query: &DecisionVersionTraceQuery,
    max_rows: usize,
    as_of_ts: Option<&str>,
) -> DecisionTraceInner {
    let decision_id = query.decision_id.trim();
    let decision_version = query.decision_version.trim();
    if decision_id.is_empty() || decision_version.is_empty() {
        return DecisionTraceInner::Error {
            status: SourceProvenanceStatus::Denied,
            reason_code: "DECISION_TRACE_INVALID_SELECTOR",
            recovery_hint: "Provide non-empty decision_id and decision_version.".into(),
            observed_max_event_seq: None,
            diagnostics: vec!["Empty decision_id or decision_version selector.".to_string()],
        };
    }

    if let Some(ref c) = query.evaluated_commit_sha
        && !is_valid_full_commit_oid(c)
    {
        return DecisionTraceInner::Error {
            status: SourceProvenanceStatus::Denied,
            reason_code: "DECISION_TRACE_INVALID_COMMIT",
            recovery_hint: "Pass a full 40-char or 64-char lowercase hex commit SHA.".into(),
            observed_max_event_seq: None,
            diagnostics: vec!["evaluated_commit_sha was not a valid full commit OID.".to_string()],
        };
    }

    if is_cloud_backend(repo_root) {
        return DecisionTraceInner::Error {
            status: SourceProvenanceStatus::Unavailable,
            reason_code: "DECISION_TRACE_CLOUD_UNSUPPORTED",
            recovery_hint:
                "Offline adopted-decision reverse trace reads local SQLite read-only and never falls back in Cloud mode."
                    .into(),
            observed_max_event_seq: None,
            diagnostics: vec!["cloud_backend_local_sqlite_skipped".to_string()],
        };
    }

    let conn = match open_sqlite_readonly(data_root) {
        Ok(Some(c)) => c,
        Ok(None) => {
            return DecisionTraceInner::Error {
                status: SourceProvenanceStatus::Unavailable,
                reason_code: "DECISION_TRACE_DATASTORE_ABSENT",
                recovery_hint: "Initialize repository datastore before tracing adopted decisions."
                    .into(),
                observed_max_event_seq: None,
                diagnostics: vec!["local_sqlite_absent".to_string()],
            };
        }
        Err(err) => {
            return DecisionTraceInner::Error {
                status: SourceProvenanceStatus::Unavailable,
                reason_code: "DECISION_TRACE_DATASTORE_UNREADABLE",
                recovery_hint: "Ensure .decapod/data/decapod.db is readable.".into(),
                observed_max_event_seq: None,
                diagnostics: vec![err],
            };
        }
    };

    let observed_max_event_seq = conn
        .query_row("SELECT MAX(seq) FROM events", [], |r| {
            r.get::<_, Option<u64>>(0)
        })
        .ok()
        .flatten();

    if let Some(expected_min) = query.expected_min_event_seq
        && observed_max_event_seq.unwrap_or(0) < expected_min
    {
        return DecisionTraceInner::Error {
            status: SourceProvenanceStatus::RestartRequired,
            reason_code: "DECISION_TRACE_OUT_OF_ORDER_REPLAY",
            recovery_hint: "Observed event sequence lags expected_min_event_seq; refresh observation and restart from offset 0.".into(),
            observed_max_event_seq,
            diagnostics: vec![format!(
                "out_of_order_replay: observed_max_event_seq={} < expected_min_event_seq={expected_min}",
                observed_max_event_seq.unwrap_or(0)
            )],
        };
    }

    let all_adopted =
        crate::plugins::decide::read_adopted_decisions_readonly(&conn, query.scope.as_deref());
    let matching_targets: Vec<crate::plugins::decide::AdoptedDecisionRecord> = all_adopted
        .iter()
        .filter(|r| {
            r.account.decision_id == decision_id && r.account.decision_version == decision_version
        })
        .cloned()
        .collect();

    if matching_targets.is_empty() {
        return DecisionTraceInner::Error {
            status: SourceProvenanceStatus::Unavailable,
            reason_code: "DECISION_TRACE_TARGET_NOT_FOUND",
            recovery_hint: "Verify the adopted decision_id, decision_version, and optional scope."
                .into(),
            observed_max_event_seq,
            diagnostics: vec![format!(
                "No adopted decision found matching ({decision_id}, {decision_version}, scope={:?}).",
                query.scope
            )],
        };
    }

    if matching_targets.len() > 1 {
        let scopes: Vec<String> = matching_targets
            .iter()
            .map(|r| r.account.scope.clone())
            .collect();
        return DecisionTraceInner::Error {
            status: SourceProvenanceStatus::Denied,
            reason_code: "DECISION_TRACE_AMBIGUOUS_SCOPE",
            recovery_hint:
                "Multiple adopted decisions share this decision_id and decision_version across distinct scopes; specify `scope` explicitly."
                    .into(),
            observed_max_event_seq,
            diagnostics: vec![format!("ambiguous_scopes={scopes:?}")],
        };
    }

    let target_record = matching_targets[0].clone();
    let target_scope = target_record.account.scope.clone();
    let target_repo = target_record.account.repo_id.clone();

    // Follow explicit authorized supersession chain within the exact (repo_id, decision_id, scope),
    // honoring optional `as_of_ts` (future-effective adoptions do not supersede early) and
    // refusing unresolved competing branches without choosing by clock, arrival order, or text.
    let scope_lineage: Vec<crate::plugins::decide::AdoptedDecisionRecord> = all_adopted
        .iter()
        .filter(|r| {
            r.account.repo_id == target_repo
                && r.account.decision_id == decision_id
                && r.account.scope == target_scope
                && as_of_ts.is_none_or(|ts| r.account.effective_at.as_str() <= ts)
        })
        .cloned()
        .collect();
    let by_record_id: BTreeMap<String, crate::plugins::decide::AdoptedDecisionRecord> =
        scope_lineage
            .iter()
            .map(|r| (r.record_id.clone(), r.clone()))
            .collect();
    let mut children_by_prev: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for rec in &scope_lineage {
        if let Some(ref prev_id) = rec.account.supersedes_decision_id {
            children_by_prev
                .entry(prev_id.clone())
                .or_default()
                .push(rec.record_id.clone());
        }
    }

    let mut active_record = target_record.clone();
    let mut visited_ids = BTreeSet::from([active_record.record_id.clone()]);
    for _ in 0..32 {
        let Some(children) = children_by_prev.get(&active_record.record_id) else {
            break;
        };
        if children.len() > 1 {
            return DecisionTraceInner::Error {
                status: SourceProvenanceStatus::Unavailable,
                reason_code: "DECISION_TRACE_CONFLICT_UNRESOLVED",
                recovery_hint: "Unresolved competing accepted decision branches exist; reconcile explicitly without selecting by timestamp, arrival order, or text.".into(),
                observed_max_event_seq,
                diagnostics: vec![format!(
                    "competing_branches_from_{}={children:?}",
                    active_record.record_id
                )],
            };
        }
        let next_id = &children[0];
        if !visited_ids.insert(next_id.clone()) {
            break;
        }
        if let Some(next_rec) = by_record_id.get(next_id) {
            active_record = next_rec.clone();
        } else {
            break;
        }
    }

    let evaluated_commit_sha = query
        .evaluated_commit_sha
        .clone()
        .or_else(|| run_git_stdout_trimmed(repo_root, &["rev-parse", "--verify", "HEAD"]));
    let evaluated_tree_sha = query.evaluated_tree_sha.clone().or_else(|| {
        evaluated_commit_sha.as_deref().and_then(|c| {
            let spec = format!("{c}^{{tree}}");
            run_git_stdout_trimmed(repo_root, &["rev-parse", "--verify", &spec])
        })
    });

    let mut scan_truncated = false;
    let mut diagnostics = Vec::new();

    // Bounded read of verification events for `decision.check.bound` & `decision.check.observed`.
    struct BoundCheckRec {
        check_id: String,
        proof_id: String,
        obligation_id: String,
        scope: String,
        candidate_commit: String,
        candidate_tree: String,
        governance_revision: Option<String>,
        historical_passed: bool,
        evidence_ref: String,
        basis: String,
    }
    let mut bound_checks: BTreeMap<String, BoundCheckRec> = BTreeMap::new();
    // Keyed by (check_id_or_obligation_id) -> latest observation under active_record at evaluated commit/tree.
    let mut successor_obs_by_check: BTreeMap<String, ObservedDecisionCheckOutcome> =
        BTreeMap::new();
    let mut successor_obs_by_obl: BTreeMap<String, ObservedDecisionCheckOutcome> = BTreeMap::new();

    if let Ok(mut stmt) = conn.prepare(
        "SELECT event_id, ts, event_type, actor, subject_kind, subject_id, payload \
         FROM events \
         WHERE stream = 'verification' AND event_type IN ('decision.check.bound', 'decision.check.observed') \
         ORDER BY seq ASC LIMIT ?1",
    ) {
        let probe_limit = (max_rows + 1) as i64;
        if let Ok(rows) = stmt.query_map(crate::core::db::params![probe_limit], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, String>(6)?,
            ))
        }) {
            let collected_rows: Vec<_> = rows.flatten().collect();
            if collected_rows.len() > max_rows {
                scan_truncated = true;
            }
            for (ev_id, ts, ev_type, actor, subj_kind, subj_id, raw_payload) in
                collected_rows.into_iter().take(max_rows)
            {
                let v = crate::core::events::reconstruct_stored_payload(
                    crate::core::events::VERIFICATION,
                    &ev_id,
                    &ts,
                    &ev_type,
                    &actor,
                    subj_kind.as_deref(),
                    subj_id.as_deref(),
                    &raw_payload,
                )
                .or_else(|_| serde_json::from_str::<Value>(&raw_payload))
                .unwrap_or(Value::Null);

                let ev_dec_id = ev_str(&v, "decision_id");
                let ev_dec_ver = ev_str(&v, "decision_version");
                let ev_dec_dig = ev_str(&v, "decision_digest");
                let ev_scope = ev_str(&v, "scope");

                if ev_type == "decision.check.bound"
                    && ev_dec_id == target_record.account.decision_id
                    && ev_dec_ver == target_record.account.decision_version
                    && ev_dec_dig == target_record.account.decision_digest
                    && ev_scope == target_scope
                {
                    let check_id = ev_str(&v, "check_id");
                    let proof_id = ev_str(&v, "proof_id");
                    let obligation_id = ev_str(&v, "obligation_id");
                    if !check_id.is_empty() && !obligation_id.is_empty() {
                        bound_checks.insert(
                            check_id.clone(),
                            BoundCheckRec {
                                check_id: check_id.clone(),
                                proof_id: if proof_id.is_empty() {
                                    check_id.clone()
                                } else {
                                    proof_id
                                },
                                obligation_id,
                                scope: ev_scope,
                                candidate_commit: ev_str(&v, "candidate_commit"),
                                candidate_tree: ev_str(&v, "candidate_tree"),
                                governance_revision: ev_opt_str(&v, "governance_revision"),
                                historical_passed: ev_bool(&v, "historical_passed"),
                                evidence_ref: ev_opt_str(&v, "evidence_ref")
                                    .unwrap_or_else(|| format!("sqlite:events/{ev_id}")),
                                basis: format!(
                                    "explicit_decision_check_binding(event={ev_id},decision={}@{},scope={})",
                                    target_record.account.decision_id,
                                    target_record.account.decision_version,
                                    target_scope
                                ),
                            },
                        );
                    }
                } else if ev_type == "decision.check.observed"
                    && ev_dec_id == active_record.account.decision_id
                    && ev_dec_ver == active_record.account.decision_version
                    && ev_dec_dig == active_record.account.decision_digest
                    && ev_scope == target_scope
                {
                    let cand_commit = ev_str(&v, "candidate_commit");
                    let cand_tree = ev_str(&v, "candidate_tree");
                    let commit_ok = evaluated_commit_sha
                        .as_deref()
                        .is_none_or(|c| c == cand_commit);
                    let tree_ok = evaluated_tree_sha
                        .as_deref()
                        .is_none_or(|t| t == cand_tree);
                    if commit_ok && tree_ok {
                        let check_id = ev_str(&v, "check_id");
                        let obligation_id = ev_str(&v, "obligation_id");
                        let outcome = ObservedDecisionCheckOutcome {
                            observation_id: ev_opt_str(&v, "observation_id")
                                .unwrap_or_else(|| ev_id.clone()),
                            decision_version: ev_dec_ver,
                            decision_digest: ev_dec_dig,
                            candidate_commit: cand_commit,
                            candidate_tree: cand_tree,
                            passed: ev_bool(&v, "passed"),
                            mismatch_details: ev_str_vec(&v, "mismatch_details"),
                            observation_digest: ev_str(&v, "observation_digest"),
                            verdict_hash: ev_str(&v, "verdict_hash"),
                            evidence_ref: ev_opt_str(&v, "evidence_ref")
                                .unwrap_or_else(|| format!("sqlite:events/{ev_id}")),
                            observed_at: ts,
                        };
                        if !check_id.is_empty() {
                            successor_obs_by_check.insert(check_id, outcome.clone());
                        }
                        if !obligation_id.is_empty() {
                            successor_obs_by_obl.insert(obligation_id, outcome);
                        }
                    }
                }
            }
        }
    }

    // Also scan trajectory `dependent_proofs` in live `.decapod/governance.json` (and at evaluated commit)
    // for explicit `DependencyProofBinding` entries matching `(decision_id@scope, version, digest)`.
    let expected_dep_id_scoped = format!(
        "decision:{}@{}",
        target_record.account.decision_id, target_scope
    );
    let expected_dep_id_record = format!("decision:{}", target_record.record_id);
    let mut trajectory_proofs: Vec<crate::core::obligation_ledger::DependentProofRecord> =
        Vec::new();
    let mut gov_sources: Vec<Value> = Vec::new();
    if let Some(live_gov) = load_raw_governance_json_readonly(repo_root) {
        gov_sources.push(live_gov);
    }
    if let Some(ref eval_c) = evaluated_commit_sha
        && let Some(hist_gov) = read_git_json_at_commit(repo_root, eval_c, GOVERNANCE_PATH)
    {
        gov_sources.push(hist_gov);
    }
    for gov in gov_sources {
        if let Some(traj_val) = gov.pointer("/sections/trajectory")
            && let Ok(traj) = serde_json::from_value::<crate::core::trajectory::TrajectoryArtifact>(
                traj_val.clone(),
            )
        {
            trajectory_proofs.extend(traj.dependent_proofs);
        }
    }

    for proof in &trajectory_proofs {
        let matches_target = proof.dependency_bindings.iter().any(|b| {
            (b.dependency_id == expected_dep_id_scoped || b.dependency_id == expected_dep_id_record)
                && b.bound_revision == target_record.account.decision_version
                && b.bound_digest == target_record.account.decision_digest
        });
        if matches_target && !bound_checks.contains_key(&proof.proof_id) {
            bound_checks.insert(
                proof.proof_id.clone(),
                BoundCheckRec {
                    check_id: proof.proof_id.clone(),
                    proof_id: proof.proof_id.clone(),
                    obligation_id: proof.obligation_id.clone(),
                    scope: target_scope.clone(),
                    candidate_commit: proof.candidate_revision.clone(),
                    candidate_tree: evaluated_tree_sha.clone().unwrap_or_default(),
                    governance_revision: target_record.account.governance_revision.clone(),
                    historical_passed: proof.passed,
                    evidence_ref: proof.evidence_ref.clone(),
                    basis: format!(
                        "explicit_trajectory_dependency_binding(proof={},dep={},version={})",
                        proof.proof_id,
                        expected_dep_id_scoped,
                        target_record.account.decision_version
                    ),
                },
            );
        }
    }

    let is_superseded = active_record.record_id != target_record.record_id;
    let mut dependents: Vec<DecisionDependentItem> = Vec::new();
    let mut bound_obligation_ids: BTreeSet<String> = BTreeSet::new();
    let mut bound_proof_ids: BTreeSet<String> = BTreeSet::new();
    let mut check_disp_by_obl: BTreeMap<String, DependentWorkDisposition> = BTreeMap::new();

    for rec in bound_checks.values() {
        bound_obligation_ids.insert(rec.obligation_id.clone());
        bound_proof_ids.insert(rec.proof_id.clone());
        let successor_obs = successor_obs_by_check
            .get(&rec.check_id)
            .or_else(|| successor_obs_by_obl.get(&rec.obligation_id))
            .cloned();

        let (current_disposition, observed_failure_recorded) = if !is_superseded {
            let same_candidate = evaluated_commit_sha
                .as_deref()
                .is_none_or(|c| c == rec.candidate_commit)
                && evaluated_tree_sha
                    .as_deref()
                    .is_none_or(|t| rec.candidate_tree.is_empty() || t == rec.candidate_tree);
            if same_candidate && rec.historical_passed {
                (DependentWorkDisposition::CurrentUnderActiveDecision, false)
            } else {
                (DependentWorkDisposition::ReassessmentRequired, false)
            }
        } else if let Some(ref obs) = successor_obs {
            if obs.passed {
                (DependentWorkDisposition::ReverifiedCurrent, false)
            } else {
                (DependentWorkDisposition::ObservedFailed, true)
            }
        } else {
            // Active decision changed, but no D2 observation exists yet:
            // require reassessment without inventing a failure!
            (DependentWorkDisposition::ReassessmentRequired, false)
        };

        check_disp_by_obl.insert(rec.obligation_id.clone(), current_disposition);

        dependents.push(DecisionDependentItem {
            item_id: format!("check:{}", rec.check_id),
            kind: DependentWorkKind::BoundCheck,
            check_id: Some(rec.check_id.clone()),
            proof_id: Some(rec.proof_id.clone()),
            obligation_id: rec.obligation_id.clone(),
            scope: rec.scope.clone(),
            basis: rec.basis.clone(),
            bound_decision_id: target_record.account.decision_id.clone(),
            bound_decision_version: target_record.account.decision_version.clone(),
            bound_decision_digest: target_record.account.decision_digest.clone(),
            effective_at: target_record.account.effective_at.clone(),
            candidate_commit: rec.candidate_commit.clone(),
            candidate_tree: rec.candidate_tree.clone(),
            governance_revision: rec.governance_revision.clone(),
            historical_validity: if rec.historical_passed {
                format!(
                    "historical_pass_under_{}",
                    target_record.account.decision_version
                )
            } else {
                format!(
                    "historical_fail_under_{}",
                    target_record.account.decision_version
                )
            },
            historical_passed: rec.historical_passed,
            historical_evidence_ref: rec.evidence_ref.clone(),
            current_disposition,
            observed_failure_recorded,
            fabricated_test_failure: false,
            latest_successor_observation: successor_obs,
            grants_current_readiness: false,
        });
    }

    // Reverse BFS over SQLite `obligation_edges` (`from_id` depends_on `to_id`) to discover
    // dependent obligations without requiring any task IDs.
    let mut reverse_edges: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let has_obl_edges = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'obligation_edges' LIMIT 1",
            [],
            |r| r.get::<_, i64>(0),
        )
        .ok()
        .is_some();
    if has_obl_edges
        && let Ok(mut stmt) = conn.prepare(
            "SELECT from_id, to_id, kind FROM obligation_edges WHERE kind = 'depends_on' ORDER BY from_id ASC, to_id ASC LIMIT ?1",
        )
    {
        let probe_limit = (max_rows + 1) as i64;
        if let Ok(rows) = stmt.query_map(crate::core::db::params![probe_limit], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        }) {
            let edge_rows: Vec<_> = rows.flatten().collect();
            if edge_rows.len() > max_rows {
                scan_truncated = true;
            }
            for (from_id, to_id, _kind) in edge_rows.into_iter().take(max_rows) {
                reverse_edges.entry(to_id).or_default().push(from_id);
            }
        }
    }

    // Map discovered dependent obligation -> upstream obligation(s) connecting it to the bound check.
    let mut dependent_obls: BTreeMap<String, (String, Option<String>, Option<String>)> =
        BTreeMap::new();
    let mut queue: VecDeque<String> = bound_obligation_ids.iter().cloned().collect();
    let mut visited_obls: BTreeSet<String> = bound_obligation_ids.clone();
    while let Some(curr) = queue.pop_front() {
        if let Some(children) = reverse_edges.get(&curr) {
            for child in children {
                if visited_obls.insert(child.clone()) {
                    dependent_obls.insert(
                        child.clone(),
                        (format!("obligation_edges(depends_on->{curr})"), None, None),
                    );
                    queue.push_back(child.clone());
                }
            }
        }
    }

    // Also include trajectory dependent proofs explicitly binding `obligation:<id>` or `proof:<id>`.
    for proof in &trajectory_proofs {
        if bound_obligation_ids.contains(&proof.obligation_id) {
            continue;
        }
        let linked_upstream = proof.dependency_bindings.iter().find_map(|b| {
            if let Some(obl_id) = b.dependency_id.strip_prefix("obligation:")
                && visited_obls.contains(obl_id)
            {
                return Some(b.dependency_id.clone());
            }
            if let Some(pid) = b.dependency_id.strip_prefix("proof:")
                && bound_proof_ids.contains(pid)
            {
                return Some(b.dependency_id.clone());
            }
            None
        });
        if let Some(up) = linked_upstream {
            dependent_obls
                .entry(proof.obligation_id.clone())
                .or_insert((
                    format!(
                        "trajectory_dependent_proof(proof={},depends_on={up})",
                        proof.proof_id
                    ),
                    Some(proof.proof_id.clone()),
                    Some(proof.evidence_ref.clone()),
                ));
        }
    }

    let all_bound_checks_current = !bound_checks.is_empty()
        && check_disp_by_obl
            .values()
            .all(|d| *d == DependentWorkDisposition::CurrentUnderActiveDecision);
    let all_bound_checks_reverified = !bound_checks.is_empty()
        && check_disp_by_obl
            .values()
            .all(|d| *d == DependentWorkDisposition::ReverifiedCurrent);
    let any_historical_pass = bound_checks.values().any(|c| c.historical_passed);
    let sample_check = bound_checks.values().next();

    for (dep_obl_id, (basis, maybe_proof_id, maybe_ev_ref)) in dependent_obls {
        let dep_obs = successor_obs_by_obl.get(&dep_obl_id).cloned();
        let (current_disposition, observed_failure_recorded) = if !is_superseded {
            if all_bound_checks_current {
                (DependentWorkDisposition::CurrentUnderActiveDecision, false)
            } else {
                (DependentWorkDisposition::ReassessmentRequired, false)
            }
        } else if let Some(ref obs) = dep_obs {
            if obs.passed && all_bound_checks_reverified {
                (DependentWorkDisposition::ReverifiedCurrent, false)
            } else if !obs.passed {
                (DependentWorkDisposition::ObservedFailed, true)
            } else {
                (DependentWorkDisposition::ReassessmentRequired, false)
            }
        } else {
            // Dependent obligation NEVER inherits a fabricated test failure; it requires reassessment!
            (DependentWorkDisposition::ReassessmentRequired, false)
        };

        dependents.push(DecisionDependentItem {
            item_id: format!("obligation:{dep_obl_id}"),
            kind: DependentWorkKind::DependentObligation,
            check_id: None,
            proof_id: maybe_proof_id,
            obligation_id: dep_obl_id.clone(),
            scope: target_scope.clone(),
            basis,
            bound_decision_id: target_record.account.decision_id.clone(),
            bound_decision_version: target_record.account.decision_version.clone(),
            bound_decision_digest: target_record.account.decision_digest.clone(),
            effective_at: target_record.account.effective_at.clone(),
            candidate_commit: sample_check
                .map(|c| c.candidate_commit.clone())
                .or_else(|| evaluated_commit_sha.clone())
                .unwrap_or_default(),
            candidate_tree: sample_check
                .map(|c| c.candidate_tree.clone())
                .or_else(|| evaluated_tree_sha.clone())
                .unwrap_or_default(),
            governance_revision: active_record
                .account
                .governance_revision
                .clone()
                .or_else(|| target_record.account.governance_revision.clone()),
            historical_validity: if any_historical_pass {
                format!(
                    "upstream_check_historically_passed_under_{}",
                    target_record.account.decision_version
                )
            } else {
                "historical_upstream_unknown".to_string()
            },
            historical_passed: any_historical_pass,
            historical_evidence_ref: maybe_ev_ref.unwrap_or_else(|| {
                sample_check
                    .map(|c| c.evidence_ref.clone())
                    .unwrap_or_else(|| format!("sqlite:obligations/{dep_obl_id}"))
            }),
            current_disposition,
            observed_failure_recorded,
            fabricated_test_failure: false,
            latest_successor_observation: dep_obs,
            grants_current_readiness: false,
        });
    }

    dependents.sort_by(|a, b| {
        a.kind
            .cmp(&b.kind)
            .then_with(|| a.obligation_id.cmp(&b.obligation_id))
            .then_with(|| a.item_id.cmp(&b.item_id))
    });
    dependents.dedup_by(|a, b| a.item_id == b.item_id);

    if is_superseded {
        diagnostics.push(format!(
            "target_superseded: {}@{} superseded by {}@{}",
            target_record.account.decision_id,
            target_record.account.decision_version,
            active_record.account.decision_id,
            active_record.account.decision_version
        ));
    }

    DecisionTraceInner::Collected(Box::new(CollectedDecisionTrace {
        target_record,
        active_record,
        evaluated_commit_sha,
        evaluated_tree_sha,
        observed_max_event_seq,
        scan_truncated,
        dependents,
        diagnostics,
    }))
}
