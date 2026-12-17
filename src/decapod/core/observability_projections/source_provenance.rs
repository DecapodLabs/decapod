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

use crate::core::error::DecapodError;
use crate::core::governance_document::GOVERNANCE_PATH;
use crate::core::observability_projections::provenance::redact_provenance_text;
use crate::core::observability_projections::snapshot::{
    OBSERVE_SCHEMA_VERSION, ObservationSnapshot, capture_observation_with, is_cloud_backend,
    is_secret_sensitive_path, open_sqlite_readonly, run_git_readonly, run_git_stdout_trimmed,
    sha256_hex,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
mod historical;
pub use historical::{DecisionCoverage, ReceiptObservation};
use std::collections::BTreeSet;
use std::path::Path;

pub const SOURCE_PROVENANCE_SCHEMA_VERSION: &str = "decapod.observe-source-provenance.v2";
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
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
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
    #[serde(default)]
    pub receipt: Option<ReceiptObservation>,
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
    #[serde(default)]
    pub decisions: Option<DecisionCoverage>,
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
    if raw != trimmed || trimmed.is_empty() || trimmed.len() > 1024 {
        return Err((
            "SOURCE_PROVENANCE_INVALID_PATH",
            "Source path must be non-empty, without surrounding whitespace (<= 1024 bytes).".into(),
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
    format!("spv2:{offset}:{watermark}")
}

fn decode_cursor(raw: &str) -> Result<(usize, String), String> {
    let trimmed = raw.trim();
    let rest = trimmed
        .strip_prefix("spv2:")
        .ok_or_else(|| "invalid cursor prefix; expected 'spv2:'".to_string())?;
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

fn parse_checkpoint_trailers(body: &str) -> Vec<String> {
    let mut ids = Vec::new();
    for line in body.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Decapod-Checkpoint:") {
            let id = rest.trim();
            if !id.is_empty() {
                ids.push(id.to_string());
            }
        }
    }
    ids
}

fn read_git_blob_sha256_at_commit(
    repo_root: &Path,
    commit: &str,
    rel_path: &str,
) -> Option<String> {
    let spec = format!("{commit}:{rel_path}");
    let bytes = run_git_readonly(repo_root, &["show", &spec])?;
    Some(sha256_hex(&bytes))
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
        receipt: None,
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
        decisions: None,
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
                &serde_json::to_vec(&(
                    SOURCE_PROVENANCE_SCHEMA_VERSION,
                    &snapshot.repository.repo_id,
                    &collected.commit_sha,
                    &collected.tree_sha,
                    &collected.path,
                    &collected.blob_oid,
                    query.line_start,
                    query.line_end,
                    max_commits,
                    &current_head,
                    &collected.current_policy_sha256,
                    &collected.decisions,
                    &collected.decision_digest,
                    &collected.links,
                    &collected.missing_notes,
                ))
                .expect("serializable source observation"),
            );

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
            let page_end = offset.saturating_add(limit).min(total_links);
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

            let applicability_summary = if collected.receipt.scope.is_some() {
                "The receipt records project prerequisites for its own candidate. It provides no publication readiness proof.".to_string()
            } else if collected.historical_proof_receipt_present {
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
                receipt: Some(collected.receipt),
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
                decisions: Some(collected.decisions),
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
    receipt: ReceiptObservation,
    decisions: DecisionCoverage,
    decision_digest: String,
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
    // Git still interprets glob characters after -- unless paths are literal.
    // With -z each record ends in NUL. Use NUL between fields too, since
    // commit messages can contain ordinary record and field separators.
    let log_bytes = run_git_readonly(
        repo_root,
        &[
            "--literal-pathspecs",
            "log",
            "--no-renames",
            "-z",
            &probe_limit_arg,
            "--format=%H%x00%an <%ae>%x00%cn <%ce>%x00%s%x00%b",
            &commit_sha,
            "--",
            &exact_path,
        ],
    );
    let log_str = String::from_utf8_lossy(log_bytes.as_deref().unwrap_or_default());
    let mut history = historical::History::default();
    let fields: Vec<_> = log_str.split_terminator('\0').collect();
    let (mut records, incomplete) = fields.as_chunks::<5>();
    if records.is_empty()
        || !incomplete.is_empty()
        || !log_str.ends_with('\0')
        || records.iter().any(|r| !is_valid_full_commit_oid(r[0]))
    {
        history
            .notes
            .push("Git history unavailable or incomplete".into());
        records = &[];
    }
    let scan_truncated = records.len() > max_commits;
    let raw_records = &records[..records.len().min(max_commits)];

    let mut distinct_authors_set: BTreeSet<String> = BTreeSet::new();
    let mut revert_commits_observed = 0usize;
    let mut saw_target = false;
    for (depth, &[oid, author, committer, subject, body]) in raw_records.iter().enumerate() {
        let c_sha = oid.to_owned();
        let author = author.trim().to_owned();
        let committer = committer.trim().to_owned();
        let subject = redact_provenance_text(repo_root, subject.trim(), 200).0;

        if !author.is_empty() {
            distinct_authors_set.insert(author.clone());
        }
        let is_revert = subject.starts_with("Revert \"") || body.contains("This reverts commit ");
        if is_revert {
            revert_commits_observed += 1;
        }

        let target = c_sha == commit_sha;
        saw_target |= target;
        history.collect(repo_root, &c_sha, &exact_path, depth, Some(body), target);
        let roles = ActorRoleAttribution {
            author: (!author.is_empty()).then_some(author),
            committer: (!committer.is_empty()).then_some(committer),
            executor: None,
            custody_holder: None,
        };

        history.links.push(SourceProvenanceLink {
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
            roles,
            is_revert,
            summary: subject.clone(),
        });
    }
    if !saw_target {
        history.collect(repo_root, &commit_sha, &exact_path, 0, None, true);
    }
    let (decisions, decision_digest) =
        historical::decisions(repo_root, data_root, &commit_sha, &exact_path, &mut history);
    if decisions.state != "complete" {
        history.notes.push(format!(
            "Decision coverage {} after {} rows. Link paging cannot extend this search.",
            decisions.state, decisions.scanned
        ));
    }
    let historical::History {
        mut links,
        notes: missing_notes,
        present: historical_governance_present,
        count: historical_checkpoint_count,
        receipt,
    } = history;
    let historical_proof_receipt_present = receipt.candidate.is_some();
    let historical_proof_passed = if receipt.candidate.as_ref() == Some(&commit_sha)
        && receipt.run_matches == Some(true)
        && receipt.scope.is_some()
    {
        receipt.outcome
    } else {
        None
    };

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
        receipt,
        decisions,
        decision_digest,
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
