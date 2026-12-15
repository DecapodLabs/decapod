//! Strictly read-only, bounded logical evidence reference resolution (#2127).
//!
//! Resolves typed logical resource references (`kind`, `subject_id`, canonical
//! `repo_id`/`scope`, optional immutable `revision` or `content_digest`) and
//! historical accepted-branch revisions through governed Decapod interfaces
//! without exposing storage keys, leaking secrets, conflating equal IDs across
//! kinds/tenants, or mutating Git or SQLite/WAL/SHM bytes.
//!
//! Guardrail invariant: a reference, handle listing, or response digest is a
//! bounded way to inspect evidence and NEVER grants access authority or
//! satisfies current proof on its own (`reference_is_not_authority = true`,
//! `reference_is_not_proof = true`, `read_only = true`, `authoritative = false`).

use crate::core::db::Connection;
use crate::core::error::DecapodError;
use crate::core::governance_document::{GOVERNANCE_PATH, GovernanceDocument};
use crate::core::observability_projections::provenance::redact_provenance_text;
use crate::core::observability_projections::snapshot::{
    OBSERVE_SCHEMA_VERSION, ObservationSnapshot, capture_observation_with,
    is_secret_sensitive_path, load_raw_governance_json_readonly, open_sqlite_readonly,
    read_source_anchor, run_git_readonly, run_git_stdout_trimmed, sha256_hex,
    validate_repo_bounded_path,
};
use crate::core::observability_projections::source_provenance::{
    SourceProvenanceProjection, SourceProvenanceQuery, SourceProvenanceStatus,
    project_source_provenance,
};
use crate::core::project_specs::LOCAL_PROJECT_SPECS_MANIFEST;
use crate::core::validate::ValidationReceipt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::Path;

pub const EVIDENCE_REF_SCHEMA_VERSION: &str = "decapod.observe-evidence-ref.v1";
pub const DEFAULT_MAX_REF_BYTES: usize = 8 * 1024;
pub const HARD_MAX_REF_BYTES: usize = 64 * 1024;
pub const MIN_MAX_REF_BYTES: usize = 128;
pub const HARD_MAX_BATCH_REFS: usize = 32;
pub const DEFAULT_CATALOG_LIMIT: usize = 32;
pub const HARD_CATALOG_LIMIT: usize = 128;
pub const HARD_MAX_RELATIONS: usize = 32;
const MAX_SUBJECT_ID_BYTES: usize = 512;

const ALLOWED_PURPOSES: &[&str] = &[
    "audit",
    "context_grounding",
    "historical_inspection",
    "inspect",
    "reentry_inspection",
    "verification_readback",
];

const SUPPORTED_TRANSPORTS: &[&str] = &["", "cli", "local", "loopback_http", "native", "rpc"];

const REMOTE_URI_PREFIXES: &[&str] = &[
    "http://",
    "https://",
    "s3://",
    "gs://",
    "pg://",
    "postgres://",
    "postgresql://",
    "file://",
    "ssh://",
    "ftp://",
];

/// Logical record kinds supported by `observe.evidence_ref` (#2127, #2277).
/// Equal IDs across different kinds are strictly isolated by logical table/source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceRefKind {
    HistoricalRevision,
    GovernanceClaim,
    ValidationReceipt,
    SourceAnchor,
    Claim,
    ProofEvent,
    Decision,
    Knowledge,
    FederationNode,
    Task,
}

impl EvidenceRefKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::HistoricalRevision => "historical_revision",
            Self::GovernanceClaim => "governance_claim",
            Self::ValidationReceipt => "validation_receipt",
            Self::SourceAnchor => "source_anchor",
            Self::Claim => "claim",
            Self::ProofEvent => "proof_event",
            Self::Decision => "decision",
            Self::Knowledge => "knowledge",
            Self::FederationNode => "federation_node",
            Self::Task => "task",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "historical_revision" => Some(Self::HistoricalRevision),
            "governance_claim" => Some(Self::GovernanceClaim),
            "validation_receipt" => Some(Self::ValidationReceipt),
            "source_anchor" => Some(Self::SourceAnchor),
            "claim" => Some(Self::Claim),
            "proof_event" => Some(Self::ProofEvent),
            "decision" => Some(Self::Decision),
            "knowledge" => Some(Self::Knowledge),
            "federation_node" => Some(Self::FederationNode),
            "task" => Some(Self::Task),
            _ => None,
        }
    }
}

/// Explicit, fail-closed resolution outcomes required by #2127.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceResolutionStatus {
    Resolved,
    Denied,
    Stale,
    Superseded,
    Partial,
    Unavailable,
    Unsupported,
}

impl EvidenceResolutionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Resolved => "resolved",
            Self::Denied => "denied",
            Self::Stale => "stale",
            Self::Superseded => "superseded",
            Self::Partial => "partial",
            Self::Unavailable => "unavailable",
            Self::Unsupported => "unsupported",
        }
    }
}

/// Caller-supplied logical resource reference (#2127).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvidenceRefRequest {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub subject_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tenant_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_bytes: Option<usize>,
    #[serde(default)]
    pub include_excerpt: bool,
    #[serde(default = "default_true")]
    pub include_relations: bool,
    #[serde(default = "default_start_line")]
    pub start_line: usize,
    #[serde(default)]
    pub end_line: usize,
}

impl Default for EvidenceRefRequest {
    fn default() -> Self {
        Self {
            kind: String::new(),
            subject_id: String::new(),
            repo_id: None,
            scope: None,
            tenant_id: None,
            revision: None,
            content_digest: None,
            expected_ref: None,
            purpose: None,
            transport: None,
            max_bytes: None,
            include_excerpt: false,
            include_relations: true,
            start_line: 1,
            end_line: 0,
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_start_line() -> usize {
    1
}

/// Optional caller/verifier scope and revocation context evaluated fail-closed
/// on every reference resolution.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct EvidenceRefAuthorityContext {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_repo_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_tenant_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_scopes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_kinds: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub revoked_actors: Vec<String>,
    #[serde(default)]
    pub authority_revoked: bool,
    #[serde(default)]
    pub require_actor: bool,
}

/// Query envelope for `observe.evidence_ref` RPC / CLI / HTTP.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvidenceRefQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<EvidenceRefRequest>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<EvidenceRefRequest>,
    #[serde(default)]
    pub authority: EvidenceRefAuthorityContext,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_repo_id: Option<String>,
    #[serde(default)]
    pub list_available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind_filter: Option<String>,
    #[serde(default = "default_catalog_limit")]
    pub limit: usize,
    /// Optional source-led provenance selector tracing an immutable commit + path
    /// back to recorded contributions, decisions, tasks, and historical proof (#2394).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_trace: Option<SourceProvenanceQuery>,
}

impl Default for EvidenceRefQuery {
    fn default() -> Self {
        Self {
            reference: None,
            references: Vec::new(),
            authority: EvidenceRefAuthorityContext::default(),
            expected_repo_id: None,
            list_available: false,
            kind_filter: None,
            limit: default_catalog_limit(),
            source_trace: None,
        }
    }
}

fn default_catalog_limit() -> usize {
    DEFAULT_CATALOG_LIMIT
}

/// Compact, portable logical reference handle (no full payload, no storage keys,
/// no secrets). Listing a handle never proves or authorizes anything.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EvidenceRefHandle {
    pub kind: String,
    pub subject_id: String,
    pub repo_id: String,
    pub scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_digest: Option<String>,
    pub provenance_class: String,
    pub status_hint: String,
    pub approx_full_bytes: usize,
    pub reference_is_not_authority: bool,
    pub reference_is_not_proof: bool,
}

/// Explicit applicability and epistemic provenance for a resolved reference.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EvidenceApplicability {
    pub reference_is_not_authority: bool,
    pub reference_is_not_proof: bool,
    pub accessible: bool,
    pub independently_applicable_proof: bool,
    pub applicable_to_current_candidate: bool,
    pub proof_basis: String,
    pub subject_class: String,
    pub provenance_class: String,
    pub observation_basis: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub governance_unchanged_from_predecessor: Option<bool>,
    pub rewritten_ref_detected: bool,
    pub shallow_history: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mismatch_reasons: Vec<String>,
}

/// Structured historical accepted-branch revision details (#2127).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HistoricalRevisionDetails {
    pub commit_sha: String,
    pub tree_sha: String,
    pub base_branch: String,
    pub on_accepted_default_branch: bool,
    pub is_current_head: bool,
    pub predecessor_commits: Vec<String>,
    pub history_complete: bool,
    pub shallow_clone: bool,
    pub governance_present: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub governance_blob_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub predecessor_governance_blob_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub governance_unchanged_from_predecessor: Option<bool>,
    pub governance_claims_count: usize,
    pub governance_receipt_present: bool,
    pub governance_receipt_matches_commit: bool,
    pub specs_manifest_present: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub specs_manifest_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by_accepted_tip: Option<String>,
    pub authorized_audience: String,
}

/// Byte budget and payload savings accounting for a resolved evidence reference.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ByteAccounting {
    pub full_source_bytes: usize,
    pub returned_bytes: usize,
    pub max_bytes_budget: usize,
    pub truncated: bool,
}

/// One resolved (or fail-closed denied/stale/superseded/partial/unavailable/unsupported)
/// logical evidence reference.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ResolvedEvidenceRef {
    pub kind: String,
    pub subject_id: String,
    pub repo_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_digest: Option<String>,
    pub status: EvidenceResolutionStatus,
    pub reason_code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_hint: Option<String>,
    pub reference_is_not_authority: bool,
    pub reference_is_not_proof: bool,
    pub applicability: EvidenceApplicability,
    pub compact_summary: String,
    pub metadata: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub excerpt: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub related_refs: Vec<EvidenceRefHandle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub historical: Option<HistoricalRevisionDetails>,
    pub byte_accounting: ByteAccounting,
    pub redaction_applied: bool,
}

/// Top-level read-only projection returned by `observe.evidence_ref`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EvidenceRefProjection {
    pub schema_version: String,
    pub projection_schema_version: String,
    pub read_only: bool,
    pub authoritative: bool,
    pub reference_is_not_authority: bool,
    pub reference_is_not_proof: bool,
    pub response_digest: String,
    pub response_digest_is_not_proof: bool,
    pub snapshot: ObservationSnapshot,
    pub overall_status: EvidenceResolutionStatus,
    pub resolutions: Vec<ResolvedEvidenceRef>,
    pub available_handles: Vec<EvidenceRefHandle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_provenance: Option<SourceProvenanceProjection>,
    pub batch_truncated: bool,
    pub local_support: String,
    pub cloud_support: String,
}

fn is_valid_sha256_digest(raw: &str) -> bool {
    let Some(hex) = raw.strip_prefix("sha256:") else {
        return false;
    };
    hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_safe_git_ref_token(raw: &str) -> bool {
    let s = raw.trim();
    if s.is_empty() || s.len() > 256 || s.starts_with('-') {
        return false;
    }
    if s.contains("..") || s.contains('\0') || s.contains('@') || s.contains(' ') {
        return false;
    }
    s.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-' | b'^' | b'~'))
}

fn contains_storage_key_or_traversal(subject_id: &str) -> bool {
    let trimmed = subject_id.trim();
    let lower = trimmed.to_ascii_lowercase();
    trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || trimmed.contains("..")
        || trimmed.contains('\\')
        || lower.contains(".decapod/data")
        || lower.contains("decapod.db")
        || lower.ends_with(".sqlite")
        || lower.ends_with(".sqlite3")
        || lower.ends_with("-wal")
        || lower.ends_with("-shm")
}

fn has_remote_uri_prefix(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    REMOTE_URI_PREFIXES.iter().any(|p| lower.starts_with(p))
}

fn bound_utf8_text(repo_root: &Path, raw: &str, max_bytes: usize) -> (String, bool, bool) {
    let (redacted, redaction_applied) =
        redact_provenance_text(repo_root, raw, max_bytes.saturating_add(1));
    if redacted.len() <= max_bytes {
        return (redacted, false, redaction_applied);
    }
    let mut end = max_bytes;
    while end > 0 && !redacted.is_char_boundary(end) {
        end -= 1;
    }
    (redacted[..end].to_string(), true, redaction_applied)
}

fn make_fail_closed_result(
    req: &EvidenceRefRequest,
    repo_id: &str,
    status: EvidenceResolutionStatus,
    reason_code: &str,
    summary: String,
    recovery_hint: Option<String>,
    budget: usize,
) -> ResolvedEvidenceRef {
    let returned_bytes = summary.len();
    ResolvedEvidenceRef {
        kind: req.kind.trim().to_string(),
        subject_id: req.subject_id.trim().to_string(),
        repo_id: repo_id.to_string(),
        scope: req.scope.clone(),
        revision: req.revision.clone(),
        content_digest: None,
        status,
        reason_code: reason_code.to_string(),
        recovery_hint,
        reference_is_not_authority: true,
        reference_is_not_proof: true,
        applicability: EvidenceApplicability {
            reference_is_not_authority: true,
            reference_is_not_proof: true,
            accessible: false,
            independently_applicable_proof: false,
            applicable_to_current_candidate: false,
            proof_basis: "denied_or_unavailable".to_string(),
            subject_class: "unknown".to_string(),
            provenance_class: "unavailable".to_string(),
            observation_basis: "fail_closed_gate".to_string(),
            governance_unchanged_from_predecessor: None,
            rewritten_ref_detected: false,
            shallow_history: false,
            mismatch_reasons: vec![reason_code.to_string()],
        },
        compact_summary: summary,
        metadata: json!({}),
        excerpt: None,
        related_refs: Vec::new(),
        historical: None,
        byte_accounting: ByteAccounting {
            full_source_bytes: 0,
            returned_bytes,
            max_bytes_budget: budget,
            truncated: false,
        },
        redaction_applied: false,
    }
}

fn check_scope_allowed(allowed_scopes: &[String], observed_scope: &str) -> bool {
    if allowed_scopes.is_empty() {
        return true;
    }
    allowed_scopes
        .iter()
        .any(|s| s.trim().eq_ignore_ascii_case(observed_scope.trim()))
}

fn parse_timestamp_epoch_secs(raw: &str) -> Option<i64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(epoch) = s.trim_end_matches('Z').parse::<i64>() {
        return Some(epoch);
    }
    // Parse RFC3339/ISO-8601 UTC prefix: YYYY-MM-DDTHH:MM:SS
    if s.len() >= 19 && s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-' {
        let y: i64 = s[0..4].parse().ok()?;
        let m: u32 = s[5..7].parse().ok()?;
        let d: u32 = s[8..10].parse().ok()?;
        let hh: i64 = s[11..13].parse().ok()?;
        let mm: i64 = s[14..16].parse().ok()?;
        let ss: i64 = s[17..19].parse().ok()?;
        if !(1..=12).contains(&m) || !(1..=31).contains(&d) || hh > 23 || mm > 59 || ss > 60 {
            return None;
        }
        // Howard Hinnant civil-to-days algorithm (days since 1970-01-01).
        let y_adj = if m <= 2 { y - 1 } else { y };
        let era = y_adj.div_euclid(400);
        let yoe = (y_adj - era * 400) as u64;
        let mp = if m > 2 { m - 3 } else { m + 9 } as u64;
        let doy = (153 * mp + 2) / 5 + (d as u64) - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        let days = era * 146_097 + (doe as i64) - 719_468;
        return Some(days * 86_400 + hh * 3_600 + mm * 60 + ss);
    }
    None
}

fn is_expired_iso_timestamp(expires_ts: &str, observed_at: &str) -> bool {
    let exp = expires_ts.trim();
    let obs = observed_at.trim();
    if exp.is_empty() || obs.is_empty() {
        return false;
    }
    if let (Some(e), Some(o)) = (
        parse_timestamp_epoch_secs(exp),
        parse_timestamp_epoch_secs(obs),
    ) {
        return e < o;
    }
    exp < obs
}

struct HandleMeta<'a> {
    revision: Option<String>,
    content_digest: Option<String>,
    provenance_class: &'a str,
    status_hint: &'a str,
    approx_full_bytes: usize,
}

fn make_handle(
    kind: EvidenceRefKind,
    subject_id: String,
    repo_id: &str,
    scope: String,
    meta: HandleMeta<'_>,
) -> EvidenceRefHandle {
    EvidenceRefHandle {
        kind: kind.as_str().to_string(),
        subject_id,
        repo_id: repo_id.to_string(),
        scope,
        revision: meta.revision,
        content_digest: meta.content_digest,
        provenance_class: meta.provenance_class.to_string(),
        status_hint: meta.status_hint.to_string(),
        approx_full_bytes: meta.approx_full_bytes,
        reference_is_not_authority: true,
        reference_is_not_proof: true,
    }
}

fn resolve_historical_revision(
    repo_root: &Path,
    snapshot: &ObservationSnapshot,
    req: &EvidenceRefRequest,
    authority: &EvidenceRefAuthorityContext,
    budget: usize,
) -> ResolvedEvidenceRef {
    let repo_id = &snapshot.repository.repo_id;
    let base_branch = &snapshot.repository.base_branch;
    let raw_target = req.subject_id.trim();

    if !is_safe_git_ref_token(raw_target) {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Denied,
            "INVALID_GIT_REFERENCE",
            "Rejected malformed or unsafe Git revision identifier.".to_string(),
            Some("Supply a valid 40-hex commit SHA or branch ref name.".to_string()),
            budget,
        );
    }

    if let Some(ref exp_ref) = req.expected_ref
        && !is_safe_git_ref_token(exp_ref)
    {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Denied,
            "INVALID_EXPECTED_REF",
            "Rejected malformed expected_ref identifier.".to_string(),
            Some("Supply a valid Git branch or tag ref name.".to_string()),
            budget,
        );
    }

    let shallow_clone =
        run_git_stdout_trimmed(repo_root, &["rev-parse", "--is-shallow-repository"])
            .map(|s| s.eq_ignore_ascii_case("true"))
            .unwrap_or(false);

    let Some(commit_sha) = run_git_stdout_trimmed(
        repo_root,
        &["rev-parse", "--verify", &format!("{raw_target}^{{commit}}")],
    ) else {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Unavailable,
            if shallow_clone {
                "SHALLOW_OR_MISSING_COMMIT"
            } else {
                "COMMIT_NOT_FOUND"
            },
            format!(
                "Revision '{}' could not be resolved in repository Git object store (shallow_clone={}).",
                raw_target, shallow_clone
            ),
            Some(
                "Verify the commit SHA exists locally or deepen the repository clone.".to_string(),
            ),
            budget,
        );
    };

    let Some(tree_sha) = run_git_stdout_trimmed(
        repo_root,
        &["rev-parse", "--verify", &format!("{commit_sha}^{{tree}}")],
    ) else {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Unavailable,
            "TREE_NOT_FOUND",
            format!("Commit '{commit_sha}' has no readable tree object."),
            None,
            budget,
        );
    };

    let accepted_tip = snapshot
        .baseline
        .remote_main_sha
        .clone()
        .or_else(|| snapshot.baseline.local_main_sha.clone())
        .or_else(|| {
            run_git_stdout_trimmed(
                repo_root,
                &[
                    "rev-parse",
                    "--verify",
                    &format!("{base_branch}^{{commit}}"),
                ],
            )
        });

    let on_accepted_default_branch = accepted_tip.as_deref().is_some_and(|tip| {
        tip == commit_sha
            || run_git_readonly(
                repo_root,
                &["merge-base", "--is-ancestor", &commit_sha, tip],
            )
            .is_some()
    });

    let is_current_head = snapshot.worktree.head_commit.as_deref() == Some(commit_sha.as_str());

    let parents_raw = run_git_stdout_trimmed(
        repo_root,
        &["rev-list", "--parents", "-n", "1", &commit_sha],
    )
    .unwrap_or_default();
    let predecessor_commits: Vec<String> = parents_raw
        .split_whitespace()
        .skip(1)
        .map(ToOwned::to_owned)
        .collect();

    let predecessor_reachable = predecessor_commits.iter().all(|p| {
        run_git_stdout_trimmed(repo_root, &["cat-file", "-t", p]).as_deref() == Some("commit")
    });
    let history_complete = !shallow_clone && predecessor_reachable;

    // Inspect historical `.decapod/governance.json` at this exact immutable commit.
    let gov_bytes = run_git_readonly(
        repo_root,
        &["show", &format!("{commit_sha}:{GOVERNANCE_PATH}")],
    );
    let governance_present = gov_bytes.is_some();
    let full_source_bytes = gov_bytes.as_ref().map_or(0, Vec::len);
    let governance_blob_sha256 = gov_bytes.as_ref().map(|b| sha256_hex(b));

    let pred_gov_bytes = predecessor_commits.first().and_then(|parent| {
        run_git_readonly(repo_root, &["show", &format!("{parent}:{GOVERNANCE_PATH}")])
    });
    let predecessor_governance_blob_sha256 = pred_gov_bytes.as_ref().map(|b| sha256_hex(b));
    let governance_unchanged_from_predecessor =
        match (&governance_blob_sha256, &predecessor_governance_blob_sha256) {
            (Some(cur), Some(prev)) => Some(cur == prev),
            (Some(_), None) if !predecessor_commits.is_empty() && predecessor_reachable => {
                Some(false)
            }
            _ => None,
        };

    let parsed_gov: Option<Value> = gov_bytes
        .as_ref()
        .and_then(|b| serde_json::from_slice::<Value>(b).ok());
    let governance_claims_count = parsed_gov
        .as_ref()
        .and_then(|v| v.get("claims"))
        .and_then(Value::as_object)
        .map_or(0, |m| m.len());
    let receipt_opt: Option<ValidationReceipt> = parsed_gov
        .as_ref()
        .and_then(|v| v.get("sections"))
        .and_then(|s| s.get("validation"))
        .and_then(|r| serde_json::from_value::<ValidationReceipt>(r.clone()).ok());
    let governance_receipt_present = receipt_opt.is_some();
    let governance_receipt_matches_commit = receipt_opt
        .as_ref()
        .is_some_and(|r| r.git_revision == commit_sha);

    let specs_manifest_bytes = run_git_readonly(
        repo_root,
        &[
            "show",
            &format!("{commit_sha}:{LOCAL_PROJECT_SPECS_MANIFEST}"),
        ],
    );
    let specs_manifest_present = specs_manifest_bytes.is_some();
    let specs_manifest_sha256 = specs_manifest_bytes.as_ref().map(|b| sha256_hex(b));

    let superseded_by_accepted_tip = if on_accepted_default_branch {
        accepted_tip
            .as_ref()
            .filter(|tip| tip.as_str() != commit_sha.as_str())
            .cloned()
    } else {
        None
    };

    // Determine rewritten ref, superseded ref, or digest mismatch.
    let mut status = EvidenceResolutionStatus::Resolved;
    let mut reason_code = "HISTORICAL_REVISION_RESOLVED".to_string();
    let mut mismatch_reasons = Vec::new();
    let mut rewritten_ref_detected = false;

    if let Some(ref pinned_rev) = req.revision {
        let pinned = pinned_rev.trim();
        if !is_safe_git_ref_token(pinned) {
            return make_fail_closed_result(
                req,
                repo_id,
                EvidenceResolutionStatus::Denied,
                "INVALID_REVISION_PIN",
                "Rejected malformed revision pin.".to_string(),
                None,
                budget,
            );
        }
        let resolved_pinned = run_git_stdout_trimmed(
            repo_root,
            &["rev-parse", "--verify", &format!("{pinned}^{{commit}}")],
        );
        match resolved_pinned {
            None => {
                rewritten_ref_detected = true;
                status = EvidenceResolutionStatus::Stale;
                reason_code = "REWRITTEN_OR_MISSING_PINNED_REVISION".to_string();
                mismatch_reasons.push("pinned_revision_absent_from_history".to_string());
            }
            Some(ref p_sha) if p_sha != &commit_sha => {
                let is_anc = run_git_readonly(
                    repo_root,
                    &["merge-base", "--is-ancestor", p_sha, &commit_sha],
                )
                .is_some();
                if is_anc {
                    status = EvidenceResolutionStatus::Superseded;
                    reason_code = "REF_ADVANCED_SUPERSEDED".to_string();
                    mismatch_reasons.push(format!(
                        "pinned_revision_{}_superseded_by_{}",
                        &p_sha[..p_sha.len().min(12)],
                        &commit_sha[..commit_sha.len().min(12)]
                    ));
                } else {
                    rewritten_ref_detected = true;
                    status = EvidenceResolutionStatus::Stale;
                    reason_code = "REWRITTEN_REF_DETECTED".to_string();
                    mismatch_reasons.push("pinned_revision_not_ancestor_of_target_ref".to_string());
                }
            }
            _ => {}
        }
    }

    if let Some(ref exp_ref) = req.expected_ref {
        if let Some(ref_tip) = run_git_stdout_trimmed(
            repo_root,
            &["rev-parse", "--verify", &format!("{exp_ref}^{{commit}}")],
        ) {
            let is_anc = ref_tip == commit_sha
                || run_git_readonly(
                    repo_root,
                    &["merge-base", "--is-ancestor", &commit_sha, &ref_tip],
                )
                .is_some();
            if !is_anc {
                rewritten_ref_detected = true;
                status = EvidenceResolutionStatus::Stale;
                reason_code = "REWRITTEN_REF_DETECTED".to_string();
                mismatch_reasons.push(format!("commit_not_ancestor_of_expected_ref:{exp_ref}"));
            }
        } else {
            status = EvidenceResolutionStatus::Unavailable;
            reason_code = "EXPECTED_REF_UNAVAILABLE".to_string();
            mismatch_reasons.push(format!("expected_ref_not_found:{exp_ref}"));
        }
    }

    if let Some(ref expected_digest) = req.content_digest {
        if !is_valid_sha256_digest(expected_digest) {
            return make_fail_closed_result(
                req,
                repo_id,
                EvidenceResolutionStatus::Denied,
                "INVALID_DIGEST_FORMAT",
                "Expected content_digest must be lowercase 'sha256:<64-hex>'.".to_string(),
                None,
                budget,
            );
        }
        if governance_blob_sha256.as_deref() != Some(expected_digest.as_str()) {
            status = EvidenceResolutionStatus::Stale;
            reason_code = "CONTENT_DIGEST_MISMATCH".to_string();
            mismatch_reasons.push("governance_blob_digest_mismatch".to_string());
        }
    }

    if status == EvidenceResolutionStatus::Resolved && !history_complete {
        status = EvidenceResolutionStatus::Partial;
        reason_code = "SHALLOW_HISTORY_PARTIAL".to_string();
        mismatch_reasons.push("shallow_or_incomplete_predecessor_history".to_string());
    }

    let subject_class = if on_accepted_default_branch {
        "historical_accepted_integration"
    } else if is_current_head {
        "active_candidate"
    } else {
        "non_accepted_commit"
    };

    let observation_basis = if on_accepted_default_branch {
        "accepted_default_branch_ancestor"
    } else if is_current_head {
        "active_worktree_head"
    } else {
        "unaccepted_local_git_object"
    };

    // Historical accepted integrations NEVER automatically satisfy current candidate proof!
    let applicable_to_current_candidate = is_current_head
        && status == EvidenceResolutionStatus::Resolved
        && governance_receipt_matches_commit;
    let independently_applicable_proof = false;
    let proof_basis = if rewritten_ref_detected || status == EvidenceResolutionStatus::Stale {
        "stale_or_mismatched"
    } else if on_accepted_default_branch && !is_current_head {
        "historical_not_applicable_to_candidate"
    } else if governance_receipt_matches_commit {
        "observed_verification"
    } else if governance_present {
        "recorded_claim_only"
    } else {
        "unverified"
    };

    let authorized_audience = authority
        .actor
        .as_deref()
        .filter(|a| !a.trim().is_empty())
        .map(|a| format!("local_reader:{a}"))
        .unwrap_or_else(|| "local_anonymous_readonly".to_string());

    let mut excerpt = None;
    let mut truncated = false;
    let mut redaction_applied = false;
    if req.include_excerpt
        && let Some(ref raw_bytes) = gov_bytes
    {
        let raw_text = String::from_utf8_lossy(raw_bytes);
        let (bounded, was_trunc, was_redacted) = bound_utf8_text(repo_root, &raw_text, budget);
        truncated = was_trunc;
        redaction_applied = was_redacted;
        excerpt = Some(bounded);
        if truncated && status == EvidenceResolutionStatus::Resolved {
            status = EvidenceResolutionStatus::Partial;
            reason_code = "EXCERPT_TRUNCATED_BY_BUDGET".to_string();
        }
    }

    let mut related_refs = Vec::new();
    if req.include_relations {
        for pred in predecessor_commits.iter().take(4) {
            related_refs.push(make_handle(
                EvidenceRefKind::HistoricalRevision,
                pred.clone(),
                repo_id,
                base_branch.clone(),
                HandleMeta {
                    revision: Some(pred.clone()),
                    content_digest: predecessor_governance_blob_sha256.clone(),
                    provenance_class: "observed_git_object",
                    status_hint: "predecessor_commit",
                    approx_full_bytes: pred_gov_bytes.as_ref().map_or(0, Vec::len),
                },
            ));
        }
        if let Some(ref tip) = superseded_by_accepted_tip {
            related_refs.push(make_handle(
                EvidenceRefKind::HistoricalRevision,
                tip.clone(),
                repo_id,
                base_branch.clone(),
                HandleMeta {
                    revision: Some(tip.clone()),
                    content_digest: None,
                    provenance_class: "observed_git_object",
                    status_hint: "accepted_branch_tip",
                    approx_full_bytes: 0,
                },
            ));
        }
    }

    let summary = format!(
        "{subject_class} commit={} tree={} on_base={} governance_present={} unchanged_from_predecessor={:?} claims={}",
        &commit_sha[..commit_sha.len().min(12)],
        &tree_sha[..tree_sha.len().min(12)],
        on_accepted_default_branch,
        governance_present,
        governance_unchanged_from_predecessor,
        governance_claims_count
    );

    let historical = HistoricalRevisionDetails {
        commit_sha: commit_sha.clone(),
        tree_sha: tree_sha.clone(),
        base_branch: base_branch.clone(),
        on_accepted_default_branch,
        is_current_head,
        predecessor_commits,
        history_complete,
        shallow_clone,
        governance_present,
        governance_blob_sha256: governance_blob_sha256.clone(),
        predecessor_governance_blob_sha256,
        governance_unchanged_from_predecessor,
        governance_claims_count,
        governance_receipt_present,
        governance_receipt_matches_commit,
        specs_manifest_present,
        specs_manifest_sha256,
        superseded_by_accepted_tip,
        authorized_audience,
    };

    let metadata = json!({
        "commit_sha": commit_sha,
        "tree_sha": tree_sha,
        "base_branch": base_branch,
        "on_accepted_default_branch": on_accepted_default_branch,
        "governance_claims_count": governance_claims_count,
        "governance_unchanged_from_predecessor": governance_unchanged_from_predecessor,
    });
    let returned_bytes = summary.len()
        + excerpt.as_ref().map_or(0, String::len)
        + serde_json::to_vec(&metadata).map_or(0, |v| v.len());

    ResolvedEvidenceRef {
        kind: EvidenceRefKind::HistoricalRevision.as_str().to_string(),
        subject_id: raw_target.to_string(),
        repo_id: repo_id.clone(),
        scope: Some(base_branch.clone()),
        revision: Some(commit_sha),
        content_digest: governance_blob_sha256,
        status,
        reason_code,
        recovery_hint: if status == EvidenceResolutionStatus::Resolved {
            None
        } else {
            Some("Inspect exact commit ancestry and validate candidate against current accepted target.".to_string())
        },
        reference_is_not_authority: true,
        reference_is_not_proof: true,
        applicability: EvidenceApplicability {
            reference_is_not_authority: true,
            reference_is_not_proof: true,
            accessible: status != EvidenceResolutionStatus::Unavailable,
            independently_applicable_proof,
            applicable_to_current_candidate,
            proof_basis: proof_basis.to_string(),
            subject_class: subject_class.to_string(),
            provenance_class: "observed_git_object".to_string(),
            observation_basis: observation_basis.to_string(),
            governance_unchanged_from_predecessor,
            rewritten_ref_detected,
            shallow_history: shallow_clone,
            mismatch_reasons,
        },
        compact_summary: summary,
        metadata,
        excerpt,
        related_refs,
        historical: Some(historical),
        byte_accounting: ByteAccounting {
            full_source_bytes,
            returned_bytes,
            max_bytes_budget: budget,
            truncated,
        },
        redaction_applied,
    }
}

fn resolve_governance_claim(
    repo_root: &Path,
    snapshot: &ObservationSnapshot,
    raw_gov: Option<&Value>,
    req: &EvidenceRefRequest,
    authority: &EvidenceRefAuthorityContext,
    budget: usize,
) -> ResolvedEvidenceRef {
    let repo_id = &snapshot.repository.repo_id;
    let id = req.subject_id.trim();

    let Some(gov_val) = raw_gov else {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Unavailable,
            "GOVERNANCE_DOC_UNAVAILABLE",
            "Governance document is absent or unreadable.".to_string(),
            Some("Initialize or restore .decapod/governance.json in the workspace.".to_string()),
            budget,
        );
    };

    if !check_scope_allowed(&authority.allowed_scopes, "governance")
        && !check_scope_allowed(&authority.allowed_scopes, "repo")
    {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Denied,
            "SCOPE_NOT_AUTHORIZED",
            "Caller authority does not permit governance claim scope.".to_string(),
            None,
            budget,
        );
    }

    let claim_val = gov_val
        .get("claims")
        .and_then(Value::as_object)
        .and_then(|m| m.get(id))
        .or_else(|| {
            gov_val
                .get("baseline")
                .and_then(|b| b.get("unresolved"))
                .and_then(Value::as_object)
                .and_then(|m| m.get(id))
        });

    let Some(claim) = claim_val else {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Unavailable,
            "GOVERNANCE_CLAIM_NOT_FOUND",
            format!("Governance claim '{id}' not found in active or baseline claims."),
            None,
            budget,
        );
    };

    let full_gov_bytes = serde_json::to_vec(gov_val).map_or(0, |v| v.len());
    let canonical_claim_bytes = serde_json::to_vec(claim).unwrap_or_default();
    let digest = sha256_hex(&canonical_claim_bytes);

    let mut status = EvidenceResolutionStatus::Resolved;
    let mut reason_code = "GOVERNANCE_CLAIM_RESOLVED".to_string();
    let mut mismatch_reasons = Vec::new();

    if let Some(ref expected_digest) = req.content_digest {
        if !is_valid_sha256_digest(expected_digest) {
            return make_fail_closed_result(
                req,
                repo_id,
                EvidenceResolutionStatus::Denied,
                "INVALID_DIGEST_FORMAT",
                "Expected content_digest must be lowercase 'sha256:<64-hex>'.".to_string(),
                None,
                budget,
            );
        }
        if expected_digest != &digest {
            status = EvidenceResolutionStatus::Stale;
            reason_code = "CONTENT_DIGEST_MISMATCH".to_string();
            mismatch_reasons.push("governance_claim_digest_mismatch".to_string());
        }
    }

    if let Some(ref expected_rev) = req.revision
        && snapshot.worktree.head_commit.as_deref() != Some(expected_rev.trim())
    {
        status = EvidenceResolutionStatus::Stale;
        reason_code = "REVISION_MISMATCH".to_string();
        mismatch_reasons.push("head_commit_mismatch".to_string());
    }

    let claim_status = claim
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let statement_raw = claim.get("statement").and_then(Value::as_str).unwrap_or("");
    let falsifier_raw = claim.get("falsifier").and_then(Value::as_str).unwrap_or("");
    let (statement, _, red1) = bound_utf8_text(repo_root, statement_raw, 512);
    let (falsifier, _, red2) = bound_utf8_text(repo_root, falsifier_raw, 512);
    let proof_refs: Vec<String> = claim
        .get("proof_refs")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .take(HARD_MAX_RELATIONS)
                .map(|s| redact_provenance_text(repo_root, s, 256).0)
                .collect()
        })
        .unwrap_or_default();

    let mut excerpt = None;
    let mut truncated = false;
    let mut red3 = false;
    if req.include_excerpt {
        let raw_json = serde_json::to_string_pretty(claim).unwrap_or_default();
        let (bounded, was_trunc, was_red) = bound_utf8_text(repo_root, &raw_json, budget);
        truncated = was_trunc;
        red3 = was_red;
        excerpt = Some(bounded);
        if truncated && status == EvidenceResolutionStatus::Resolved {
            status = EvidenceResolutionStatus::Partial;
            reason_code = "EXCERPT_TRUNCATED_BY_BUDGET".to_string();
        }
    }

    let metadata = json!({
        "claim_id": id,
        "claim_status": claim_status,
        "statement": statement,
        "falsifier": falsifier,
        "proof_refs_count": proof_refs.len(),
        "proof_refs": proof_refs,
    });
    let summary = format!("governance_claim[{id}] status={claim_status}: {statement}");
    let returned_bytes = summary.len()
        + excerpt.as_ref().map_or(0, String::len)
        + serde_json::to_vec(&metadata).map_or(0, |v| v.len());

    ResolvedEvidenceRef {
        kind: EvidenceRefKind::GovernanceClaim.as_str().to_string(),
        subject_id: id.to_string(),
        repo_id: repo_id.clone(),
        scope: Some("governance".to_string()),
        revision: snapshot.worktree.head_commit.clone(),
        content_digest: Some(digest),
        status,
        reason_code,
        recovery_hint: None,
        reference_is_not_authority: true,
        reference_is_not_proof: true,
        applicability: EvidenceApplicability {
            reference_is_not_authority: true,
            reference_is_not_proof: true,
            accessible: true,
            independently_applicable_proof: false,
            applicable_to_current_candidate: status == EvidenceResolutionStatus::Resolved,
            proof_basis: "recorded_claim_only".to_string(),
            subject_class: "active_candidate".to_string(),
            provenance_class: "recorded_governance_claim".to_string(),
            observation_basis: "governance_json_readonly".to_string(),
            governance_unchanged_from_predecessor: None,
            rewritten_ref_detected: false,
            shallow_history: false,
            mismatch_reasons,
        },
        compact_summary: summary,
        metadata,
        excerpt,
        related_refs: Vec::new(),
        historical: None,
        byte_accounting: ByteAccounting {
            full_source_bytes: full_gov_bytes,
            returned_bytes,
            max_bytes_budget: budget,
            truncated,
        },
        redaction_applied: red1 || red2 || red3,
    }
}

fn resolve_validation_receipt(
    repo_root: &Path,
    snapshot: &ObservationSnapshot,
    raw_gov: Option<&Value>,
    req: &EvidenceRefRequest,
    budget: usize,
) -> ResolvedEvidenceRef {
    let repo_id = &snapshot.repository.repo_id;
    let id = req.subject_id.trim();

    let Some(gov_val) = raw_gov else {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Unavailable,
            "GOVERNANCE_DOC_UNAVAILABLE",
            "Governance document is absent; validation receipt unavailable.".to_string(),
            None,
            budget,
        );
    };

    let Some(val_section) = gov_val.get("sections").and_then(|s| s.get("validation")) else {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Unavailable,
            "VALIDATION_RECEIPT_ABSENT",
            "No validation receipt recorded in .decapod/governance.json.".to_string(),
            Some("Run `decapod validate` on the committed candidate.".to_string()),
            budget,
        );
    };

    let Ok(receipt) = serde_json::from_value::<ValidationReceipt>(val_section.clone()) else {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Unavailable,
            "VALIDATION_RECEIPT_MALFORMED",
            "Recorded validation section could not be parsed as ValidationReceipt.".to_string(),
            None,
            budget,
        );
    };

    // Allow subject_id "latest" / "current" or exact receipt_hash / git_revision match.
    let id_matches = id == "latest"
        || id == "current"
        || id == receipt.receipt_hash
        || id == receipt.git_revision;
    if !id_matches {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Unavailable,
            "VALIDATION_RECEIPT_NOT_FOUND",
            format!("Validation receipt '{id}' does not match recorded receipt."),
            None,
            budget,
        );
    }

    let full_gov_bytes = serde_json::to_vec(gov_val).map_or(0, |v| v.len());
    let receipt_bytes = serde_json::to_vec(val_section).unwrap_or_default();
    let digest = sha256_hex(&receipt_bytes);
    let head_commit = snapshot.worktree.head_commit.as_deref();
    let stale_vs_head = head_commit.is_some_and(|h| h != receipt.git_revision.as_str());

    let mut status = EvidenceResolutionStatus::Resolved;
    let mut reason_code = "VALIDATION_RECEIPT_RESOLVED".to_string();
    let mut mismatch_reasons = Vec::new();

    if stale_vs_head {
        status = EvidenceResolutionStatus::Stale;
        reason_code = "RECEIPT_STALE_VS_HEAD".to_string();
        mismatch_reasons.push("receipt_commit_does_not_match_current_head".to_string());
    }

    if let Some(ref expected_rev) = req.revision
        && receipt.git_revision != expected_rev.trim()
    {
        status = EvidenceResolutionStatus::Stale;
        reason_code = "REVISION_MISMATCH".to_string();
        mismatch_reasons.push("receipt_commit_mismatch_with_requested_revision".to_string());
    }

    if let Some(ref expected_digest) = req.content_digest {
        if !is_valid_sha256_digest(expected_digest) {
            return make_fail_closed_result(
                req,
                repo_id,
                EvidenceResolutionStatus::Denied,
                "INVALID_DIGEST_FORMAT",
                "Expected content_digest must be lowercase 'sha256:<64-hex>'.".to_string(),
                None,
                budget,
            );
        }
        if expected_digest != &digest {
            status = EvidenceResolutionStatus::Stale;
            reason_code = "CONTENT_DIGEST_MISMATCH".to_string();
            mismatch_reasons.push("receipt_digest_mismatch".to_string());
        }
    }

    let mut excerpt = None;
    let mut truncated = false;
    let mut redaction_applied = false;
    if req.include_excerpt {
        let raw_json = serde_json::to_string_pretty(val_section).unwrap_or_default();
        let (bounded, was_trunc, was_red) = bound_utf8_text(repo_root, &raw_json, budget);
        truncated = was_trunc;
        redaction_applied = was_red;
        excerpt = Some(bounded);
        if truncated && status == EvidenceResolutionStatus::Resolved {
            status = EvidenceResolutionStatus::Partial;
            reason_code = "EXCERPT_TRUNCATED_BY_BUDGET".to_string();
        }
    }

    let metadata = json!({
        "receipt_hash": receipt.receipt_hash,
        "git_revision": receipt.git_revision,
        "decapod_release": receipt.decapod_release,
        "status": receipt.status,
        "pass_count": receipt.pass_count,
        "fail_count": receipt.fail_count,
        "stale_vs_head": stale_vs_head,
    });
    let summary = format!(
        "validation_receipt[{}] commit={} status={} stale_vs_head={}",
        &receipt.receipt_hash[..receipt.receipt_hash.len().min(19)],
        &receipt.git_revision[..receipt.git_revision.len().min(12)],
        receipt.status,
        stale_vs_head
    );
    let returned_bytes = summary.len()
        + excerpt.as_ref().map_or(0, String::len)
        + serde_json::to_vec(&metadata).map_or(0, |v| v.len());

    ResolvedEvidenceRef {
        kind: EvidenceRefKind::ValidationReceipt.as_str().to_string(),
        subject_id: id.to_string(),
        repo_id: repo_id.clone(),
        scope: Some("governance".to_string()),
        revision: Some(receipt.git_revision),
        content_digest: Some(digest),
        status,
        reason_code,
        recovery_hint: if stale_vs_head {
            Some("Re-run `decapod validate` against current HEAD.".to_string())
        } else {
            None
        },
        reference_is_not_authority: true,
        reference_is_not_proof: true,
        applicability: EvidenceApplicability {
            reference_is_not_authority: true,
            reference_is_not_proof: true,
            accessible: true,
            independently_applicable_proof: false,
            applicable_to_current_candidate: !stale_vs_head
                && status == EvidenceResolutionStatus::Resolved,
            proof_basis: if stale_vs_head {
                "stale_or_mismatched".to_string()
            } else {
                "observed_verification".to_string()
            },
            subject_class: "active_candidate".to_string(),
            provenance_class: "observed_verification_receipt".to_string(),
            observation_basis: "governance_json_readonly".to_string(),
            governance_unchanged_from_predecessor: None,
            rewritten_ref_detected: false,
            shallow_history: false,
            mismatch_reasons,
        },
        compact_summary: summary,
        metadata,
        excerpt,
        related_refs: Vec::new(),
        historical: None,
        byte_accounting: ByteAccounting {
            full_source_bytes: full_gov_bytes,
            returned_bytes,
            max_bytes_budget: budget,
            truncated,
        },
        redaction_applied,
    }
}

fn resolve_source_anchor_ref(
    repo_root: &Path,
    snapshot: &ObservationSnapshot,
    req: &EvidenceRefRequest,
    budget: usize,
) -> ResolvedEvidenceRef {
    let repo_id = &snapshot.repository.repo_id;
    let raw_path = req.subject_id.trim();

    if is_secret_sensitive_path(raw_path) {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Denied,
            "SECRET_PATH_DENIED",
            format!("Path '{raw_path}' is secret-sensitive and denied for readback."),
            None,
            budget,
        );
    }

    let (rel_path, full_path) = match validate_repo_bounded_path(repo_root, raw_path) {
        Ok(pair) => pair,
        Err(err) => {
            return make_fail_closed_result(
                req,
                repo_id,
                EvidenceResolutionStatus::Denied,
                "BOUNDARY_VIOLATION",
                format!("Source anchor path rejected: {err}"),
                None,
                budget,
            );
        }
    };

    if !full_path.exists() {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Unavailable,
            "SOURCE_FILE_NOT_FOUND",
            format!("Source file '{rel_path}' does not exist in workspace."),
            None,
            budget,
        );
    }

    let full_source_bytes = std::fs::symlink_metadata(&full_path)
        .map(|m| m.len() as usize)
        .unwrap_or(0);

    let anchor = match read_source_anchor(
        repo_root,
        snapshot,
        &rel_path,
        req.start_line.max(1),
        req.end_line,
        budget,
    ) {
        Ok(a) => a,
        Err(err) => {
            let msg = err.to_string();
            let status = if msg.contains("DENIED") || msg.contains("BOUNDARY") {
                EvidenceResolutionStatus::Denied
            } else {
                EvidenceResolutionStatus::Unavailable
            };
            return make_fail_closed_result(
                req,
                repo_id,
                status,
                "SOURCE_ANCHOR_READ_FAILED",
                msg,
                None,
                budget,
            );
        }
    };

    let mut status = EvidenceResolutionStatus::Resolved;
    let mut reason_code = "SOURCE_ANCHOR_RESOLVED".to_string();
    let mut mismatch_reasons = Vec::new();

    if anchor.stale {
        status = EvidenceResolutionStatus::Stale;
        reason_code = "SOURCE_MODIFIED_CONCURRENTLY".to_string();
        if let Some(ref r) = anchor.stale_reason {
            mismatch_reasons.push(r.clone());
        }
    }

    if let Some(ref expected_digest) = req.content_digest {
        if !is_valid_sha256_digest(expected_digest) {
            return make_fail_closed_result(
                req,
                repo_id,
                EvidenceResolutionStatus::Denied,
                "INVALID_DIGEST_FORMAT",
                "Expected content_digest must be lowercase 'sha256:<64-hex>'.".to_string(),
                None,
                budget,
            );
        }
        if expected_digest != &anchor.file_sha256 && expected_digest != &anchor.slice_sha256 {
            status = EvidenceResolutionStatus::Stale;
            reason_code = "CONTENT_DIGEST_MISMATCH".to_string();
            mismatch_reasons.push("source_anchor_digest_mismatch".to_string());
        }
    }

    if status == EvidenceResolutionStatus::Resolved && anchor.truncated && req.include_excerpt {
        status = EvidenceResolutionStatus::Partial;
        reason_code = "EXCERPT_TRUNCATED_BY_BUDGET".to_string();
    }

    let excerpt = if req.include_excerpt {
        Some(anchor.content.clone())
    } else {
        None
    };

    let metadata = json!({
        "path": anchor.path,
        "start_line": anchor.start_line,
        "end_line": anchor.end_line,
        "total_lines": anchor.total_lines,
        "file_sha256": anchor.file_sha256,
        "slice_sha256": anchor.slice_sha256,
        "truncated": anchor.truncated,
    });
    let summary = format!(
        "source_anchor[{}:{}-{}] file_sha256={}",
        anchor.path,
        anchor.start_line,
        anchor.end_line,
        &anchor.file_sha256[..anchor.file_sha256.len().min(19)]
    );
    let returned_bytes = summary.len()
        + excerpt.as_ref().map_or(0, String::len)
        + serde_json::to_vec(&metadata).map_or(0, |v| v.len());

    ResolvedEvidenceRef {
        kind: EvidenceRefKind::SourceAnchor.as_str().to_string(),
        subject_id: anchor.path,
        repo_id: repo_id.clone(),
        scope: Some("workspace".to_string()),
        revision: snapshot.worktree.head_commit.clone(),
        content_digest: Some(anchor.file_sha256),
        status,
        reason_code,
        recovery_hint: if status == EvidenceResolutionStatus::Stale {
            Some("Re-read current source anchor with updated file_sha256.".to_string())
        } else {
            None
        },
        reference_is_not_authority: true,
        reference_is_not_proof: true,
        applicability: EvidenceApplicability {
            reference_is_not_authority: true,
            reference_is_not_proof: true,
            accessible: true,
            independently_applicable_proof: false,
            applicable_to_current_candidate: status == EvidenceResolutionStatus::Resolved,
            proof_basis: "reference_listing_only".to_string(),
            subject_class: "workspace_source".to_string(),
            provenance_class: "observed_git_object".to_string(),
            observation_basis: "workspace_source_anchor_readonly".to_string(),
            governance_unchanged_from_predecessor: None,
            rewritten_ref_detected: false,
            shallow_history: false,
            mismatch_reasons,
        },
        compact_summary: summary,
        metadata,
        excerpt,
        related_refs: Vec::new(),
        historical: None,
        byte_accounting: ByteAccounting {
            full_source_bytes,
            returned_bytes,
            max_bytes_budget: budget,
            truncated: anchor.truncated && req.include_excerpt,
        },
        redaction_applied: anchor.redacted,
    }
}

struct ResolveCtx<'a> {
    repo_root: &'a Path,
    snapshot: &'a ObservationSnapshot,
    raw_gov: Option<&'a Value>,
    conn_opt: Option<&'a Connection>,
    db_err: Option<&'a str>,
    authority: &'a EvidenceRefAuthorityContext,
}

struct SqliteItemDraft<'a> {
    kind: EvidenceRefKind,
    observed_scope: &'a str,
    observed_revision: Option<String>,
    raw_payload_text: &'a str,
    summary_text: String,
    metadata: Value,
    related_refs: Vec<EvidenceRefHandle>,
    proof_basis: &'a str,
    provenance_class: &'a str,
    initial_status: EvidenceResolutionStatus,
    initial_reason: &'a str,
    mismatch_reasons: Vec<String>,
}

fn resolve_sqlite_record(
    ctx: &ResolveCtx<'_>,
    kind: EvidenceRefKind,
    req: &EvidenceRefRequest,
    budget: usize,
) -> ResolvedEvidenceRef {
    let repo_id = &ctx.snapshot.repository.repo_id;
    let id = req.subject_id.trim();

    let Some(conn) = ctx.conn_opt else {
        let msg = ctx.db_err.map_or_else(
            || "Canonical SQLite datastore is absent; record unavailable.".to_string(),
            |e| format!("Canonical SQLite datastore unavailable (read-only lock/error): {e}"),
        );
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Unavailable,
            "SQLITE_UNAVAILABLE",
            msg,
            Some("Retry after concurrent writer releases the datastore lock.".to_string()),
            budget,
        );
    };

    match kind {
        EvidenceRefKind::Claim => resolve_sqlite_claim(ctx, conn, req, budget, id),
        EvidenceRefKind::ProofEvent => resolve_sqlite_proof_event(ctx, conn, req, budget, id),
        EvidenceRefKind::Decision => resolve_sqlite_decision(ctx, conn, req, budget, id),
        EvidenceRefKind::Knowledge => resolve_sqlite_knowledge(ctx, conn, req, budget, id),
        EvidenceRefKind::FederationNode => resolve_sqlite_node(ctx, conn, req, budget, id),
        EvidenceRefKind::Task => resolve_sqlite_task(ctx, conn, req, budget, id),
        _ => make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Unsupported,
            "UNSUPPORTED_KIND",
            format!("Kind '{}' is not backed by SQLite.", req.kind),
            None,
            budget,
        ),
    }
}

fn finalize_sqlite_item(
    ctx: &ResolveCtx<'_>,
    req: &EvidenceRefRequest,
    budget: usize,
    mut draft: SqliteItemDraft<'_>,
) -> ResolvedEvidenceRef {
    let repo_root = ctx.repo_root;
    let snapshot = ctx.snapshot;
    let authority = ctx.authority;
    let repo_id = &snapshot.repository.repo_id;
    let id = req.subject_id.trim();

    if let Some(ref req_scope) = req.scope
        && !req_scope.trim().is_empty()
        && !req_scope
            .trim()
            .eq_ignore_ascii_case(draft.observed_scope.trim())
    {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Denied,
            "SCOPE_MISMATCH",
            format!(
                "Requested scope '{}' does not match record scope '{}'.",
                req_scope.trim(),
                draft.observed_scope
            ),
            None,
            budget,
        );
    }

    if !check_scope_allowed(&authority.allowed_scopes, draft.observed_scope) {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Denied,
            "SCOPE_NOT_AUTHORIZED",
            format!(
                "Caller authority does not permit scope '{}'.",
                draft.observed_scope
            ),
            None,
            budget,
        );
    }

    let full_source_bytes = draft.raw_payload_text.len();
    let digest = sha256_hex(draft.raw_payload_text.as_bytes());
    let mut status = draft.initial_status;
    let mut reason_code = draft.initial_reason.to_string();

    if let Some(ref expected_rev) = req.revision
        && draft.observed_revision.as_deref() != Some(expected_rev.trim())
    {
        if status == EvidenceResolutionStatus::Resolved {
            status = EvidenceResolutionStatus::Stale;
            reason_code = "REVISION_MISMATCH".to_string();
        }
        draft
            .mismatch_reasons
            .push("record_revision_mismatch".to_string());
    }

    if let Some(ref expected_digest) = req.content_digest {
        if !is_valid_sha256_digest(expected_digest) {
            return make_fail_closed_result(
                req,
                repo_id,
                EvidenceResolutionStatus::Denied,
                "INVALID_DIGEST_FORMAT",
                "Expected content_digest must be lowercase 'sha256:<64-hex>'.".to_string(),
                None,
                budget,
            );
        }
        if expected_digest != &digest {
            if status == EvidenceResolutionStatus::Resolved {
                status = EvidenceResolutionStatus::Stale;
                reason_code = "CONTENT_DIGEST_MISMATCH".to_string();
            }
            draft
                .mismatch_reasons
                .push("record_content_digest_mismatch".to_string());
        }
    }

    let (summary_redacted, _, red_summary) = bound_utf8_text(repo_root, &draft.summary_text, 512);
    let mut excerpt = None;
    let mut truncated = false;
    let mut red_excerpt = false;
    if req.include_excerpt {
        let (bounded, was_trunc, was_red) =
            bound_utf8_text(repo_root, draft.raw_payload_text, budget);
        truncated = was_trunc;
        red_excerpt = was_red;
        excerpt = Some(bounded);
        if truncated && status == EvidenceResolutionStatus::Resolved {
            status = EvidenceResolutionStatus::Partial;
            reason_code = "EXCERPT_TRUNCATED_BY_BUDGET".to_string();
        }
    }

    if status == EvidenceResolutionStatus::Resolved && snapshot.consistency.partial_read {
        status = EvidenceResolutionStatus::Partial;
        reason_code = "SNAPSHOT_PARTIAL_READ".to_string();
        draft
            .mismatch_reasons
            .push("observation_snapshot_partial_read".to_string());
    }

    let returned_bytes = summary_redacted.len()
        + excerpt.as_ref().map_or(0, String::len)
        + serde_json::to_vec(&draft.metadata).map_or(0, |v| v.len());

    ResolvedEvidenceRef {
        kind: draft.kind.as_str().to_string(),
        subject_id: id.to_string(),
        repo_id: repo_id.clone(),
        scope: Some(draft.observed_scope.to_string()),
        revision: draft.observed_revision,
        content_digest: Some(digest),
        status,
        reason_code,
        recovery_hint: if status == EvidenceResolutionStatus::Resolved {
            None
        } else {
            Some(
                "Re-query current handle or inspect related_refs for superseding record."
                    .to_string(),
            )
        },
        reference_is_not_authority: true,
        reference_is_not_proof: true,
        applicability: EvidenceApplicability {
            reference_is_not_authority: true,
            reference_is_not_proof: true,
            accessible: true,
            independently_applicable_proof: false,
            applicable_to_current_candidate: status == EvidenceResolutionStatus::Resolved,
            proof_basis: if matches!(
                status,
                EvidenceResolutionStatus::Stale | EvidenceResolutionStatus::Superseded
            ) {
                "stale_or_mismatched".to_string()
            } else {
                draft.proof_basis.to_string()
            },
            subject_class: "sqlite_record".to_string(),
            provenance_class: draft.provenance_class.to_string(),
            observation_basis: "sqlite_readonly_query_only".to_string(),
            governance_unchanged_from_predecessor: None,
            rewritten_ref_detected: false,
            shallow_history: false,
            mismatch_reasons: draft.mismatch_reasons,
        },
        compact_summary: summary_redacted,
        metadata: draft.metadata,
        excerpt,
        related_refs: draft.related_refs,
        historical: None,
        byte_accounting: ByteAccounting {
            full_source_bytes,
            returned_bytes,
            max_bytes_budget: budget,
            truncated,
        },
        redaction_applied: red_summary || red_excerpt,
    }
}

fn resolve_sqlite_claim(
    ctx: &ResolveCtx<'_>,
    conn: &Connection,
    req: &EvidenceRefRequest,
    budget: usize,
    id: &str,
) -> ResolvedEvidenceRef {
    let repo_root = ctx.repo_root;
    let repo_id = &ctx.snapshot.repository.repo_id;
    let row: Option<(String, String, String, Option<String>, String)> = conn
        .query_row(
            "SELECT id, subject, kind, provenance, created_at FROM claims WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .ok();
    let Some((cid, subject, ckind, provenance, created_at)) = row else {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Unavailable,
            "CLAIM_NOT_FOUND",
            format!("Claim '{id}' not found in canonical claims table."),
            None,
            budget,
        );
    };

    let mut related_refs = Vec::new();
    let mut latest_result: Option<String> = None;
    if req.include_relations
        && let Ok(mut stmt) = conn.prepare(
            "SELECT event_id, ts, surface, result FROM proof_events WHERE claim_id = ?1 ORDER BY ts DESC LIMIT 16",
        )
        && let Ok(rows) = stmt.query_map([&cid], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })
    {
        for (ev_id, ts, surface, result) in rows.flatten() {
            if latest_result.is_none() {
                latest_result = Some(result.clone());
            }
            related_refs.push(make_handle(
                EvidenceRefKind::ProofEvent,
                ev_id,
                repo_id,
                "health".to_string(),
                HandleMeta {
                    revision: Some(ts),
                    content_digest: None,
                    provenance_class: "observed_sqlite_row",
                    status_hint: &format!("{surface}:{result}"),
                    approx_full_bytes: 0,
                },
            ));
        }
    }

    let (subject_clean, _) = redact_provenance_text(repo_root, &subject, 512);
    let prov_clean = provenance
        .as_deref()
        .map(|p| redact_provenance_text(repo_root, p, 512).0);
    let raw_payload = json!({
        "id": cid,
        "subject": subject_clean,
        "claim_kind": ckind,
        "provenance": prov_clean,
        "created_at": created_at,
        "latest_proof_result": latest_result,
    })
    .to_string();
    let metadata = json!({
        "claim_id": cid,
        "subject": subject_clean,
        "claim_kind": ckind,
        "provenance": prov_clean,
        "created_at": created_at,
        "latest_proof_result": latest_result,
    });
    let summary = format!("claim[{cid}] kind={ckind} subject={subject_clean}");

    finalize_sqlite_item(
        ctx,
        req,
        budget,
        SqliteItemDraft {
            kind: EvidenceRefKind::Claim,
            observed_scope: "health",
            observed_revision: Some(created_at),
            raw_payload_text: &raw_payload,
            summary_text: summary,
            metadata,
            related_refs,
            proof_basis: "recorded_claim_only",
            provenance_class: "observed_sqlite_row",
            initial_status: EvidenceResolutionStatus::Resolved,
            initial_reason: "CLAIM_RESOLVED",
            mismatch_reasons: Vec::new(),
        },
    )
}

fn resolve_sqlite_proof_event(
    ctx: &ResolveCtx<'_>,
    conn: &Connection,
    req: &EvidenceRefRequest,
    budget: usize,
    id: &str,
) -> ResolvedEvidenceRef {
    let repo_id = &ctx.snapshot.repository.repo_id;
    let row: Option<(String, String, String, String, String, i64)> = conn
        .query_row(
            "SELECT event_id, claim_id, ts, surface, result, sla_seconds FROM proof_events WHERE event_id = ?1",
            [id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .ok();
    let Some((event_id, claim_id, ts, surface, result, sla_seconds)) = row else {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Unavailable,
            "PROOF_EVENT_NOT_FOUND",
            format!("Proof event '{id}' not found in canonical proof_events table."),
            None,
            budget,
        );
    };

    let mut related_refs = Vec::new();
    if req.include_relations {
        related_refs.push(make_handle(
            EvidenceRefKind::Claim,
            claim_id.clone(),
            repo_id,
            "health".to_string(),
            HandleMeta {
                revision: None,
                content_digest: None,
                provenance_class: "observed_sqlite_row",
                status_hint: "parent_claim",
                approx_full_bytes: 0,
            },
        ));
    }

    let raw_payload = json!({
        "event_id": event_id,
        "claim_id": claim_id,
        "ts": ts,
        "surface": surface,
        "result": result,
        "sla_seconds": sla_seconds,
    })
    .to_string();
    let metadata = json!({
        "event_id": event_id,
        "claim_id": claim_id,
        "ts": ts,
        "surface": surface,
        "result": result,
        "sla_seconds": sla_seconds,
    });
    let summary =
        format!("proof_event[{event_id}] claim={claim_id} surface={surface} result={result}");

    finalize_sqlite_item(
        ctx,
        req,
        budget,
        SqliteItemDraft {
            kind: EvidenceRefKind::ProofEvent,
            observed_scope: "health",
            observed_revision: Some(ts),
            raw_payload_text: &raw_payload,
            summary_text: summary,
            metadata,
            related_refs,
            proof_basis: "observed_verification",
            provenance_class: "observed_sqlite_row",
            initial_status: EvidenceResolutionStatus::Resolved,
            initial_reason: "PROOF_EVENT_RESOLVED",
            mismatch_reasons: Vec::new(),
        },
    )
}

struct DecisionRow {
    id: String,
    tree_id: String,
    question_id: String,
    question_text: String,
    chosen_value: String,
    chosen_label: String,
    rationale: String,
    federation_node_id: Option<String>,
    created_at: String,
    actor: String,
}

fn resolve_sqlite_decision(
    ctx: &ResolveCtx<'_>,
    conn: &Connection,
    req: &EvidenceRefRequest,
    budget: usize,
    id: &str,
) -> ResolvedEvidenceRef {
    let repo_root = ctx.repo_root;
    let repo_id = &ctx.snapshot.repository.repo_id;
    let row: Option<DecisionRow> = conn
        .query_row(
            "SELECT id, tree_id, question_id, question_text, chosen_value, chosen_label, COALESCE(rationale, ''), federation_node_id, created_at, actor FROM decisions WHERE id = ?1",
            [id],
            |r| {
                Ok(DecisionRow {
                    id: r.get(0)?,
                    tree_id: r.get(1)?,
                    question_id: r.get(2)?,
                    question_text: r.get(3)?,
                    chosen_value: r.get(4)?,
                    chosen_label: r.get(5)?,
                    rationale: r.get(6)?,
                    federation_node_id: r.get(7)?,
                    created_at: r.get(8)?,
                    actor: r.get(9)?,
                })
            },
        )
        .ok();
    let Some(DecisionRow {
        id: did,
        tree_id,
        question_id,
        question_text,
        chosen_value,
        chosen_label,
        rationale,
        federation_node_id,
        created_at,
        actor,
    }) = row
    else {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Unavailable,
            "DECISION_NOT_FOUND",
            format!("Decision '{id}' not found in canonical decisions table."),
            None,
            budget,
        );
    };

    let mut related_refs = Vec::new();
    if req.include_relations
        && let Some(ref node_id) = federation_node_id
        && !node_id.trim().is_empty()
    {
        related_refs.push(make_handle(
            EvidenceRefKind::FederationNode,
            node_id.clone(),
            repo_id,
            "repo".to_string(),
            HandleMeta {
                revision: None,
                content_digest: None,
                provenance_class: "observed_sqlite_row",
                status_hint: "linked_federation_node",
                approx_full_bytes: 0,
            },
        ));
    }

    let (q_clean, _) = redact_provenance_text(repo_root, &question_text, 256);
    let (rat_clean, _) = redact_provenance_text(repo_root, &rationale, 512);
    let raw_payload = json!({
        "id": did,
        "tree_id": tree_id,
        "question_id": question_id,
        "question_text": q_clean,
        "chosen_value": chosen_value,
        "chosen_label": chosen_label,
        "rationale": rat_clean,
        "created_at": created_at,
        "actor": actor,
    })
    .to_string();
    let metadata = json!({
        "decision_id": did,
        "tree_id": tree_id,
        "question_id": question_id,
        "chosen_value": chosen_value,
        "chosen_label": chosen_label,
        "created_at": created_at,
        "actor": actor,
    });
    let summary = format!("decision[{did}] {question_id} -> {chosen_label} ({chosen_value})");

    finalize_sqlite_item(
        ctx,
        req,
        budget,
        SqliteItemDraft {
            kind: EvidenceRefKind::Decision,
            observed_scope: "decide",
            observed_revision: Some(created_at),
            raw_payload_text: &raw_payload,
            summary_text: summary,
            metadata,
            related_refs,
            proof_basis: "recorded_claim_only",
            provenance_class: "observed_sqlite_row",
            initial_status: EvidenceResolutionStatus::Resolved,
            initial_reason: "DECISION_RESOLVED",
            mismatch_reasons: Vec::new(),
        },
    )
}

struct KnowledgeRow {
    id: String,
    title: String,
    content: String,
    provenance: String,
    claim_id: Option<String>,
    scope: String,
    status: String,
    supersedes_id: Option<String>,
    expires_ts: Option<String>,
    created_at: String,
    updated_at: Option<String>,
}

fn resolve_sqlite_knowledge(
    ctx: &ResolveCtx<'_>,
    conn: &Connection,
    req: &EvidenceRefRequest,
    budget: usize,
    id: &str,
) -> ResolvedEvidenceRef {
    let repo_root = ctx.repo_root;
    let snapshot = ctx.snapshot;
    let repo_id = &snapshot.repository.repo_id;
    let row: Option<KnowledgeRow> = conn
        .query_row(
            "SELECT id, title, content, provenance, claim_id, scope, status, supersedes_id, expires_ts, created_at, updated_at FROM knowledge WHERE id = ?1",
            [id],
            |r| {
                Ok(KnowledgeRow {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    content: r.get(2)?,
                    provenance: r.get(3)?,
                    claim_id: r.get(4)?,
                    scope: r.get(5)?,
                    status: r.get(6)?,
                    supersedes_id: r.get(7)?,
                    expires_ts: r.get(8)?,
                    created_at: r.get(9)?,
                    updated_at: r.get(10)?,
                })
            },
        )
        .ok();
    let Some(KnowledgeRow {
        id: kid,
        title,
        content,
        provenance,
        claim_id,
        scope,
        status: kstatus,
        supersedes_id,
        expires_ts,
        created_at,
        updated_at,
    }) = row
    else {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Unavailable,
            "KNOWLEDGE_NOT_FOUND",
            format!("Knowledge record '{id}' not found in canonical knowledge table."),
            None,
            budget,
        );
    };

    // Check if another active knowledge record explicitly supersedes this ID.
    let superseded_by: Option<String> = conn
        .query_row(
            "SELECT id FROM knowledge WHERE supersedes_id = ?1 ORDER BY created_at DESC LIMIT 1",
            [&kid],
            |r| r.get::<_, String>(0),
        )
        .ok();

    let mut related_refs = Vec::new();
    if req.include_relations {
        if let Some(ref newer_id) = superseded_by {
            related_refs.push(make_handle(
                EvidenceRefKind::Knowledge,
                newer_id.clone(),
                repo_id,
                scope.clone(),
                HandleMeta {
                    revision: None,
                    content_digest: None,
                    provenance_class: "observed_sqlite_row",
                    status_hint: "superseding_record",
                    approx_full_bytes: 0,
                },
            ));
        }
        if let Some(ref older_id) = supersedes_id
            && !older_id.trim().is_empty()
        {
            related_refs.push(make_handle(
                EvidenceRefKind::Knowledge,
                older_id.clone(),
                repo_id,
                scope.clone(),
                HandleMeta {
                    revision: None,
                    content_digest: None,
                    provenance_class: "observed_sqlite_row",
                    status_hint: "superseded_predecessor",
                    approx_full_bytes: 0,
                },
            ));
        }
        if let Some(ref cid) = claim_id
            && !cid.trim().is_empty()
        {
            related_refs.push(make_handle(
                EvidenceRefKind::Claim,
                cid.clone(),
                repo_id,
                "health".to_string(),
                HandleMeta {
                    revision: None,
                    content_digest: None,
                    provenance_class: "observed_sqlite_row",
                    status_hint: "linked_claim",
                    approx_full_bytes: 0,
                },
            ));
        }
    }

    let mut initial_status = EvidenceResolutionStatus::Resolved;
    let mut initial_reason = "KNOWLEDGE_RESOLVED";
    let mut mismatch_reasons = Vec::new();

    if kstatus.eq_ignore_ascii_case("superseded") || superseded_by.is_some() {
        initial_status = EvidenceResolutionStatus::Superseded;
        initial_reason = "RECORD_SUPERSEDED";
        if let Some(ref newer) = superseded_by {
            mismatch_reasons.push(format!("superseded_by:{newer}"));
        } else {
            mismatch_reasons.push("status_superseded".to_string());
        }
    } else if let Some(ref exp) = expires_ts
        && is_expired_iso_timestamp(exp, &snapshot.observed_at)
    {
        initial_status = EvidenceResolutionStatus::Stale;
        initial_reason = "KNOWLEDGE_TTL_EXPIRED";
        mismatch_reasons.push(format!("expired_at:{exp}"));
    }

    let (title_clean, _) = redact_provenance_text(repo_root, &title, 256);
    let (prov_clean, _) = redact_provenance_text(repo_root, &provenance, 256);
    let revision = updated_at.clone().or(Some(created_at.clone()));
    let metadata = json!({
        "knowledge_id": kid,
        "title": title_clean,
        "provenance": prov_clean,
        "scope": scope,
        "record_status": kstatus,
        "superseded_by": superseded_by,
        "supersedes_id": supersedes_id,
        "expires_ts": expires_ts,
        "created_at": created_at,
        "updated_at": updated_at,
    });
    let summary = format!("knowledge[{kid}] status={kstatus} scope={scope}: {title_clean}");

    finalize_sqlite_item(
        ctx,
        req,
        budget,
        SqliteItemDraft {
            kind: EvidenceRefKind::Knowledge,
            observed_scope: &scope,
            observed_revision: revision,
            raw_payload_text: &content,
            summary_text: summary,
            metadata,
            related_refs,
            proof_basis: "recorded_claim_only",
            provenance_class: "observed_sqlite_row",
            initial_status,
            initial_reason,
            mismatch_reasons,
        },
    )
}

struct NodeRow {
    id: String,
    node_type: String,
    status: String,
    confidence: String,
    title: String,
    body: String,
    scope: String,
    updated_at: String,
    effective_to: Option<String>,
}

fn resolve_sqlite_node(
    ctx: &ResolveCtx<'_>,
    conn: &Connection,
    req: &EvidenceRefRequest,
    budget: usize,
    id: &str,
) -> ResolvedEvidenceRef {
    let repo_root = ctx.repo_root;
    let snapshot = ctx.snapshot;
    let repo_id = &snapshot.repository.repo_id;
    let row: Option<NodeRow> = conn
        .query_row(
            "SELECT id, node_type, status, confidence, title, body, scope, updated_at, effective_to FROM nodes WHERE id = ?1",
            [id],
            |r| {
                Ok(NodeRow {
                    id: r.get(0)?,
                    node_type: r.get(1)?,
                    status: r.get(2)?,
                    confidence: r.get(3)?,
                    title: r.get(4)?,
                    body: r.get(5)?,
                    scope: r.get(6)?,
                    updated_at: r.get(7)?,
                    effective_to: r.get(8)?,
                })
            },
        )
        .ok();
    let Some(NodeRow {
        id: nid,
        node_type,
        status: nstatus,
        confidence,
        title,
        body,
        scope,
        updated_at,
        effective_to,
    }) = row
    else {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Unavailable,
            "FEDERATION_NODE_NOT_FOUND",
            format!("Federation node '{id}' not found in canonical nodes table."),
            None,
            budget,
        );
    };

    let mut related_refs = Vec::new();
    if req.include_relations
        && let Ok(mut stmt) = conn.prepare(
            "SELECT source_id, target_id, edge_type FROM node_edges WHERE source_id = ?1 OR target_id = ?1 LIMIT 32",
        )
        && let Ok(rows) = stmt.query_map([&nid], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })
    {
        for (src, dst, edge_type) in rows.flatten() {
            let peer_id = if src == nid { dst } else { src };
            related_refs.push(make_handle(
                EvidenceRefKind::FederationNode,
                peer_id,
                repo_id,
                scope.clone(),
                HandleMeta {
                    revision: None,
                    content_digest: None,
                    provenance_class: "observed_sqlite_row",
                    status_hint: &format!("edge:{edge_type}"),
                    approx_full_bytes: 0,
                },
            ));
        }
    }

    let mut initial_status = EvidenceResolutionStatus::Resolved;
    let mut initial_reason = "FEDERATION_NODE_RESOLVED";
    let mut mismatch_reasons = Vec::new();
    if matches!(
        nstatus.to_ascii_lowercase().as_str(),
        "superseded" | "deprecated" | "archived"
    ) {
        initial_status = EvidenceResolutionStatus::Superseded;
        initial_reason = "RECORD_SUPERSEDED";
        mismatch_reasons.push(format!("node_status:{nstatus}"));
    } else if let Some(ref eff_to) = effective_to
        && is_expired_iso_timestamp(eff_to, &snapshot.observed_at)
    {
        initial_status = EvidenceResolutionStatus::Stale;
        initial_reason = "NODE_EFFECTIVE_WINDOW_EXPIRED";
        mismatch_reasons.push(format!("effective_to:{eff_to}"));
    }

    let (title_clean, _) = redact_provenance_text(repo_root, &title, 256);
    let metadata = json!({
        "node_id": nid,
        "node_type": node_type,
        "node_status": nstatus,
        "confidence": confidence,
        "title": title_clean,
        "scope": scope,
        "updated_at": updated_at,
        "effective_to": effective_to,
    });
    let summary =
        format!("federation_node[{nid}] type={node_type} status={nstatus}: {title_clean}");

    finalize_sqlite_item(
        ctx,
        req,
        budget,
        SqliteItemDraft {
            kind: EvidenceRefKind::FederationNode,
            observed_scope: &scope,
            observed_revision: Some(updated_at),
            raw_payload_text: &body,
            summary_text: summary,
            metadata,
            related_refs,
            proof_basis: "recorded_claim_only",
            provenance_class: "observed_sqlite_row",
            initial_status,
            initial_reason,
            mismatch_reasons,
        },
    )
}

struct TaskRow {
    id: String,
    title: String,
    description: String,
    status: String,
    scope: String,
    owner: String,
    depends_on: String,
    blocks: String,
    revision: i64,
}

fn resolve_sqlite_task(
    ctx: &ResolveCtx<'_>,
    conn: &Connection,
    req: &EvidenceRefRequest,
    budget: usize,
    id: &str,
) -> ResolvedEvidenceRef {
    let repo_root = ctx.repo_root;
    let repo_id = &ctx.snapshot.repository.repo_id;
    let row: Option<TaskRow> = conn
        .query_row(
            "SELECT id, title, COALESCE(description, ''), status, scope, owner, COALESCE(depends_on, ''), COALESCE(blocks, ''), revision FROM tasks WHERE id = ?1",
            [id],
            |r| {
                Ok(TaskRow {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    description: r.get(2)?,
                    status: r.get(3)?,
                    scope: r.get(4)?,
                    owner: r.get(5)?,
                    depends_on: r.get(6)?,
                    blocks: r.get(7)?,
                    revision: r.get(8)?,
                })
            },
        )
        .ok();
    let Some(TaskRow {
        id: tid,
        title,
        description,
        status: tstatus,
        scope,
        owner,
        depends_on,
        blocks,
        revision,
    }) = row
    else {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Unavailable,
            "TASK_NOT_FOUND",
            format!("Task '{id}' not found in canonical tasks table."),
            None,
            budget,
        );
    };

    let mut related_refs = Vec::new();
    if req.include_relations {
        for dep in depends_on
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .take(16)
        {
            related_refs.push(make_handle(
                EvidenceRefKind::Task,
                dep.to_string(),
                repo_id,
                scope.clone(),
                HandleMeta {
                    revision: None,
                    content_digest: None,
                    provenance_class: "observed_sqlite_row",
                    status_hint: "depends_on",
                    approx_full_bytes: 0,
                },
            ));
        }
        for blk in blocks
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .take(16)
        {
            related_refs.push(make_handle(
                EvidenceRefKind::Task,
                blk.to_string(),
                repo_id,
                scope.clone(),
                HandleMeta {
                    revision: None,
                    content_digest: None,
                    provenance_class: "observed_sqlite_row",
                    status_hint: "blocks",
                    approx_full_bytes: 0,
                },
            ));
        }
    }

    let (title_clean, _) = redact_provenance_text(repo_root, &title, 256);
    let metadata = json!({
        "task_id": tid,
        "title": title_clean,
        "task_status": tstatus,
        "scope": scope,
        "owner": owner,
        "revision": revision,
    });
    let summary = format!("task[{tid}] status={tstatus} rev={revision}: {title_clean}");

    finalize_sqlite_item(
        ctx,
        req,
        budget,
        SqliteItemDraft {
            kind: EvidenceRefKind::Task,
            observed_scope: &scope,
            observed_revision: Some(revision.to_string()),
            raw_payload_text: &description,
            summary_text: summary,
            metadata,
            related_refs,
            proof_basis: "recorded_claim_only",
            provenance_class: "observed_sqlite_row",
            initial_status: EvidenceResolutionStatus::Resolved,
            initial_reason: "TASK_RESOLVED",
            mismatch_reasons: Vec::new(),
        },
    )
}

fn resolve_single_ref(ctx: &ResolveCtx<'_>, req: &EvidenceRefRequest) -> ResolvedEvidenceRef {
    let repo_root = ctx.repo_root;
    let snapshot = ctx.snapshot;
    let authority = ctx.authority;
    let repo_id = &snapshot.repository.repo_id;
    let budget = req
        .max_bytes
        .unwrap_or(DEFAULT_MAX_REF_BYTES)
        .clamp(MIN_MAX_REF_BYTES, HARD_MAX_REF_BYTES);

    // 1. Fail closed on revoked or missing authority.
    if authority.authority_revoked {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Denied,
            "AUTHORITY_REVOKED",
            "Caller authority has been revoked; reference resolution denied.".to_string(),
            Some("Acquire a fresh authorized session before resolving evidence.".to_string()),
            budget,
        );
    }
    if let Some(ref actor) = authority.actor
        && authority
            .revoked_actors
            .iter()
            .any(|r| r.trim().eq_ignore_ascii_case(actor.trim()))
    {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Denied,
            "AUTHORITY_REVOKED",
            "Actor identity is on the revocation list; reference resolution denied.".to_string(),
            None,
            budget,
        );
    }
    if authority.require_actor
        && authority
            .actor
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
    {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Denied,
            "AUTHORITY_MISSING",
            "Caller actor identity is required by policy but absent.".to_string(),
            None,
            budget,
        );
    }

    // 2. Fail closed on unsupported transport or remote URI.
    if let Some(ref transport) = req.transport {
        let lower = transport.trim().to_ascii_lowercase();
        if !SUPPORTED_TRANSPORTS.contains(&lower.as_str()) {
            return make_fail_closed_result(
                req,
                repo_id,
                EvidenceResolutionStatus::Unsupported,
                "UNSUPPORTED_TRANSPORT",
                format!(
                    "Transport '{}' is not supported by local observe.evidence_ref (hosted parity pending).",
                    transport.trim()
                ),
                Some("Use a supported local Decapod CLI/RPC/loopback HTTP surface.".to_string()),
                budget,
            );
        }
    }

    if has_remote_uri_prefix(&req.subject_id) {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Unsupported,
            "UNSUPPORTED_REMOTE_URI",
            "External/remote URI references are unsupported; only repository-bounded logical references are resolved.".to_string(),
            None,
            budget,
        );
    }

    // 3. Fail closed on malformed/empty/storage-key subject_id.
    let sid = req.subject_id.trim();
    if sid.is_empty()
        || sid.len() > MAX_SUBJECT_ID_BYTES
        || sid.bytes().any(|b| b == 0 || (b < 0x20 && b != b'\t'))
    {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Denied,
            "INVALID_REFERENCE",
            "Evidence reference subject_id is empty, oversized, or contains control/NUL bytes."
                .to_string(),
            None,
            budget,
        );
    }
    if contains_storage_key_or_traversal(sid) {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Denied,
            "STORAGE_KEY_OR_PATH_DENIED",
            "Direct storage paths, database files, and path traversal are denied; supply a logical record ID.".to_string(),
            None,
            budget,
        );
    }

    // 4. Fail closed on cross-repo or cross-tenant scope mismatch.
    if let Some(ref req_repo) = req.repo_id
        && !req_repo.trim().is_empty()
        && req_repo.trim() != repo_id.as_str()
    {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Denied,
            "CROSS_SCOPE_DENIED",
            format!(
                "Reference repo_id '{}' does not match observed repository '{}'.",
                req_repo.trim(),
                repo_id
            ),
            None,
            budget,
        );
    }
    if let Some(ref req_tenant) = req.tenant_id
        && !req_tenant.trim().is_empty()
    {
        match authority.expected_tenant_id.as_deref() {
            Some(expected) if expected.trim() == req_tenant.trim() => {}
            _ => {
                return make_fail_closed_result(
                    req,
                    repo_id,
                    EvidenceResolutionStatus::Denied,
                    "CROSS_TENANT_DENIED",
                    format!(
                        "Reference tenant_id '{}' does not match authorized tenant scope.",
                        req_tenant.trim()
                    ),
                    None,
                    budget,
                );
            }
        }
    }

    // 5. Fail closed on forbidden/mutating purpose.
    if let Some(ref purpose) = req.purpose {
        let lower = purpose.trim().to_ascii_lowercase();
        if !lower.is_empty() && !ALLOWED_PURPOSES.contains(&lower.as_str()) {
            return make_fail_closed_result(
                req,
                repo_id,
                EvidenceResolutionStatus::Denied,
                "PURPOSE_DENIED",
                format!(
                    "Purpose '{}' is not an allowed read-only inspection purpose.",
                    purpose.trim()
                ),
                Some(
                    "Use an allowed read-only purpose such as 'audit' or 'verification_readback'."
                        .to_string(),
                ),
                budget,
            );
        }
    }

    // 6. Validate logical kind & kind allowlist.
    let Some(kind) = EvidenceRefKind::parse(&req.kind) else {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Unsupported,
            "UNSUPPORTED_KIND",
            format!(
                "Unrecognized evidence reference kind '{}'.",
                req.kind.trim()
            ),
            None,
            budget,
        );
    };
    if !authority.allowed_kinds.is_empty()
        && !authority
            .allowed_kinds
            .iter()
            .any(|k| k.trim().eq_ignore_ascii_case(kind.as_str()))
    {
        return make_fail_closed_result(
            req,
            repo_id,
            EvidenceResolutionStatus::Denied,
            "KIND_NOT_AUTHORIZED",
            format!(
                "Caller authority does not permit resolving kind '{}'.",
                kind.as_str()
            ),
            None,
            budget,
        );
    }

    // 7. Dispatch strictly by logical kind (never conflating equal IDs across kinds).
    match kind {
        EvidenceRefKind::HistoricalRevision => {
            resolve_historical_revision(repo_root, snapshot, req, authority, budget)
        }
        EvidenceRefKind::GovernanceClaim => {
            resolve_governance_claim(repo_root, snapshot, ctx.raw_gov, req, authority, budget)
        }
        EvidenceRefKind::ValidationReceipt => {
            resolve_validation_receipt(repo_root, snapshot, ctx.raw_gov, req, budget)
        }
        EvidenceRefKind::SourceAnchor => {
            resolve_source_anchor_ref(repo_root, snapshot, req, budget)
        }
        EvidenceRefKind::Claim
        | EvidenceRefKind::ProofEvent
        | EvidenceRefKind::Decision
        | EvidenceRefKind::Knowledge
        | EvidenceRefKind::FederationNode
        | EvidenceRefKind::Task => resolve_sqlite_record(ctx, kind, req, budget),
    }
}

fn collect_available_handles(
    snapshot: &ObservationSnapshot,
    raw_gov: Option<&Value>,
    conn_opt: Option<&Connection>,
    kind_filter: Option<EvidenceRefKind>,
    limit: usize,
) -> Vec<EvidenceRefHandle> {
    let repo_id = &snapshot.repository.repo_id;
    let base_branch = &snapshot.repository.base_branch;
    let mut handles = Vec::new();
    let allow = |k: EvidenceRefKind| kind_filter.is_none() || kind_filter == Some(k);

    if allow(EvidenceRefKind::HistoricalRevision)
        && let Some(ref tip) = snapshot
            .baseline
            .remote_main_sha
            .clone()
            .or_else(|| snapshot.baseline.local_main_sha.clone())
    {
        handles.push(make_handle(
            EvidenceRefKind::HistoricalRevision,
            tip.clone(),
            repo_id,
            base_branch.clone(),
            HandleMeta {
                revision: Some(tip.clone()),
                content_digest: None,
                provenance_class: "observed_git_object",
                status_hint: "accepted_branch_tip",
                approx_full_bytes: 0,
            },
        ));
    }

    if let Some(gov_val) = raw_gov {
        let gov_bytes = serde_json::to_vec(gov_val).map_or(0, |v| v.len());
        if allow(EvidenceRefKind::ValidationReceipt)
            && let Some(val_sec) = gov_val.get("sections").and_then(|s| s.get("validation"))
            && let Some(rid) = val_sec.get("receipt_hash").and_then(Value::as_str)
        {
            let commit = val_sec
                .get("git_revision")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let digest = serde_json::to_vec(val_sec).ok().map(|b| sha256_hex(&b));
            handles.push(make_handle(
                EvidenceRefKind::ValidationReceipt,
                rid.to_string(),
                repo_id,
                "governance".to_string(),
                HandleMeta {
                    revision: commit,
                    content_digest: digest,
                    provenance_class: "observed_verification_receipt",
                    status_hint: "recorded",
                    approx_full_bytes: gov_bytes,
                },
            ));
        }
        if allow(EvidenceRefKind::GovernanceClaim)
            && let Some(claims) = gov_val.get("claims").and_then(Value::as_object)
        {
            for (cid, cval) in claims {
                if handles.len() >= limit {
                    break;
                }
                let st = cval.get("status").and_then(Value::as_str).unwrap_or("open");
                let digest = serde_json::to_vec(cval).ok().map(|b| sha256_hex(&b));
                handles.push(make_handle(
                    EvidenceRefKind::GovernanceClaim,
                    cid.clone(),
                    repo_id,
                    "governance".to_string(),
                    HandleMeta {
                        revision: snapshot.worktree.head_commit.clone(),
                        content_digest: digest,
                        provenance_class: "recorded_governance_claim",
                        status_hint: st,
                        approx_full_bytes: gov_bytes,
                    },
                ));
            }
        }
    }

    if let Some(conn) = conn_opt {
        if allow(EvidenceRefKind::Claim)
            && handles.len() < limit
            && let Ok(mut stmt) =
                conn.prepare("SELECT id, kind, created_at, LENGTH(subject) FROM claims ORDER BY created_at DESC LIMIT 16")
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3).unwrap_or(0) as usize,
                ))
            })
        {
            for (id, kind, created_at, sz) in rows.flatten() {
                if handles.len() >= limit {
                    break;
                }
                handles.push(make_handle(
                    EvidenceRefKind::Claim,
                    id,
                    repo_id,
                    "health".to_string(),
                    HandleMeta {
                        revision: Some(created_at),
                        content_digest: None,
                        provenance_class: "observed_sqlite_row",
                        status_hint: &kind,
                        approx_full_bytes: sz,
                    },
                ));
            }
        }
        if allow(EvidenceRefKind::ProofEvent)
            && handles.len() < limit
            && let Ok(mut stmt) = conn
                .prepare("SELECT event_id, ts, result FROM proof_events ORDER BY ts DESC LIMIT 16")
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
        {
            for (id, ts, result) in rows.flatten() {
                if handles.len() >= limit {
                    break;
                }
                handles.push(make_handle(
                    EvidenceRefKind::ProofEvent,
                    id,
                    repo_id,
                    "health".to_string(),
                    HandleMeta {
                        revision: Some(ts),
                        content_digest: None,
                        provenance_class: "observed_sqlite_row",
                        status_hint: &result,
                        approx_full_bytes: 0,
                    },
                ));
            }
        }
        if allow(EvidenceRefKind::Knowledge)
            && handles.len() < limit
            && let Ok(mut stmt) = conn.prepare(
                "SELECT id, scope, status, created_at, LENGTH(content) FROM knowledge ORDER BY created_at DESC LIMIT 16",
            )
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4).unwrap_or(0) as usize,
                ))
            })
        {
            for (id, scope, st, ts, sz) in rows.flatten() {
                if handles.len() >= limit {
                    break;
                }
                handles.push(make_handle(
                    EvidenceRefKind::Knowledge,
                    id,
                    repo_id,
                    scope,
                    HandleMeta {
                        revision: Some(ts),
                        content_digest: None,
                        provenance_class: "observed_sqlite_row",
                        status_hint: &st,
                        approx_full_bytes: sz,
                    },
                ));
            }
        }
        if allow(EvidenceRefKind::Decision)
            && handles.len() < limit
            && let Ok(mut stmt) = conn.prepare(
                "SELECT id, chosen_value, created_at FROM decisions ORDER BY created_at DESC LIMIT 16",
            )
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
        {
            for (id, val, ts) in rows.flatten() {
                if handles.len() >= limit {
                    break;
                }
                handles.push(make_handle(
                    EvidenceRefKind::Decision,
                    id,
                    repo_id,
                    "decide".to_string(),
                    HandleMeta {
                        revision: Some(ts),
                        content_digest: None,
                        provenance_class: "observed_sqlite_row",
                        status_hint: &val,
                        approx_full_bytes: 0,
                    },
                ));
            }
        }
        if allow(EvidenceRefKind::Task)
            && handles.len() < limit
            && let Ok(mut stmt) = conn.prepare(
                "SELECT id, scope, status, revision, LENGTH(COALESCE(description, '')) FROM tasks ORDER BY updated_at DESC LIMIT 16",
            )
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4).unwrap_or(0) as usize,
                ))
            })
        {
            for (id, scope, st, rev, sz) in rows.flatten() {
                if handles.len() >= limit {
                    break;
                }
                handles.push(make_handle(
                    EvidenceRefKind::Task,
                    id,
                    repo_id,
                    scope,
                    HandleMeta {
                        revision: Some(rev.to_string()),
                        content_digest: None,
                        provenance_class: "observed_sqlite_row",
                        status_hint: &st,
                        approx_full_bytes: sz,
                    },
                ));
            }
        }
    }

    handles.truncate(limit);
    handles
}

fn summarize_overall_status(
    resolutions: &[ResolvedEvidenceRef],
    snapshot: &ObservationSnapshot,
    batch_truncated: bool,
) -> EvidenceResolutionStatus {
    if resolutions.is_empty() {
        return if snapshot.consistency.partial_read {
            EvidenceResolutionStatus::Partial
        } else {
            EvidenceResolutionStatus::Resolved
        };
    }
    if resolutions.len() == 1 {
        return if batch_truncated && resolutions[0].status == EvidenceResolutionStatus::Resolved {
            EvidenceResolutionStatus::Partial
        } else {
            resolutions[0].status
        };
    }
    let statuses: BTreeSet<u8> = resolutions
        .iter()
        .map(|r| match r.status {
            EvidenceResolutionStatus::Resolved => 0,
            EvidenceResolutionStatus::Partial => 1,
            EvidenceResolutionStatus::Stale => 2,
            EvidenceResolutionStatus::Superseded => 3,
            EvidenceResolutionStatus::Unavailable => 4,
            EvidenceResolutionStatus::Unsupported => 5,
            EvidenceResolutionStatus::Denied => 6,
        })
        .collect();
    if statuses.len() == 1 {
        let single = resolutions[0].status;
        if batch_truncated && single == EvidenceResolutionStatus::Resolved {
            EvidenceResolutionStatus::Partial
        } else {
            single
        }
    } else if statuses.contains(&0) {
        EvidenceResolutionStatus::Partial
    } else if statuses.contains(&6) {
        EvidenceResolutionStatus::Denied
    } else if statuses.contains(&5) {
        EvidenceResolutionStatus::Unsupported
    } else if statuses.contains(&2) {
        EvidenceResolutionStatus::Stale
    } else if statuses.contains(&3) {
        EvidenceResolutionStatus::Superseded
    } else {
        EvidenceResolutionStatus::Unavailable
    }
}

/// Resolve bounded logical evidence references strictly read-only (#2127).
pub fn project_evidence_ref(
    repo_root: &Path,
    query: &EvidenceRefQuery,
) -> Result<EvidenceRefProjection, DecapodError> {
    let catalog_limit = query.limit.clamp(1, HARD_CATALOG_LIMIT);
    let mut requests = Vec::new();
    if let Some(ref single) = query.reference {
        requests.push(single.clone());
    }
    requests.extend(query.references.iter().cloned());
    let batch_truncated = requests.len() > HARD_MAX_BATCH_REFS;
    requests.truncate(HARD_MAX_BATCH_REFS);

    let want_catalog =
        query.list_available || (requests.is_empty() && query.source_trace.is_none());
    let kind_filter = match query.kind_filter.as_deref() {
        Some(raw) if !raw.trim().is_empty() => {
            Some(EvidenceRefKind::parse(raw).ok_or_else(|| {
                DecapodError::ValidationError(format!(
                    "UNSUPPORTED_KIND: unrecognized kind_filter '{}'",
                    raw.trim()
                ))
            })?)
        }
        _ => None,
    };

    let (snapshot, inner) = capture_observation_with(repo_root, |root, data_root| {
        let raw_gov = load_raw_governance_json_readonly(root);
        // Validate governance.json compatibility when present without mutating anything.
        let _parsed_doc: Option<GovernanceDocument> = raw_gov
            .as_ref()
            .and_then(|v| serde_json::from_value(v.clone()).ok());
        Ok((raw_gov, data_root.to_path_buf()))
    })?;

    // Top-level repository scope fail-closed check (matches observe.context_provenance & observe.telemetry).
    let top_expected_repo = query
        .expected_repo_id
        .as_deref()
        .or(query.authority.expected_repo_id.as_deref());
    if let Some(expected) = top_expected_repo
        && !expected.trim().is_empty()
        && expected.trim() != snapshot.repository.repo_id
    {
        return Err(DecapodError::ValidationError(format!(
            "CROSS_SCOPE_DENIED: requested repo scope '{}' does not match observed repository '{}'",
            expected.trim(),
            snapshot.repository.repo_id
        )));
    }

    let (raw_gov, data_root) = inner;
    let (conn_opt, db_err) = match open_sqlite_readonly(&data_root) {
        Ok(Some(c)) => (Some(c), None),
        Ok(None) => (None, None),
        Err(err) => (None, Some(err)),
    };

    let ctx = ResolveCtx {
        repo_root,
        snapshot: &snapshot,
        raw_gov: raw_gov.as_ref(),
        conn_opt: conn_opt.as_deref(),
        db_err: db_err.as_deref(),
        authority: &query.authority,
    };
    let resolutions: Vec<ResolvedEvidenceRef> = requests
        .iter()
        .map(|req| resolve_single_ref(&ctx, req))
        .collect();

    let available_handles = if want_catalog {
        if query.authority.authority_revoked {
            Vec::new()
        } else {
            collect_available_handles(
                &snapshot,
                raw_gov.as_ref(),
                conn_opt.as_deref(),
                kind_filter,
                catalog_limit,
            )
        }
    } else {
        Vec::new()
    };

    let source_provenance = if let Some(mut st) = query.source_trace.clone() {
        if st.expected_repo_id.is_none() {
            st.expected_repo_id = top_expected_repo.map(str::to_string);
        }
        Some(project_source_provenance(repo_root, &st)?)
    } else {
        None
    };

    let overall_status = if query.authority.authority_revoked && resolutions.is_empty() {
        EvidenceResolutionStatus::Denied
    } else if resolutions.is_empty()
        && let Some(ref sp) = source_provenance
    {
        match sp.status {
            SourceProvenanceStatus::Resolved => EvidenceResolutionStatus::Resolved,
            SourceProvenanceStatus::Partial => EvidenceResolutionStatus::Partial,
            SourceProvenanceStatus::Unavailable => EvidenceResolutionStatus::Unavailable,
            SourceProvenanceStatus::Denied => EvidenceResolutionStatus::Denied,
            SourceProvenanceStatus::RestartRequired => EvidenceResolutionStatus::Stale,
        }
    } else {
        summarize_overall_status(&resolutions, &snapshot, batch_truncated)
    };

    let digest_material = if let Some(ref sp) = source_provenance {
        serde_json::to_vec(&json!({
            "snapshot_id": snapshot.snapshot_id,
            "overall_status": overall_status,
            "resolutions": resolutions,
            "available_handles": available_handles,
            "source_provenance": sp,
        }))
        .unwrap_or_default()
    } else {
        serde_json::to_vec(&json!({
            "snapshot_id": snapshot.snapshot_id,
            "overall_status": overall_status,
            "resolutions": resolutions,
            "available_handles": available_handles,
        }))
        .unwrap_or_default()
    };
    let response_digest = sha256_hex(&digest_material);

    Ok(EvidenceRefProjection {
        schema_version: OBSERVE_SCHEMA_VERSION.to_string(),
        projection_schema_version: EVIDENCE_REF_SCHEMA_VERSION.to_string(),
        read_only: true,
        authoritative: false,
        reference_is_not_authority: true,
        reference_is_not_proof: true,
        response_digest,
        response_digest_is_not_proof: true,
        snapshot,
        overall_status,
        resolutions,
        available_handles,
        source_provenance,
        batch_truncated,
        local_support: "implemented_operational".to_string(),
        cloud_support: "specified_pending_hosted_parity".to_string(),
    })
}

/// Human-readable summary renderer driven by the canonical projection struct.
pub fn render_evidence_ref_human(proj: &EvidenceRefProjection) -> String {
    format!(
        "Decapod Evidence Reference Resolution ({} / {})\n  snapshot_id: {} (consistent={})\n  overall_status: {} | resolved: {} | handles: {} | reference_is_not_authority={} | reference_is_not_proof={}\n  response_digest: {} (is_not_proof={})\n",
        proj.schema_version,
        proj.projection_schema_version,
        proj.snapshot.snapshot_id,
        proj.snapshot.consistency.consistent,
        proj.overall_status.as_str(),
        proj.resolutions.len(),
        proj.available_handles.len(),
        proj.reference_is_not_authority,
        proj.reference_is_not_proof,
        proj.response_digest,
        proj.response_digest_is_not_proof,
    )
}
