//! Schema-native observation semantics, exact receipt/source binding,
//! historical vs current applicability qualification, 6-way epistemic
//! dispositions, typed scoped relationship paths, and capability matrix
//! for the existing `decapod.observe.v1` read-only projections (#2239, #2277).
//!
//! Boundary invariant: this module qualifies the existing public read-side
//! contracts — it is NOT a second projection engine, never mutates repository
//! or SQLite state, never falls back from Cloud to Local SQLite, never
//! defaults missing receipt bindings to current HEAD, and never infers
//! verification from success strings or graph joins.

use crate::core::error::DecapodError;
use crate::core::governance_document::{GOVERNANCE_PATH, GovernanceDocument};
use crate::core::observability_projections::pr_manifest::PrCorrespondenceState;
use crate::core::observability_projections::snapshot::{
    OBSERVE_SCHEMA_VERSION, ObservationSnapshot, ReadonlyTaskReadOutcome, RemoteReadDiagnosticKind,
    TaskRecordView, open_sqlite_readonly, run_git_readonly, run_git_stdout_trimmed,
};
use crate::core::observability_projections::specs::ReceiptIntegrityProjection;
use crate::core::observability_projections::validation_plan::OverallReadinessVerdict;
use crate::core::time;
use crate::core::validate::ValidationReceipt;
use crate::plan_governance::GovernedPlan;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub const OBSERVE_QUALIFICATION_SCHEMA_VERSION: &str = "decapod.observe-qualification.v1";
pub const SUPPORTED_OBSERVE_SCHEMA_VERSIONS: &[&str] = &[OBSERVE_SCHEMA_VERSION];

/// Fail-closed version negotiation for callers pinning an observation schema
/// version. Unsupported versions are rejected explicitly rather than ignored.
pub fn validate_requested_schema_version(requested: Option<&str>) -> Result<(), DecapodError> {
    let Some(raw) = requested.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(());
    };
    if SUPPORTED_OBSERVE_SCHEMA_VERSIONS.contains(&raw) {
        Ok(())
    } else {
        Err(DecapodError::ValidationError(format!(
            "UNSUPPORTED_SCHEMA_VERSION: requested schema_version '{raw}' is not supported; supported versions: {}",
            SUPPORTED_OBSERVE_SCHEMA_VERSIONS.join(", ")
        )))
    }
}

/// Resolve the configured repository backend (`"local"` or `"cloud"`) and
/// reject any explicit caller request that mismatches it (zero implicit
/// backend fallback).
pub fn resolve_and_validate_backend_profile(
    repo_root: &Path,
    requested_profile: Option<&str>,
) -> Result<String, DecapodError> {
    let is_cloud = crate::cli::DecapodProjectConfig::load(repo_root)
        .ok()
        .is_some_and(|cfg| cfg.repo.effective_backend().is_cloud());
    let configured = if is_cloud { "cloud" } else { "local" };

    if let Some(raw) = requested_profile.map(str::trim).filter(|s| !s.is_empty()) {
        let normalized = raw.to_ascii_lowercase();
        if normalized != "local" && normalized != "cloud" {
            return Err(DecapodError::ValidationError(format!(
                "UNSUPPORTED_BACKEND_PROFILE: backend_profile '{raw}' is not supported; expected 'local' or 'cloud'"
            )));
        }
        if normalized != configured {
            return Err(DecapodError::ValidationError(format!(
                "BACKEND_PROFILE_MISMATCH: requested backend_profile '{normalized}' does not match repository backend '{configured}'; implicit backend fallback is prohibited"
            )));
        }
    }
    Ok(configured.to_string())
}

/// Explicit authority and evidence classification across observation surfaces.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AuthorityEvidenceClass {
    RecordedObservation,
    HistoricalVerification,
    CurrentlyApplicableProof,
    HumanAuthorization,
    AcceptedPublication,
    AgentDeclaration,
    AdvisoryContext,
    Unproven,
}

/// Bounded response totals exactness semantics (#2239 / #2277).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TotalsSemantics {
    Exact,
    Capped,
    Unknown,
}

/// Typed diagnostic category for missingness, denial, staleness, and failure.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticCategory {
    Missing,
    Denied,
    Stale,
    Tampered,
    Expired,
    UnsupportedVersion,
    BackendUnavailable,
    ScopeMismatch,
    AuthorizationWithoutExecution,
}

/// Typed diagnostic preserving exact reason codes without string-scraping.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TypedObservationDiagnostic {
    pub code: String,
    pub category: DiagnosticCategory,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject_ref: Option<String>,
    pub detail: String,
}

/// Stable repository- and kind-scoped entity reference preventing cross-kind
/// and cross-repository ID collisions (#2239 / #2277).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct ScopedEntityRef {
    pub repo_id: String,
    pub entity_kind: String,
    pub entity_id: String,
    pub scoped_id: String,
}

impl ScopedEntityRef {
    pub fn new(
        repo_id: impl Into<String>,
        entity_kind: impl Into<String>,
        entity_id: impl Into<String>,
    ) -> Self {
        let repo_id = repo_id.into();
        let entity_kind = entity_kind.into();
        let entity_id = entity_id.into();
        let scoped_id = format!("{repo_id}:{entity_kind}:{entity_id}");
        Self {
            repo_id,
            entity_kind,
            entity_id,
            scoped_id,
        }
    }
}

/// Schema-native endpoint semantics attached to every `decapod.observe.v1`
/// projection response.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EndpointSemantics {
    pub qualification_schema_version: String,
    pub operation_id: String,
    pub entity_kind: String,
    pub scoped_entity_id: String,
    pub read_only: bool,
    pub authoritative: bool,
    pub canonical_owner: String,
    pub authority_class: AuthorityEvidenceClass,
    pub backend_profile: String,
    pub implicit_fallback_occurred: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_revision: Option<String>,
    pub observation_revision: String,
}

impl Default for EndpointSemantics {
    fn default() -> Self {
        Self {
            qualification_schema_version: OBSERVE_QUALIFICATION_SCHEMA_VERSION.to_string(),
            operation_id: "observe.unknown".to_string(),
            entity_kind: "unknown".to_string(),
            scoped_entity_id: "unknown:unknown:unknown".to_string(),
            read_only: true,
            authoritative: false,
            canonical_owner: "decapod::core::observability_projections".to_string(),
            authority_class: AuthorityEvidenceClass::RecordedObservation,
            backend_profile: "local".to_string(),
            implicit_fallback_occurred: false,
            source_revision: None,
            observation_revision: String::new(),
        }
    }
}

/// Boundedness, cursor/snapshot identity, totals exactness, and typed
/// missingness/denial/staleness for a read-side response.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BoundedCoverage {
    pub scope: String,
    pub cursor_or_snapshot_id: String,
    pub returned: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<usize>,
    pub totals_semantics: TotalsSemantics,
    pub has_more: bool,
    pub partial_response: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_fields: Vec<TypedObservationDiagnostic>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub denial_reasons: Vec<TypedObservationDiagnostic>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub staleness_reasons: Vec<TypedObservationDiagnostic>,
}

impl Default for BoundedCoverage {
    fn default() -> Self {
        Self {
            scope: "repository".to_string(),
            cursor_or_snapshot_id: String::new(),
            returned: 0,
            total: None,
            totals_semantics: TotalsSemantics::Unknown,
            has_more: false,
            partial_response: false,
            missing_fields: Vec::new(),
            denial_reasons: Vec::new(),
            staleness_reasons: Vec::new(),
        }
    }
}

/// Build canonical `EndpointSemantics` for any `decapod.observe.v1` projection.
pub fn build_endpoint_semantics(
    snapshot: &ObservationSnapshot,
    operation_id: &str,
    entity_kind: &str,
    subject_id: &str,
    canonical_owner: &str,
    authority_class: AuthorityEvidenceClass,
) -> EndpointSemantics {
    let scoped = ScopedEntityRef::new(&snapshot.repository.repo_id, entity_kind, subject_id);
    EndpointSemantics {
        qualification_schema_version: OBSERVE_QUALIFICATION_SCHEMA_VERSION.to_string(),
        operation_id: operation_id.to_string(),
        entity_kind: entity_kind.to_string(),
        scoped_entity_id: scoped.scoped_id,
        read_only: true,
        authoritative: false,
        canonical_owner: canonical_owner.to_string(),
        authority_class,
        backend_profile: snapshot.backend_profile.clone(),
        implicit_fallback_occurred: snapshot.implicit_fallback_occurred,
        source_revision: snapshot.worktree.head_commit.clone(),
        observation_revision: snapshot.snapshot_id.clone(),
    }
}

/// Build canonical `BoundedCoverage` for any `decapod.observe.v1` projection.
pub fn build_bounded_coverage(
    snapshot: &ObservationSnapshot,
    scope: impl Into<String>,
    returned: usize,
    total: Option<usize>,
    totals_semantics: TotalsSemantics,
    has_more: bool,
) -> BoundedCoverage {
    let mut missing_fields = Vec::new();
    let mut denial_reasons = Vec::new();
    let mut staleness_reasons = Vec::new();

    if snapshot.worktree.head_commit.is_none() {
        missing_fields.push(TypedObservationDiagnostic {
            code: "MISSING_HEAD_COMMIT".to_string(),
            category: DiagnosticCategory::Missing,
            subject_ref: Some(snapshot.repository.repo_id.clone()),
            detail: "repository HEAD commit is unborn or unavailable; never defaulted".to_string(),
        });
    }
    if snapshot.backend_profile == "cloud" {
        denial_reasons.push(TypedObservationDiagnostic {
            code: "CLOUD_DATASTORE_READBACK_UNAVAILABLE".to_string(),
            category: DiagnosticCategory::BackendUnavailable,
            subject_ref: Some(snapshot.repository.repo_id.clone()),
            detail: "repository uses backend = \"cloud\"; local SQLite datastore was not consulted (no implicit fallback)".to_string(),
        });
    } else if let Some(ref err) = snapshot.sqlite_revision.read_error {
        missing_fields.push(TypedObservationDiagnostic {
            code: "SQLITE_READ_ERROR".to_string(),
            category: DiagnosticCategory::Missing,
            subject_ref: Some(".decapod/data/decapod.db".to_string()),
            detail: err.clone(),
        });
    }
    if !snapshot.consistency.consistent {
        for reason in &snapshot.consistency.inconsistent_reasons {
            staleness_reasons.push(TypedObservationDiagnostic {
                code: "SNAPSHOT_INCONSISTENT".to_string(),
                category: DiagnosticCategory::Stale,
                subject_ref: Some(snapshot.snapshot_id.clone()),
                detail: reason.clone(),
            });
        }
    }

    let partial_response =
        has_more || snapshot.consistency.partial_read || !snapshot.consistency.consistent;

    BoundedCoverage {
        scope: scope.into(),
        cursor_or_snapshot_id: snapshot.snapshot_id.clone(),
        returned,
        total,
        totals_semantics,
        has_more,
        partial_response,
        missing_fields,
        denial_reasons,
        staleness_reasons,
    }
}

/// Apply the result of a strictly read-only remote task read (`#2445`) onto
/// `BoundedCoverage`, surfacing explicit `BackendUnavailable` / `ScopeMismatch`
/// diagnostics without duplicating placeholders or claiming local fallback.
pub(crate) fn apply_remote_task_read_outcome(
    coverage: &mut BoundedCoverage,
    outcome: &ReadonlyTaskReadOutcome,
    repo_id: &str,
) {
    if outcome.source == "remote_dactyl" {
        coverage
            .denial_reasons
            .retain(|d| d.code != "CLOUD_DATASTORE_READBACK_UNAVAILABLE");
        return;
    }
    if let Some(diag) = &outcome.diagnostic {
        let category = match diag.kind {
            RemoteReadDiagnosticKind::BackendUnavailable => DiagnosticCategory::BackendUnavailable,
            RemoteReadDiagnosticKind::ScopeMismatch => DiagnosticCategory::ScopeMismatch,
            RemoteReadDiagnosticKind::AccessDenied => DiagnosticCategory::Denied,
        };
        if diag.code == "CLOUD_DATASTORE_READBACK_UNAVAILABLE" {
            if let Some(existing) = coverage
                .denial_reasons
                .iter_mut()
                .find(|d| d.code == "CLOUD_DATASTORE_READBACK_UNAVAILABLE")
            {
                existing.category = category;
                existing.detail = diag.detail.clone();
                return;
            }
        } else {
            coverage
                .denial_reasons
                .retain(|d| d.code != "CLOUD_DATASTORE_READBACK_UNAVAILABLE");
        }
        if !coverage
            .denial_reasons
            .iter()
            .any(|d| d.code == diag.code && d.detail == diag.detail)
        {
            coverage.denial_reasons.push(TypedObservationDiagnostic {
                code: diag.code.clone(),
                category,
                subject_ref: Some(repo_id.to_string()),
                detail: diag.detail.clone(),
            });
        }
    }
}

/// Separate pass-result disposition (a check passed != proof or readiness).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PassResultDisposition {
    Passed,
    Failed,
    Partial,
    Unrun,
    Unknown,
}

/// Separate canonical proof disposition.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProofDisposition {
    CurrentlyApplicableProof,
    HistoricalProofOnly,
    NotProven,
    Failed,
    Tampered,
    Expired,
}

/// Separate verified-completion disposition for immutable historical or current subjects.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CompletionDisposition {
    CurrentCandidateVerified,
    HistoricallyVerifiedOnImmutableSubject,
    Unverified,
    Failed,
}

/// Separate approval/human-authorization disposition.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDisposition {
    HumanAuthenticated,
    AgentPlanApprovedOnly,
    PendingHuman,
    Denied,
    Absent,
    Unknown,
}

/// Separate accepted-publication disposition.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PublicationDisposition {
    AcceptedPublishedCorresponds,
    PublishedDrifted,
    Superseded,
    NotPublished,
    Unknown,
}

impl From<PrCorrespondenceState> for PublicationDisposition {
    fn from(state: PrCorrespondenceState) -> Self {
        match state {
            PrCorrespondenceState::Corresponds => Self::AcceptedPublishedCorresponds,
            PrCorrespondenceState::Drifted => Self::PublishedDrifted,
            PrCorrespondenceState::Superseded => Self::Superseded,
            PrCorrespondenceState::PlanAbsent | PrCorrespondenceState::UnpublishedPlanOnly => {
                Self::NotPublished
            }
            PrCorrespondenceState::Unknown => Self::Unknown,
        }
    }
}

/// Historical validity on the immutable subject recorded in the receipt.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HistoricalValidity {
    ValidOnImmutableSubject,
    Failed,
    Tampered,
    Absent,
    Unknown,
}

/// Canonical kernel evaluation of whether recorded evidence applies NOW.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CurrentApplicability {
    Applicable,
    HistoricalValidNotCurrentlyApplicable,
    StaleCandidateMoved,
    StaleBaseMoved,
    PolicyMismatch,
    ObligationMismatch,
    ScopeMismatch,
    CustodyChanged,
    GrantMismatch,
    ExpiredHealth,
    AuthorizationWithoutExecution,
    DirtyWorktree,
    ReferenceInvalid,
    Tampered,
    Failed,
    NotProven,
}

/// Explicitly separated 6-way epistemic dispositions (#2239).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EvidenceDispositions {
    pub pass_result: PassResultDisposition,
    pub proof: ProofDisposition,
    pub verified_completion: CompletionDisposition,
    pub approval: ApprovalDisposition,
    pub publication: PublicationDisposition,
    pub readiness: OverallReadinessVerdict,
    /// Guardrail: a view of evidence is never itself evidence of current applicability.
    pub view_is_not_current_applicability: bool,
}

impl Default for EvidenceDispositions {
    fn default() -> Self {
        Self {
            pass_result: PassResultDisposition::Unknown,
            proof: ProofDisposition::NotProven,
            verified_completion: CompletionDisposition::Unverified,
            approval: ApprovalDisposition::Absent,
            publication: PublicationDisposition::NotPublished,
            readiness: OverallReadinessVerdict::NotProven,
            view_is_not_current_applicability: true,
        }
    }
}

/// Exact receipt and source binding preserving missing/unknown fields explicitly
/// without defaulting to current HEAD or inferring verification from strings.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExactReceiptBinding {
    pub subject_ref: ScopedEntityRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub obligation_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_head_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_tree_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_commit_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custody_holder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_generation: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grant_ref: Option<String>,
    pub execution_class: String,
    pub assurance_class: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recorded_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt_hash: Option<String>,
    pub historical_validity: HistoricalValidity,
    pub current_applicability: CurrentApplicability,
    pub publication_disposition: PublicationDisposition,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_binding_fields: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retained_negative_findings: Vec<String>,
}

impl Default for ExactReceiptBinding {
    fn default() -> Self {
        Self {
            subject_ref: ScopedEntityRef::new("unknown", "validation_receipt", "absent"),
            repo_id: None,
            task_id: None,
            intent_id: None,
            obligation_ids: Vec::new(),
            candidate_head_sha: None,
            candidate_tree_sha: None,
            base_commit_sha: None,
            policy_revision: None,
            policy_profile: None,
            custody_holder: None,
            lease_generation: None,
            grant_ref: None,
            execution_class: "none".to_string(),
            assurance_class: "unproven".to_string(),
            observed_at: None,
            recorded_at: None,
            receipt_hash: None,
            historical_validity: HistoricalValidity::Absent,
            current_applicability: CurrentApplicability::NotProven,
            publication_disposition: PublicationDisposition::NotPublished,
            missing_binding_fields: Vec::new(),
            retained_negative_findings: Vec::new(),
        }
    }
}

/// Typed, repo-and-kind-scoped relationship edge across
/// `intent -> obligation -> task -> custody -> effect -> proof` plus
/// `advisory_context`, never treating a join as authority.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TypedRelationshipEdge {
    pub from_ref: ScopedEntityRef,
    pub relation: String,
    pub to_ref: ScopedEntityRef,
    pub edge_authority: AuthorityEvidenceClass,
    pub corroborated: bool,
    /// Always `true`: a relationship join never grants proof or execution authority.
    pub join_is_not_authority: bool,
    pub status: String,
    pub source_ref: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ObservationCapabilityEntry {
    pub operation_id: String,
    pub cli_subcommand: String,
    pub http_route: Option<String>,
    pub schema_version: String,
    pub read_only: bool,
    pub authoritative: bool,
    pub local_support: String,
    pub cloud_support: String,
    pub pagination_mode: String,
    pub historical_subject_support: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ObservationCapabilityMatrix {
    pub schema_version: String,
    pub qualification_schema_version: String,
    pub supported_observe_versions: Vec<String>,
    pub operations: Vec<ObservationCapabilityEntry>,
    pub unsupported_paths: Vec<String>,
}

/// Canonical capability and supported-operation matrix for `decapod.observe.v1` (#2239).
pub fn build_observation_capability_matrix() -> ObservationCapabilityMatrix {
    ObservationCapabilityMatrix {
        schema_version: OBSERVE_SCHEMA_VERSION.to_string(),
        qualification_schema_version: OBSERVE_QUALIFICATION_SCHEMA_VERSION.to_string(),
        supported_observe_versions: SUPPORTED_OBSERVE_SCHEMA_VERSIONS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        operations: vec![
            ObservationCapabilityEntry {
                operation_id: "observe.specs".to_string(),
                cli_subcommand: "decapod observe specs".to_string(),
                http_route: Some("GET /observe/v1/specs".to_string()),
                schema_version: OBSERVE_SCHEMA_VERSION.to_string(),
                read_only: true,
                authoritative: false,
                local_support: "supported".to_string(),
                cloud_support: "git_and_governance_only_no_sqlite_fallback".to_string(),
                pagination_mode: "offset_limit_exact".to_string(),
                historical_subject_support: "receipt_integrity_and_staleness".to_string(),
            },
            ObservationCapabilityEntry {
                operation_id: "observe.timeline".to_string(),
                cli_subcommand: "decapod observe timeline".to_string(),
                http_route: Some("GET /observe/v1/timeline".to_string()),
                schema_version: OBSERVE_SCHEMA_VERSION.to_string(),
                read_only: true,
                authoritative: false,
                local_support: "supported".to_string(),
                cloud_support: "git_and_governance_only_no_sqlite_fallback".to_string(),
                pagination_mode: "cursor_after_seq_bounded".to_string(),
                historical_subject_support: "commit_and_event_lineage".to_string(),
            },
            ObservationCapabilityEntry {
                operation_id: "observe.workspace".to_string(),
                cli_subcommand: "decapod observe workspace".to_string(),
                http_route: Some("GET /observe/v1/workspace".to_string()),
                schema_version: OBSERVE_SCHEMA_VERSION.to_string(),
                read_only: true,
                authoritative: false,
                local_support: "supported".to_string(),
                cloud_support: "git_and_governance_only_no_sqlite_fallback".to_string(),
                pagination_mode: "offset_limit_capped".to_string(),
                historical_subject_support: "snapshot_bound_anchors".to_string(),
            },
            ObservationCapabilityEntry {
                operation_id: "observe.validation_plan".to_string(),
                cli_subcommand: "decapod observe validation-plan".to_string(),
                http_route: Some("GET /observe/v1/validation-plan".to_string()),
                schema_version: OBSERVE_SCHEMA_VERSION.to_string(),
                read_only: true,
                authoritative: false,
                local_support: "supported".to_string(),
                cloud_support: "git_and_governance_historical_and_current_no_sqlite_fallback"
                    .to_string(),
                pagination_mode: "bounded_rules_and_historical_receipts".to_string(),
                historical_subject_support: "exact_immutable_subject_and_current_applicability"
                    .to_string(),
            },
            ObservationCapabilityEntry {
                operation_id: "observe.pr_manifest".to_string(),
                cli_subcommand: "decapod observe pr-manifest".to_string(),
                http_route: Some("GET /observe/v1/pr-manifest".to_string()),
                schema_version: OBSERVE_SCHEMA_VERSION.to_string(),
                read_only: true,
                authoritative: false,
                local_support: "supported".to_string(),
                cloud_support: "git_and_governance_only_no_sqlite_fallback".to_string(),
                pagination_mode: "bounded_diff_capped".to_string(),
                historical_subject_support: "published_correspondence_and_drift".to_string(),
            },
            ObservationCapabilityEntry {
                operation_id: "observe.context_provenance".to_string(),
                cli_subcommand: "decapod observe context-provenance".to_string(),
                http_route: Some("GET /observe/v1/context-provenance".to_string()),
                schema_version: OBSERVE_SCHEMA_VERSION.to_string(),
                read_only: true,
                authoritative: false,
                local_support: "supported".to_string(),
                cloud_support: "git_and_governance_only_no_sqlite_fallback".to_string(),
                pagination_mode: "offset_limit_capped".to_string(),
                historical_subject_support: "redacted_consultation_trace".to_string(),
            },
            ObservationCapabilityEntry {
                operation_id: "observe.telemetry".to_string(),
                cli_subcommand: "decapod observe telemetry".to_string(),
                http_route: Some("GET /observe/v1/telemetry".to_string()),
                schema_version: OBSERVE_SCHEMA_VERSION.to_string(),
                read_only: true,
                authoritative: false,
                local_support: "supported".to_string(),
                cloud_support: "git_and_governance_only_no_sqlite_fallback".to_string(),
                pagination_mode: "cursor_after_seq_bounded".to_string(),
                historical_subject_support: "bucketed_time_series".to_string(),
            },
            ObservationCapabilityEntry {
                operation_id: "observe.supervisory".to_string(),
                cli_subcommand: "decapod observe supervisory".to_string(),
                http_route: None,
                schema_version: OBSERVE_SCHEMA_VERSION.to_string(),
                read_only: true,
                authoritative: false,
                local_support: "supported".to_string(),
                cloud_support: "git_and_governance_only_no_sqlite_fallback".to_string(),
                pagination_mode: "offset_limit_exact".to_string(),
                historical_subject_support: "baseline_relative_delta".to_string(),
            },
            ObservationCapabilityEntry {
                operation_id: "observe.evidence_ref".to_string(),
                cli_subcommand: "decapod observe evidence-ref".to_string(),
                http_route: Some("GET /observe/v1/evidence-ref".to_string()),
                schema_version: OBSERVE_SCHEMA_VERSION.to_string(),
                read_only: true,
                authoritative: false,
                local_support: "supported".to_string(),
                cloud_support: "git_and_governance_only_no_sqlite_fallback".to_string(),
                pagination_mode: "bounded_batch_and_cursor".to_string(),
                historical_subject_support: "immutable_commit_and_evidence_resolution".to_string(),
            },
            ObservationCapabilityEntry {
                operation_id: "observe.discover".to_string(),
                cli_subcommand: "decapod discover".to_string(),
                http_route: Some("GET /observe/v1/discover".to_string()),
                schema_version: OBSERVE_SCHEMA_VERSION.to_string(),
                read_only: true,
                authoritative: false,
                local_support: "supported".to_string(),
                cloud_support: "committed_git_tree_zero_egress_no_sqlite_fallback".to_string(),
                pagination_mode: "bounded_tree_and_blob_budget".to_string(),
                historical_subject_support: "commit_anchored_repo_inventory".to_string(),
            },
        ],
        unsupported_paths: vec![
            "hosted_cloud_datastore_readback_without_dactyl_transport".to_string(),
            "implicit_cloud_to_local_sqlite_fallback".to_string(),
            "mutating_rpc_or_http_methods_on_observe_surface".to_string(),
            "schema_versions_other_than_decapod.observe.v1".to_string(),
            "client_side_or_join_inferred_current_applicability".to_string(),
            "direct_raw_sqlite_or_second_datastore_reads_by_consumers".to_string(),
        ],
    }
}

#[derive(Debug, Clone)]
pub(crate) struct AuthoringBindingRow {
    pub worktree_id: String,
    pub task_id: String,
    pub agent_id: String,
    pub lease_generation: i64,
}

#[derive(Debug, Clone)]
pub(crate) struct ObligationRow {
    pub id: String,
    pub status: String,
    pub required_proofs: Vec<String>,
    pub state_commit_root: Option<String>,
}

/// Canonical exact requirement identity (trimmed ASCII lowercase).
/// Never matches arbitrary substrings or prose descriptions (#2952).
pub(crate) fn canonical_exact_requirement_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_ascii_lowercase())
    }
}

/// Declared legacy prefix normalization (`req:<ID>` or `requirement:<ID>`).
/// Only strips a single explicit schema prefix; never strips unrelated prefixes
/// such as `archive-` (#2952).
pub(crate) fn strip_legacy_requirement_prefix(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    for prefix in ["requirement:", "req:"] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let rest = rest.trim();
            if !rest.is_empty() {
                return Some(rest.to_string());
            }
        }
    }
    None
}

/// Extract an explicit structured requirement reference from a duty/link token
/// (`requirement:<ID>`, `req:<ID>`, or `covers:<ID>`). Free-form display text
/// is never interpreted as a requirement mapping (#2952).
pub(crate) fn extract_explicit_requirement_ref(token: &str) -> Option<String> {
    let trimmed = token.trim();
    let lower = trimmed.to_ascii_lowercase();
    for prefix in ["requirement:", "req:", "covers:"] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let rest = rest.trim();
            if !rest.is_empty() && !rest.chars().any(char::is_whitespace) {
                return Some(rest.to_string());
            }
        }
    }
    None
}

/// Result of resolving an accepted requirement ID against claims, plan criteria,
/// canonical obligations, and explicit relationships using exact identity (#2952).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RequirementMatchOutcome {
    Mapped {
        matched_claim_ids: Vec<String>,
        matched_obligation_ids: Vec<String>,
        matched_plan_criteria: Vec<String>,
        mapping_kind: &'static str,
    },
    AmbiguousAlias {
        candidates: Vec<String>,
        detail: String,
    },
    Unmapped,
}

/// Shared exact-identity requirement matcher used identically by both
/// `validation_plan` and `qualification` projections (#2952).
pub(crate) fn resolve_requirement_mapping(
    req_id: &str,
    doc: Option<&GovernanceDocument>,
    plan: Option<&GovernedPlan>,
    obligations: &[ObligationRow],
    explicit_mappings: &BTreeMap<String, Vec<String>>,
) -> RequirementMatchOutcome {
    let Some(req_exact) = canonical_exact_requirement_id(req_id) else {
        return RequirementMatchOutcome::Unmapped;
    };
    let req_stripped_legacy = strip_legacy_requirement_prefix(req_id);
    let req_canonical_base = req_stripped_legacy.as_deref().unwrap_or(req_exact.as_str());

    let mut matched_claims: BTreeSet<String> = BTreeSet::new();
    let mut matched_obligations: BTreeSet<String> = BTreeSet::new();
    let mut matched_criteria: BTreeSet<String> = BTreeSet::new();
    let mut mapping_kind: Option<&'static str> = None;

    if let Some(doc) = doc {
        // 1. Exact claim key match (trimmed, case-insensitive). Duplicate distinct keys
        //    normalizing to the same exact ID remain an unresolved ambiguous alias.
        let mut exact_claim_hits: Vec<String> = doc
            .claims
            .keys()
            .filter(|cid| {
                canonical_exact_requirement_id(cid).as_deref() == Some(req_exact.as_str())
            })
            .cloned()
            .collect();
        exact_claim_hits.sort();
        if exact_claim_hits.len() > 1 {
            return RequirementMatchOutcome::AmbiguousAlias {
                candidates: exact_claim_hits.clone(),
                detail: format!(
                    "requirement '{}' matches multiple distinct claim keys by normalization: {}",
                    req_id,
                    exact_claim_hits.join(", ")
                ),
            };
        }
        if let Some(cid) = exact_claim_hits.into_iter().next() {
            matched_claims.insert(cid);
            mapping_kind = Some("exact_claim_id");
        } else {
            // 2. Unambiguous declared legacy prefix form (`req:<ID>` / `requirement:<ID>`).
            let mut legacy_claim_hits: Vec<String> = doc
                .claims
                .keys()
                .filter(|cid| {
                    let cid_exact = canonical_exact_requirement_id(cid);
                    let cid_legacy = strip_legacy_requirement_prefix(cid);
                    (cid_legacy.as_deref() == Some(req_exact.as_str()))
                        || (req_stripped_legacy.is_some()
                            && cid_exact.as_deref() == req_stripped_legacy.as_deref())
                        || (req_stripped_legacy.is_some()
                            && cid_legacy.is_some()
                            && cid_legacy.as_deref() == req_stripped_legacy.as_deref())
                })
                .cloned()
                .collect();
            legacy_claim_hits.sort();
            if legacy_claim_hits.len() > 1 {
                return RequirementMatchOutcome::AmbiguousAlias {
                    candidates: legacy_claim_hits.clone(),
                    detail: format!(
                        "requirement '{}' matches multiple legacy claim aliases: {}",
                        req_id,
                        legacy_claim_hits.join(", ")
                    ),
                };
            }
            if let Some(cid) = legacy_claim_hits.into_iter().next() {
                matched_claims.insert(cid);
                mapping_kind = Some("legacy_alias");
            }
        }

        // 3. Explicit structured requirement mappings recorded on claims (`derived_duties`).
        for (cid, claim) in &doc.claims {
            let explicitly_covers = claim.derived_duties.iter().any(|duty| {
                extract_explicit_requirement_ref(duty)
                    .is_some_and(|target| target == req_exact || target == req_canonical_base)
            });
            if explicitly_covers {
                matched_claims.insert(cid.clone());
                mapping_kind.get_or_insert("explicit_mapping");
            }
        }

        // 4. Caller-supplied explicit mapping keys pointing to existing claims in `doc.claims`.
        //    Conflicting alias keys normalizing to the same requirement stay unresolved.
        let matching_map_keys: Vec<(&String, &Vec<String>)> = explicit_mappings
            .iter()
            .filter(|(k, _)| {
                canonical_exact_requirement_id(k).as_deref() == Some(req_exact.as_str())
                    || strip_legacy_requirement_prefix(k).as_deref() == Some(req_canonical_base)
            })
            .collect();
        if matching_map_keys.len() > 1 {
            let distinct_target_sets: BTreeSet<Vec<String>> = matching_map_keys
                .iter()
                .map(|(_, targets)| {
                    let mut v: Vec<String> = targets
                        .iter()
                        .filter_map(|t| canonical_exact_requirement_id(t))
                        .collect();
                    v.sort();
                    v.dedup();
                    v
                })
                .collect();
            if distinct_target_sets.len() > 1 {
                let mut candidates: Vec<String> = matching_map_keys
                    .iter()
                    .map(|(k, _)| (*k).clone())
                    .collect();
                candidates.sort();
                return RequirementMatchOutcome::AmbiguousAlias {
                    candidates: candidates.clone(),
                    detail: format!(
                        "requirement '{}' has conflicting explicit mapping aliases: {}",
                        req_id,
                        candidates.join(", ")
                    ),
                };
            }
        }
        for (_, targets) in matching_map_keys {
            for target in targets {
                let Some(target_exact) = canonical_exact_requirement_id(target) else {
                    continue;
                };
                let mut target_hits: Vec<String> = doc
                    .claims
                    .keys()
                    .filter(|cid| {
                        canonical_exact_requirement_id(cid).as_deref()
                            == Some(target_exact.as_str())
                    })
                    .cloned()
                    .collect();
                target_hits.sort();
                if target_hits.len() > 1 {
                    return RequirementMatchOutcome::AmbiguousAlias {
                        candidates: target_hits.clone(),
                        detail: format!(
                            "explicit mapping target '{}' for requirement '{}' is ambiguous: {}",
                            target,
                            req_id,
                            target_hits.join(", ")
                        ),
                    };
                }
                if let Some(cid) = target_hits.into_iter().next() {
                    matched_claims.insert(cid);
                    mapping_kind.get_or_insert("explicit_mapping");
                }
            }
        }
    }

    // 5. Accepted plan criteria matched by exact criterion_id or explicit linked_duty_ids.
    if let Some(plan) = plan {
        for criterion in &plan.acceptance_criteria {
            let exact_crit = canonical_exact_requirement_id(&criterion.criterion_id).as_deref()
                == Some(req_exact.as_str())
                || strip_legacy_requirement_prefix(&criterion.criterion_id).as_deref()
                    == Some(req_canonical_base);
            let linked = criterion.linked_duty_ids.iter().any(|duty| {
                canonical_exact_requirement_id(duty).as_deref() == Some(req_exact.as_str())
                    || extract_explicit_requirement_ref(duty)
                        .is_some_and(|target| target == req_exact || target == req_canonical_base)
            });
            if exact_crit || linked {
                matched_criteria.insert(criterion.criterion_id.clone());
                mapping_kind.get_or_insert("plan_criterion");
            }
        }
    }

    // 6. Canonical obligations matched by exact ID (or legacy prefix), pulling in
    //    explicitly referenced claim IDs from `required_proofs`.
    let mut obl_hits: Vec<&ObligationRow> = obligations
        .iter()
        .filter(|o| {
            canonical_exact_requirement_id(&o.id).as_deref() == Some(req_exact.as_str())
                || strip_legacy_requirement_prefix(&o.id).as_deref() == Some(req_canonical_base)
        })
        .collect();
    obl_hits.sort_by(|a, b| a.id.cmp(&b.id));
    if obl_hits.len() > 1 {
        let candidates: Vec<String> = obl_hits.iter().map(|o| o.id.clone()).collect();
        return RequirementMatchOutcome::AmbiguousAlias {
            candidates: candidates.clone(),
            detail: format!(
                "requirement '{}' matches multiple canonical obligations by alias: {}",
                req_id,
                candidates.join(", ")
            ),
        };
    }
    for obl in obl_hits {
        matched_obligations.insert(obl.id.clone());
        mapping_kind.get_or_insert("canonical_obligation");
        if let Some(doc) = doc {
            for pref in &obl.required_proofs {
                if let Some(pref_exact) = canonical_exact_requirement_id(pref) {
                    for cid in doc.claims.keys() {
                        if canonical_exact_requirement_id(cid).as_deref()
                            == Some(pref_exact.as_str())
                        {
                            matched_claims.insert(cid.clone());
                        }
                    }
                }
            }
        }
    }

    if matched_claims.is_empty() && matched_obligations.is_empty() && matched_criteria.is_empty() {
        RequirementMatchOutcome::Unmapped
    } else {
        RequirementMatchOutcome::Mapped {
            matched_claim_ids: matched_claims.into_iter().collect(),
            matched_obligation_ids: matched_obligations.into_iter().collect(),
            matched_plan_criteria: matched_criteria.into_iter().collect(),
            mapping_kind: mapping_kind.unwrap_or("explicit_mapping"),
        }
    }
}

/// Check whether a canonical `met` obligation carries an applicable current
/// proof reference (either referencing proven claim(s) with non-invalidated
/// current proof refs, or citing explicit proof artifact references bound to
/// the current commit) (#2952).
pub(crate) fn obligation_has_current_proof(
    obl: &ObligationRow,
    doc: Option<&GovernanceDocument>,
    head_commit: Option<&str>,
) -> bool {
    if let Some(commit) = obl
        .state_commit_root
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && head_commit != Some(commit)
    {
        return false;
    }

    let non_empty_refs: Vec<&str> = obl
        .required_proofs
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if non_empty_refs.is_empty() {
        return false;
    }

    for pref in non_empty_refs {
        if let Some(doc) = doc
            && let Some((_, claim)) = doc.claims.iter().find(|(cid, _)| {
                canonical_exact_requirement_id(cid) == canonical_exact_requirement_id(pref)
            })
        {
            let invalidated = claim.all_invalidated_proof_refs();
            let has_applicable_proof = claim
                .proof_refs
                .iter()
                .any(|r| !r.trim().is_empty() && !invalidated.contains(r));
            let supported = matches!(
                claim.status.to_ascii_lowercase().as_str(),
                "supported" | "verified" | "proven"
            );
            if !supported || !has_applicable_proof || claim.has_open_challenges() {
                return false;
            }
            continue;
        }
        let looks_like_direct_proof_ref = pref.contains("::")
            || pref.contains("://")
            || pref.starts_with("sha256:")
            || pref.starts_with("git:")
            || pref.contains('/');
        if !looks_like_direct_proof_ref {
            return false;
        }
    }

    true
}

#[derive(Debug, Clone)]
pub(crate) struct ApprovalRow {
    pub approval_id: String,
    pub expired: bool,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct HealthReadback {
    pub available: bool,
    pub total_claims: usize,
    pub expired_claims: Vec<String>,
    pub unhealthy_claims: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct LocalQualificationDbState {
    pub tasks: Vec<TaskRecordView>,
    pub authoring_bindings: Vec<AuthoringBindingRow>,
    pub obligations: Vec<ObligationRow>,
    pub approvals: Vec<ApprovalRow>,
    pub health: HealthReadback,
    pub verification_events: Vec<Value>,
}

fn parse_epoch_seconds(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let stripped = trimmed.strip_suffix('Z').unwrap_or(trimmed);
    if let Ok(v) = stripped.parse::<u64>() {
        return Some(v);
    }
    let (date_part, time_part) = stripped.split_once('T')?;
    let mut d = date_part.split('-');
    let year: i64 = d.next()?.parse().ok()?;
    let month: u32 = d.next()?.parse().ok()?;
    let day: u32 = d.next()?.parse().ok()?;
    let time_core = time_part.split('.').next()?.split('+').next()?;
    let mut t = time_core.split(':');
    let hour: u32 = t.next()?.parse().ok()?;
    let minute: u32 = t.next()?.parse().ok()?;
    let second: u32 = t.next()?.parse().ok()?;
    // Howard Hinnant civil-from-days inverse for UTC epoch seconds.
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u32;
    let m = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe as i64 - 719_468;
    if days < 0 {
        return None;
    }
    Some((days as u64) * 86_400 + (hour as u64) * 3_600 + (minute as u64) * 60 + (second as u64))
}

fn current_epoch_seconds() -> u64 {
    parse_epoch_seconds(&time::now_epoch_z()).unwrap_or(0)
}

/// Strictly read-only loader for canonical SQLite tables used by qualification.
/// Never opens SQLite when `is_cloud == true` (zero implicit backend fallback).
pub(crate) fn load_qualification_db_state_readonly(
    data_root: &Path,
    is_cloud: bool,
    tasks: Vec<TaskRecordView>,
    now_epoch_s: u64,
) -> LocalQualificationDbState {
    if is_cloud {
        return LocalQualificationDbState::default();
    }
    let mut state = LocalQualificationDbState {
        tasks,
        ..Default::default()
    };
    let Ok(Some(conn)) = open_sqlite_readonly(data_root) else {
        return state;
    };

    // 1. Authoring bindings
    if let Ok(mut stmt) = conn.prepare(
        "SELECT worktree_id, task_id, agent_id, lease_generation
         FROM authoring_bindings
         ORDER BY task_id ASC
         LIMIT 256",
    ) && let Ok(rows) = stmt.query_map([], |row| {
        Ok(AuthoringBindingRow {
            worktree_id: row.get(0)?,
            task_id: row.get(1)?,
            agent_id: row.get(2)?,
            lease_generation: row.get(3)?,
        })
    }) {
        state.authoring_bindings = rows.filter_map(Result::ok).collect();
    }

    // 2. Obligations (prefer full proof-bearing columns; fall back cleanly for legacy fixtures)
    if let Ok(mut stmt) = conn.prepare(
        "SELECT id, status, required_proofs, state_commit_root
         FROM obligations
         ORDER BY id ASC
         LIMIT 256",
    ) && let Ok(rows) = stmt.query_map([], |row| {
        let raw_proofs: Option<String> = row.get(2)?;
        let required_proofs = raw_proofs
            .as_deref()
            .and_then(|raw| serde_json::from_str::<Vec<String>>(raw).ok())
            .unwrap_or_default();
        let state_commit_root: Option<String> = row.get(3)?;
        Ok(ObligationRow {
            id: row.get(0)?,
            status: row.get(1)?,
            required_proofs,
            state_commit_root,
        })
    }) {
        state.obligations = rows.filter_map(Result::ok).collect();
    } else if let Ok(mut stmt) = conn.prepare(
        "SELECT id, status
         FROM obligations
         ORDER BY id ASC
         LIMIT 256",
    ) && let Ok(rows) = stmt.query_map([], |row| {
        Ok(ObligationRow {
            id: row.get(0)?,
            status: row.get(1)?,
            required_proofs: Vec::new(),
            state_commit_root: None,
        })
    }) {
        state.obligations = rows.filter_map(Result::ok).collect();
    }

    // 3. Approvals / grants
    if let Ok(mut stmt) = conn.prepare(
        "SELECT approval_id, expires_at
         FROM approvals
         ORDER BY ts DESC
         LIMIT 128",
    ) && let Ok(rows) = stmt.query_map([], |row| {
        let expires_at: Option<String> = row.get(1)?;
        let expired = expires_at
            .as_deref()
            .and_then(parse_epoch_seconds)
            .is_some_and(|exp| now_epoch_s > 0 && exp < now_epoch_s);
        Ok(ApprovalRow {
            approval_id: row.get(0)?,
            expired,
        })
    }) {
        state.approvals = rows.filter_map(Result::ok).collect();
    }

    // 4. Health claims, proof events, and health_cache
    if let Ok(mut stmt) = conn.prepare("SELECT id FROM claims ORDER BY id ASC LIMIT 256")
        && let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(0))
    {
        let claim_ids: Vec<String> = rows.filter_map(Result::ok).collect();
        state.health.available = true;
        state.health.total_claims = claim_ids.len();

        let mut cached_states: BTreeMap<String, String> = BTreeMap::new();
        if let Ok(mut cstmt) =
            conn.prepare("SELECT claim_id, computed_state FROM health_cache LIMIT 256")
            && let Ok(crows) = cstmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
        {
            for (cid, st) in crows.filter_map(Result::ok) {
                cached_states.insert(cid, st);
            }
        }

        let mut latest_proof: BTreeMap<String, (String, String, i64)> = BTreeMap::new();
        if let Ok(mut pstmt) = conn.prepare(
            "SELECT claim_id, ts, result, sla_seconds
             FROM proof_events
             ORDER BY rowid ASC
             LIMIT 1024",
        ) && let Ok(prows) = pstmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
            ))
        }) {
            for (cid, ts, result, sla) in prows.filter_map(Result::ok) {
                latest_proof.insert(cid, (ts, result, sla));
            }
        }

        for cid in claim_ids {
            let mut is_expired = false;
            let mut is_unhealthy = false;
            if let Some(st) = cached_states.get(&cid) {
                let upper = st.to_ascii_uppercase();
                if upper == "STALE" || upper == "EXPIRED" {
                    is_expired = true;
                } else if upper == "CONTRADICTED" || upper == "FAILED" {
                    is_unhealthy = true;
                }
            }
            if let Some((ts, result, sla)) = latest_proof.get(&cid) {
                if !result.eq_ignore_ascii_case("pass") {
                    is_unhealthy = true;
                }
                if *sla >= 0
                    && let Some(ev_epoch) = parse_epoch_seconds(ts)
                    && now_epoch_s > 0
                    && ev_epoch.saturating_add(*sla as u64) < now_epoch_s
                {
                    is_expired = true;
                }
            }
            if is_expired {
                state.health.expired_claims.push(cid.clone());
            }
            if is_unhealthy {
                state.health.unhealthy_claims.push(cid);
            }
        }
    }

    // 5. Canonical verification history events (commit-addressed)
    if let Ok(mut stmt) = conn.prepare(
        "SELECT ts, subject_id, payload
         FROM events
         WHERE stream = 'verification' AND subject_kind = 'commit'
         ORDER BY seq DESC
         LIMIT 64",
    ) && let Ok(rows) = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    }) {
        for (ts, subject_id, payload_str) in rows.filter_map(Result::ok) {
            if let Ok(mut val) = serde_json::from_str::<Value>(&payload_str) {
                if let Some(obj) = val.as_object_mut() {
                    obj.entry("_event_ts".to_string())
                        .or_insert_with(|| Value::String(ts));
                    obj.entry("_subject_commit".to_string())
                        .or_insert_with(|| Value::String(subject_id));
                }
                state.verification_events.push(val);
            }
        }
    }

    state
}

struct ReceiptBindingInputs<'a> {
    repo_root: &'a Path,
    snapshot: &'a ObservationSnapshot,
    raw_receipt: Option<&'a Value>,
    receipt_summary: &'a ReceiptIntegrityProjection,
    doc: Option<&'a GovernanceDocument>,
    plan: Option<&'a GovernedPlan>,
    publication_disposition: PublicationDisposition,
    custody_holder: Option<String>,
    lease_generation: Option<i64>,
    grant_ref: Option<String>,
}

fn inspect_receipt_binding_from_raw(inputs: ReceiptBindingInputs<'_>) -> ExactReceiptBinding {
    let ReceiptBindingInputs {
        repo_root,
        snapshot,
        raw_receipt,
        receipt_summary,
        doc,
        plan,
        publication_disposition,
        custody_holder,
        lease_generation,
        grant_ref,
    } = inputs;
    let parsed: Option<ValidationReceipt> =
        raw_receipt.and_then(|v| serde_json::from_value::<ValidationReceipt>(v.clone()).ok());

    let recorded_sha = receipt_summary
        .git_revision
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    let candidate_tree_sha = recorded_sha.as_deref().and_then(|sha| {
        run_git_stdout_trimmed(repo_root, &["rev-parse", &format!("{sha}^{{tree}}")])
    });
    let base_commit_sha = doc
        .and_then(|d| d.change.as_ref().map(|c| c.base_commit.clone()))
        .filter(|s| !s.trim().is_empty());
    let task_id = doc
        .and_then(|d| d.sections.get("trajectory"))
        .and_then(|t| t.get("task_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            plan.and_then(|p| {
                let unique: BTreeSet<&str> = p
                    .todo_ids
                    .iter()
                    .map(String::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect();
                if unique.len() == 1 {
                    unique.into_iter().next().map(ToOwned::to_owned)
                } else {
                    None
                }
            })
        });
    let intent_id = doc
        .and_then(|d| d.sections.get("trajectory"))
        .and_then(|t| t.get("intent_id"))
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .or_else(|| doc.and_then(|d| d.intents.keys().next().cloned()));
    let obligation_ids: Vec<String> = doc
        .map(|d| d.claims.keys().cloned().collect())
        .unwrap_or_default();

    let policy_revision = parsed
        .as_ref()
        .map(|r| r.validation_epoch.epoch_id.clone())
        .filter(|s| !s.trim().is_empty());
    let policy_profile = parsed
        .as_ref()
        .map(|r| r.validation_epoch.validation_profile.clone())
        .filter(|s| !s.trim().is_empty());
    let recorded_at = doc
        .and_then(|d| d.sections.get("plan"))
        .and_then(|p| p.get("updated_at"))
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .or_else(|| {
            recorded_sha.as_deref().and_then(|sha| {
                run_git_stdout_trimmed(repo_root, &["show", "-s", "--format=%cI", sha])
            })
        });

    let mut missing_binding_fields = Vec::new();
    if recorded_sha.is_none() {
        missing_binding_fields.push("candidate_head_sha".to_string());
    }
    if candidate_tree_sha.is_none() {
        missing_binding_fields.push("candidate_tree_sha".to_string());
    }
    if base_commit_sha.is_none() {
        missing_binding_fields.push("base_commit_sha".to_string());
    }
    if task_id.is_none() {
        missing_binding_fields.push("task_id".to_string());
    }
    if intent_id.is_none() {
        missing_binding_fields.push("intent_id".to_string());
    }
    if policy_revision.is_none() {
        missing_binding_fields.push("policy_revision".to_string());
    }
    if receipt_summary.receipt_hash.is_none() {
        missing_binding_fields.push("receipt_hash".to_string());
    }

    let mut retained_negative_findings = Vec::new();
    if let Some(ref err) = receipt_summary.integrity_error {
        retained_negative_findings.push(format!("receipt_integrity_error:{err}"));
    }
    if let Some(ref r) = parsed {
        if let Some(ref failures) = r.failures {
            for f in failures {
                retained_negative_findings.push(format!("failure:{f}"));
            }
        }
        if let Some(ref warnings) = r.warnings {
            for w in warnings {
                retained_negative_findings.push(format!("warning:{w}"));
            }
        }
        for df in &r.drift_findings {
            retained_negative_findings.push(format!("drift:{:?}:{}", df.class, df.surface));
        }
    }

    // Never infer verification from a status == "ok" / "pass" / "success" string!
    let status_claims_pass = receipt_summary
        .status
        .as_deref()
        .map(|s| {
            let l = s.to_ascii_lowercase();
            l == "ok" || l == "pass" || l == "passed" || l == "success"
        })
        .unwrap_or(false);
    let genuinely_verified = receipt_summary.present
        && receipt_summary.integrity_valid
        && !receipt_summary.forged_or_tampered
        && receipt_summary.fail_count == 0
        && receipt_summary.pass_count > 0
        && recorded_sha.is_some();

    if status_claims_pass && !genuinely_verified {
        retained_negative_findings.push(
            "UNVERIFIED_SUCCESS_STRING_REJECTED: receipt status claims pass without valid integrity, non-zero pass_count, zero failures, and exact commit binding".to_string(),
        );
    }

    let historical_validity = if !receipt_summary.present {
        HistoricalValidity::Absent
    } else if receipt_summary.forged_or_tampered {
        HistoricalValidity::Tampered
    } else if receipt_summary.fail_count > 0 {
        HistoricalValidity::Failed
    } else if genuinely_verified {
        HistoricalValidity::ValidOnImmutableSubject
    } else {
        HistoricalValidity::Unknown
    };

    let execution_class = if !receipt_summary.present {
        "none".to_string()
    } else if parsed
        .as_ref()
        .and_then(|r| r.ci_prediction.as_ref())
        .is_some()
    {
        "ci_predicted_or_remote".to_string()
    } else {
        "local_validation".to_string()
    };

    let assurance_class = if genuinely_verified {
        "cryptographic_receipt".to_string()
    } else if receipt_summary.present {
        "unverified_receipt".to_string()
    } else {
        "unproven".to_string()
    };

    let subject_id = recorded_sha
        .clone()
        .unwrap_or_else(|| "receipt:unpinned_or_absent".to_string());

    ExactReceiptBinding {
        subject_ref: ScopedEntityRef::new(
            &snapshot.repository.repo_id,
            "validation_receipt",
            subject_id,
        ),
        repo_id: Some(snapshot.repository.repo_id.clone()),
        task_id,
        intent_id,
        obligation_ids,
        candidate_head_sha: recorded_sha,
        candidate_tree_sha,
        base_commit_sha,
        policy_revision,
        policy_profile,
        custody_holder,
        lease_generation,
        grant_ref,
        execution_class,
        assurance_class,
        observed_at: Some(snapshot.observed_at.clone()),
        recorded_at,
        receipt_hash: receipt_summary.receipt_hash.clone(),
        historical_validity,
        current_applicability: CurrentApplicability::NotProven,
        publication_disposition,
        missing_binding_fields,
        retained_negative_findings,
    }
}

/// Inspect historical immutable evidence bound to a specific commit SHA from
/// Git (`git show <sha>:.decapod/governance.json`) and canonical Local SQLite
/// verification events (`stream = 'verification'`). Works read-only in both
/// Local and Cloud profiles without mutating state or inventing a second store.
fn inspect_historical_subject_bindings(
    repo_root: &Path,
    snapshot: &ObservationSnapshot,
    subject_sha: Option<&str>,
    current_receipt: &ExactReceiptBinding,
    verification_events: &[Value],
) -> Vec<ExactReceiptBinding> {
    let mut bindings: Vec<ExactReceiptBinding> = Vec::new();
    let mut seen_keys: BTreeSet<(String, String)> = BTreeSet::new();

    // 1. If the current governance.json holds a valid historical receipt for commit A
    //    even after HEAD moved to B, preserve it explicitly as historical evidence on A.
    if current_receipt.historical_validity == HistoricalValidity::ValidOnImmutableSubject
        && let Some(ref rec_sha) = current_receipt.candidate_head_sha
        && snapshot.worktree.head_commit.as_deref() != Some(rec_sha.as_str())
    {
        let mut hist = current_receipt.clone();
        hist.current_applicability = CurrentApplicability::HistoricalValidNotCurrentlyApplicable;
        let key = (
            rec_sha.clone(),
            hist.receipt_hash.clone().unwrap_or_default(),
        );
        if seen_keys.insert(key) {
            bindings.push(hist);
        }
    }

    // 2. If an explicit immutable `subject_sha` was requested, inspect its committed
    //    `.decapod/governance.json` directly from Git (works in BOTH Local & Cloud!).
    if let Some(sha) = subject_sha.map(str::trim).filter(|s| !s.is_empty())
        && let Some(resolved_sha) =
            run_git_stdout_trimmed(repo_root, &["rev-parse", "--verify", sha])
        && let Some(bytes) = run_git_readonly(
            repo_root,
            &["show", &format!("{resolved_sha}:{GOVERNANCE_PATH}")],
        )
        && let Ok(hist_doc) = serde_json::from_slice::<GovernanceDocument>(&bytes)
    {
        let raw_val = hist_doc.sections.get("validation");
        let summary =
            crate::core::observability_projections::specs::inspect_validation_receipt_value(
                raw_val,
                Some(&resolved_sha),
            );
        let hist_plan: Option<GovernedPlan> = hist_doc
            .sections
            .get("plan")
            .and_then(|v| serde_json::from_value(v.clone()).ok());
        let mut binding = inspect_receipt_binding_from_raw(ReceiptBindingInputs {
            repo_root,
            snapshot,
            raw_receipt: raw_val,
            receipt_summary: &summary,
            doc: Some(&hist_doc),
            plan: hist_plan.as_ref(),
            publication_disposition: PublicationDisposition::Unknown,
            custody_holder: None,
            lease_generation: None,
            grant_ref: None,
        });
        // If receipt was committed inside `resolved_sha` and bound to `resolved_sha`
        // (or a parent), preserve exact recorded candidate SHA (never overwrite with HEAD).
        let matches_current_head = snapshot.worktree.head_commit.as_deref()
            == binding.candidate_head_sha.as_deref()
            && snapshot.worktree.head_commit.is_some();
        binding.current_applicability = match binding.historical_validity {
            HistoricalValidity::ValidOnImmutableSubject if !matches_current_head => {
                CurrentApplicability::HistoricalValidNotCurrentlyApplicable
            }
            HistoricalValidity::ValidOnImmutableSubject => CurrentApplicability::NotProven,
            HistoricalValidity::Tampered => CurrentApplicability::Tampered,
            HistoricalValidity::Failed => CurrentApplicability::Failed,
            _ => CurrentApplicability::NotProven,
        };
        let key = (
            binding
                .candidate_head_sha
                .clone()
                .unwrap_or_else(|| resolved_sha.clone()),
            binding.receipt_hash.clone().unwrap_or_default(),
        );
        if seen_keys.insert(key) {
            bindings.push(binding);
        }
    }

    // 3. Canonical verification history events from SQLite (`stream = 'verification'`).
    let resolved_filter = subject_sha
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            run_git_stdout_trimmed(repo_root, &["rev-parse", "--verify", s])
                .unwrap_or_else(|| s.to_string())
        });

    for ev in verification_events {
        let cand_sha = ev
            .get("candidate_sha")
            .or_else(|| ev.get("_subject_commit"))
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        if let Some(ref want) = resolved_filter
            && cand_sha.as_deref() != Some(want.as_str())
        {
            continue;
        }
        let rec_id = ev
            .get("record_id")
            .or_else(|| ev.get("receipt_hash"))
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let key = (
            cand_sha.clone().unwrap_or_default(),
            rec_id.clone().unwrap_or_default(),
        );
        if !seen_keys.insert(key) {
            continue;
        }
        let status = ev
            .get("status")
            .or_else(|| ev.pointer("/proof/status"))
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        let passed = status.eq_ignore_ascii_case("pass")
            || status.eq_ignore_ascii_case("passed")
            || status.eq_ignore_ascii_case("verified");
        let historical_validity = if passed && cand_sha.is_some() {
            HistoricalValidity::ValidOnImmutableSubject
        } else if status.eq_ignore_ascii_case("fail") || status.eq_ignore_ascii_case("failed") {
            HistoricalValidity::Failed
        } else {
            HistoricalValidity::Unknown
        };
        let matches_head =
            snapshot.worktree.head_commit.is_some() && snapshot.worktree.head_commit == cand_sha;
        let current_applicability = match historical_validity {
            HistoricalValidity::ValidOnImmutableSubject if !matches_head => {
                CurrentApplicability::HistoricalValidNotCurrentlyApplicable
            }
            HistoricalValidity::Failed => CurrentApplicability::Failed,
            _ => CurrentApplicability::NotProven,
        };
        let tree_sha = cand_sha.as_deref().and_then(|sha| {
            run_git_stdout_trimmed(repo_root, &["rev-parse", &format!("{sha}^{{tree}}")])
        });
        let base_sha = ev
            .pointer("/proof/material/base_commit")
            .or_else(|| ev.get("base_commit"))
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let policy_rev = ev
            .pointer("/proof/validation_epoch/epoch_id")
            .or_else(|| ev.get("policy_revision"))
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let policy_prof = ev
            .pointer("/proof/validation_epoch/validation_profile")
            .or_else(|| ev.get("validation_profile"))
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let task_id = ev
            .pointer("/task_binding/task_id")
            .or_else(|| ev.get("task_id"))
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let recorded_at = ev
            .get("recorded_at")
            .or_else(|| ev.get("_event_ts"))
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);

        let mut missing = Vec::new();
        if cand_sha.is_none() {
            missing.push("candidate_head_sha".to_string());
        }
        if policy_rev.is_none() {
            missing.push("policy_revision".to_string());
        }
        if base_sha.is_none() {
            missing.push("base_commit_sha".to_string());
        }

        bindings.push(ExactReceiptBinding {
            subject_ref: ScopedEntityRef::new(
                &snapshot.repository.repo_id,
                "historical_validation_record",
                cand_sha
                    .clone()
                    .unwrap_or_else(|| "commit:unknown".to_string()),
            ),
            repo_id: Some(snapshot.repository.repo_id.clone()),
            task_id,
            intent_id: None,
            obligation_ids: Vec::new(),
            candidate_head_sha: cand_sha,
            candidate_tree_sha: tree_sha,
            base_commit_sha: base_sha,
            policy_revision: policy_rev,
            policy_profile: policy_prof,
            custody_holder: ev
                .pointer("/task_binding/actor")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned),
            lease_generation: ev
                .pointer("/task_binding/lease_generation")
                .and_then(Value::as_i64),
            grant_ref: None,
            execution_class: "canonical_verification_history".to_string(),
            assurance_class: if passed {
                "recorded_fact".to_string()
            } else {
                "unproven".to_string()
            },
            observed_at: Some(snapshot.observed_at.clone()),
            recorded_at,
            receipt_hash: rec_id,
            historical_validity,
            current_applicability,
            publication_disposition: PublicationDisposition::Unknown,
            missing_binding_fields: missing,
            retained_negative_findings: Vec::new(),
        });
    }

    bindings
}

/// Build scoped typed relationship paths across
/// `intent -> obligation -> task -> custody -> effect -> proof` plus
/// `advisory_context`, never treating any join as proof authority (#2239 / #2277).
pub(crate) fn build_typed_relationship_paths(
    snapshot: &ObservationSnapshot,
    doc: Option<&GovernanceDocument>,
    plan: Option<&GovernedPlan>,
    tasks: &[TaskRecordView],
    obligations: &[ObligationRow],
    receipt_binding: &ExactReceiptBinding,
    spec_paths: &[String],
) -> Vec<TypedRelationshipEdge> {
    let repo_id = &snapshot.repository.repo_id;
    let mut edges = Vec::new();

    let intent_id = receipt_binding
        .intent_id
        .clone()
        .or_else(|| doc.and_then(|d| d.intents.keys().next().cloned()))
        .unwrap_or_else(|| "intent:unrecorded".to_string());
    let intent_ref = ScopedEntityRef::new(repo_id, "intent", &intent_id);

    // 1. intent -> obligation (from canonical obligations table + governance claims)
    let mut emitted_obligations: BTreeSet<String> = BTreeSet::new();
    for obl in obligations {
        emitted_obligations.insert(obl.id.clone());
        edges.push(TypedRelationshipEdge {
            from_ref: intent_ref.clone(),
            relation: "intent_to_obligation".to_string(),
            to_ref: ScopedEntityRef::new(repo_id, "obligation", &obl.id),
            edge_authority: AuthorityEvidenceClass::RecordedObservation,
            corroborated: true,
            join_is_not_authority: true,
            status: obl.status.clone(),
            source_ref: ".decapod/data/decapod.db#obligations".to_string(),
        });
    }
    if let Some(d) = doc {
        for (claim_id, claim) in &d.claims {
            if emitted_obligations.insert(claim_id.clone()) {
                edges.push(TypedRelationshipEdge {
                    from_ref: intent_ref.clone(),
                    relation: "intent_to_obligation".to_string(),
                    to_ref: ScopedEntityRef::new(repo_id, "obligation", claim_id),
                    edge_authority: AuthorityEvidenceClass::AgentDeclaration,
                    corroborated: !claim.proof_refs.is_empty(),
                    join_is_not_authority: true,
                    status: claim.status.clone(),
                    source_ref: format!("{GOVERNANCE_PATH}#/claims/{claim_id}"),
                });
            }
        }
    }

    // 2. obligation -> task & task -> custody
    let primary_obl = emitted_obligations
        .iter()
        .next()
        .cloned()
        .unwrap_or_else(|| "obligation:unrecorded".to_string());
    let primary_obl_ref = ScopedEntityRef::new(repo_id, "obligation", &primary_obl);

    for task in tasks.iter().take(64) {
        let task_ref = ScopedEntityRef::new(repo_id, "task", &task.id);
        edges.push(TypedRelationshipEdge {
            from_ref: primary_obl_ref.clone(),
            relation: "obligation_to_task".to_string(),
            to_ref: task_ref.clone(),
            edge_authority: AuthorityEvidenceClass::RecordedObservation,
            corroborated: true,
            join_is_not_authority: true,
            status: task.status.clone(),
            source_ref: format!(".decapod/data/decapod.db#tasks/{}", task.id),
        });

        let holder = if !task.assigned_to.trim().is_empty() {
            task.assigned_to.as_str()
        } else if !task.owner.trim().is_empty() {
            task.owner.as_str()
        } else {
            "unassigned"
        };
        let custody_id = format!("{}@gen:{}", holder, task.lease_generation);
        let custody_ref = ScopedEntityRef::new(repo_id, "custody", &custody_id);
        edges.push(TypedRelationshipEdge {
            from_ref: task_ref,
            relation: "task_to_custody".to_string(),
            to_ref: custody_ref.clone(),
            edge_authority: AuthorityEvidenceClass::RecordedObservation,
            corroborated: true,
            join_is_not_authority: true,
            status: if task.lease_lifecycle.is_empty() {
                "unknown".to_string()
            } else {
                task.lease_lifecycle.clone()
            },
            source_ref: format!(".decapod/data/decapod.db#tasks/{}", task.id),
        });

        // 3. custody -> effect (candidate commit or worktree)
        let effect_id = snapshot
            .worktree
            .head_commit
            .clone()
            .unwrap_or_else(|| "candidate:unborn".to_string());
        let effect_ref = ScopedEntityRef::new(repo_id, "effect", &effect_id);
        edges.push(TypedRelationshipEdge {
            from_ref: custody_ref,
            relation: "custody_to_effect".to_string(),
            to_ref: effect_ref,
            edge_authority: AuthorityEvidenceClass::RecordedObservation,
            corroborated: snapshot.worktree.head_commit.is_some(),
            join_is_not_authority: true,
            status: if snapshot.worktree.head_commit.is_some() {
                "bound".to_string()
            } else {
                "missing".to_string()
            },
            source_ref: "git:HEAD".to_string(),
        });
    }

    // 4. effect -> proof
    let effect_id = snapshot
        .worktree
        .head_commit
        .clone()
        .unwrap_or_else(|| "candidate:unborn".to_string());
    let effect_ref = ScopedEntityRef::new(repo_id, "effect", &effect_id);
    let proof_authority = match receipt_binding.current_applicability {
        CurrentApplicability::Applicable => AuthorityEvidenceClass::CurrentlyApplicableProof,
        CurrentApplicability::HistoricalValidNotCurrentlyApplicable => {
            AuthorityEvidenceClass::HistoricalVerification
        }
        _ => AuthorityEvidenceClass::Unproven,
    };
    edges.push(TypedRelationshipEdge {
        from_ref: effect_ref,
        relation: "effect_to_proof".to_string(),
        to_ref: receipt_binding.subject_ref.clone(),
        edge_authority: proof_authority,
        corroborated: receipt_binding.current_applicability == CurrentApplicability::Applicable,
        join_is_not_authority: true,
        status: format!("{:?}", receipt_binding.current_applicability).to_ascii_lowercase(),
        source_ref: format!("{GOVERNANCE_PATH}#/sections/validation"),
    });

    // 5. Advisory context (living specs / plan hooks) explicitly classified as AdvisoryContext
    for path in spec_paths.iter().take(16) {
        edges.push(TypedRelationshipEdge {
            from_ref: intent_ref.clone(),
            relation: "advisory_context_ref".to_string(),
            to_ref: ScopedEntityRef::new(repo_id, "advisory_context", path),
            edge_authority: AuthorityEvidenceClass::AdvisoryContext,
            corroborated: false,
            join_is_not_authority: true,
            status: "advisory".to_string(),
            source_ref: path.clone(),
        });
    }
    if let Some(p) = plan {
        for hook in p.proof_hooks.iter().take(8) {
            edges.push(TypedRelationshipEdge {
                from_ref: intent_ref.clone(),
                relation: "advisory_context_ref".to_string(),
                to_ref: ScopedEntityRef::new(repo_id, "advisory_context", hook),
                edge_authority: AuthorityEvidenceClass::AdvisoryContext,
                corroborated: false,
                join_is_not_authority: true,
                status: "declared_hook".to_string(),
                source_ref: format!("{GOVERNANCE_PATH}#/sections/plan/proof_hooks"),
            });
        }
    }

    edges
}

/// Inputs to canonical validation-plan qualification evaluation (#2239).
pub(crate) struct QualificationEvalInput<'a> {
    pub repo_root: &'a Path,
    pub snapshot: &'a ObservationSnapshot,
    pub doc: Option<&'a GovernanceDocument>,
    pub raw_gov: Option<&'a Value>,
    pub plan: Option<&'a GovernedPlan>,
    pub receipt_summary: &'a ReceiptIntegrityProjection,
    pub db_state: &'a LocalQualificationDbState,
    pub working_tree_dirty: bool,
    pub accepted_requirements: &'a [String],
    pub explicit_requirement_mappings: &'a BTreeMap<String, Vec<String>>,
    pub expected_repo_id: Option<&'a str>,
    pub expected_task_id: Option<&'a str>,
    pub expected_policy_revision: Option<&'a str>,
    pub expected_custody_holder: Option<&'a str>,
    pub expected_lease_generation: Option<i64>,
    pub expected_grant_ref: Option<&'a str>,
    pub subject_sha: Option<&'a str>,
    pub evaluation_time_epoch_s: Option<u64>,
}

/// Result of canonical validation-plan qualification evaluation (#2239).
pub(crate) struct QualificationEvalOutput {
    pub endpoint_semantics: EndpointSemantics,
    pub coverage: BoundedCoverage,
    pub dispositions: EvidenceDispositions,
    pub applicable_receipt: ExactReceiptBinding,
    pub historical_receipts: Vec<ExactReceiptBinding>,
    pub relationship_paths: Vec<TypedRelationshipEdge>,
    pub extra_blockers: Vec<String>,
}

/// Canonical kernel evaluation distinguishing recorded observation, historical
/// verification, currently applicable proof, human authorization, accepted
/// publication, and readiness (#2239).
pub(crate) fn evaluate_validation_plan_qualification(
    input: &QualificationEvalInput<'_>,
) -> QualificationEvalOutput {
    let snapshot = input.snapshot;
    let doc = input.doc;
    let plan = input.plan;
    let db = input.db_state;
    let _now_s = input
        .evaluation_time_epoch_s
        .unwrap_or_else(current_epoch_seconds);

    let mut extra_blockers = Vec::new();
    let mut missing_fields = Vec::new();
    let mut denial_reasons = Vec::new();
    let mut staleness_reasons = Vec::new();

    // Determine publication disposition from governance section if present.
    let pub_val = doc.and_then(|d| {
        d.sections
            .get("publication")
            .or_else(|| d.sections.get("pr_publication"))
    });
    let publication_disposition = if let Some(pv) = pub_val {
        if pv.get("superseded_by").and_then(Value::as_str).is_some() {
            PublicationDisposition::Superseded
        } else {
            let pub_head = pv
                .get("published_head_sha")
                .or_else(|| pv.get("head_sha"))
                .and_then(Value::as_str);
            if pub_head.is_some() && pub_head == snapshot.worktree.head_commit.as_deref() {
                PublicationDisposition::AcceptedPublishedCorresponds
            } else if pub_head.is_some() {
                PublicationDisposition::PublishedDrifted
            } else {
                PublicationDisposition::Unknown
            }
        }
    } else {
        PublicationDisposition::NotPublished
    };

    // Determine active task & custody from SQLite (Local) or governance.json.
    // Never infer the responsible task from list order when multiple distinct tasks exist (#2952).
    let active_task = input
        .expected_task_id
        .and_then(|want| db.tasks.iter().find(|t| t.id == want))
        .or_else(|| {
            plan.and_then(|p| {
                let unique: BTreeSet<&str> = p
                    .todo_ids
                    .iter()
                    .map(String::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .collect();
                if unique.len() == 1 {
                    unique
                        .into_iter()
                        .next()
                        .and_then(|tid| db.tasks.iter().find(|t| t.id == tid))
                } else {
                    None
                }
            })
        })
        .or_else(|| {
            if db.tasks.len() == 1 {
                db.tasks.first()
            } else {
                None
            }
        });

    let custody_holder = active_task
        .map(|t| {
            if !t.assigned_to.trim().is_empty() {
                t.assigned_to.clone()
            } else {
                t.owner.clone()
            }
        })
        .filter(|s| !s.trim().is_empty());
    let lease_generation = active_task.map(|t| t.lease_generation);

    // Active (unexpired) human approvals / grants
    let active_approvals: Vec<&ApprovalRow> = db.approvals.iter().filter(|a| !a.expired).collect();
    let expired_approvals: Vec<&ApprovalRow> = db.approvals.iter().filter(|a| a.expired).collect();
    let matched_grant = input
        .expected_grant_ref
        .and_then(|want| active_approvals.iter().find(|a| a.approval_id == want))
        .copied()
        .or_else(|| active_approvals.first().copied());
    let grant_ref = matched_grant.map(|a| a.approval_id.clone());

    let raw_val_section = doc.and_then(|d| d.sections.get("validation")).or_else(|| {
        input
            .raw_gov
            .and_then(|v| v.get("sections"))
            .and_then(|s| s.get("validation"))
    });

    let mut applicable_receipt = inspect_receipt_binding_from_raw(ReceiptBindingInputs {
        repo_root: input.repo_root,
        snapshot,
        raw_receipt: raw_val_section,
        receipt_summary: input.receipt_summary,
        doc,
        plan,
        publication_disposition,
        custody_holder: custody_holder.clone(),
        lease_generation,
        grant_ref: grant_ref.clone(),
    });

    // Collect historical immutable subject receipts (commit A preserved after HEAD -> B or retirement)
    let historical_receipts = inspect_historical_subject_bindings(
        input.repo_root,
        snapshot,
        input.subject_sha,
        &applicable_receipt,
        &db.verification_events,
    );

    // --- Scope, Policy, Obligation, Custody, Grant, Health, Reference & Auth Checks ---

    // 1. Repository scope mismatch
    let mut scope_mismatch = false;
    if let Some(want_repo) = input
        .expected_repo_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && want_repo != snapshot.repository.repo_id
    {
        scope_mismatch = true;
        extra_blockers.push(format!(
            "WRONG_REPOSITORY_SCOPE:expected={want_repo}:actual={}",
            snapshot.repository.repo_id
        ));
        denial_reasons.push(TypedObservationDiagnostic {
            code: "WRONG_REPOSITORY_SCOPE".to_string(),
            category: DiagnosticCategory::ScopeMismatch,
            subject_ref: Some(snapshot.repository.repo_id.clone()),
            detail: format!(
                "expected repository '{want_repo}' does not match observed repository '{}'",
                snapshot.repository.repo_id
            ),
        });
    }

    // 2. Task scope mismatch
    if let Some(want_task) = input
        .expected_task_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let task_known = db.tasks.iter().any(|t| t.id == want_task)
            || plan.is_some_and(|p| p.todo_ids.iter().any(|id| id == want_task))
            || applicable_receipt.task_id.as_deref() == Some(want_task);
        let receipt_bound_to_other = applicable_receipt
            .task_id
            .as_deref()
            .is_some_and(|actual| actual != want_task);
        if !task_known || receipt_bound_to_other {
            scope_mismatch = true;
            extra_blockers.push(format!("WRONG_TASK_SCOPE:{want_task}"));
            denial_reasons.push(TypedObservationDiagnostic {
                code: "WRONG_TASK_SCOPE".to_string(),
                category: DiagnosticCategory::ScopeMismatch,
                subject_ref: Some(want_task.to_string()),
                detail: format!(
                    "expected task '{want_task}' does not match bound task {:?}",
                    applicable_receipt.task_id
                ),
            });
        }
    }

    // 3. Grant scope mismatch / expiry
    let mut grant_mismatch = false;
    if let Some(want_grant) = input
        .expected_grant_ref
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let is_active = active_approvals.iter().any(|a| a.approval_id == want_grant);
        let is_expired = expired_approvals
            .iter()
            .any(|a| a.approval_id == want_grant);
        if !is_active {
            grant_mismatch = true;
            let code = if is_expired {
                "EXPIRED_GRANT_SCOPE"
            } else {
                "WRONG_GRANT_SCOPE"
            };
            extra_blockers.push(format!("{code}:{want_grant}"));
            denial_reasons.push(TypedObservationDiagnostic {
                code: code.to_string(),
                category: if is_expired {
                    DiagnosticCategory::Expired
                } else {
                    DiagnosticCategory::ScopeMismatch
                },
                subject_ref: Some(want_grant.to_string()),
                detail: format!(
                    "grant/approval '{want_grant}' is {} in canonical approvals store",
                    if is_expired {
                        "expired"
                    } else {
                        "missing or unauthorized"
                    }
                ),
            });
        }
    }

    // 4. Policy revision mismatch (same SHA, wrong policy!)
    let mut policy_mismatch = false;
    if let Some(want_policy) = input
        .expected_policy_revision
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let matched = applicable_receipt.policy_revision.as_deref() == Some(want_policy)
            || applicable_receipt.policy_profile.as_deref() == Some(want_policy);
        if !matched {
            policy_mismatch = true;
            extra_blockers.push(format!("POLICY_REVISION_MISMATCH:expected={want_policy}"));
            staleness_reasons.push(TypedObservationDiagnostic {
                code: "POLICY_REVISION_MISMATCH".to_string(),
                category: DiagnosticCategory::Stale,
                subject_ref: applicable_receipt.policy_revision.clone(),
                detail: format!(
                    "receipt policy revision {:?} / profile {:?} does not match required policy '{want_policy}'",
                    applicable_receipt.policy_revision, applicable_receipt.policy_profile
                ),
            });
        }
    }

    // 5. Obligation mismatch (canonical obligations table open/failed, met without current proof,
    //    or accepted requirement unmapped/ambiguous via exact identity matching) (#2952).
    let mut obligation_mismatch = false;
    for obl in &db.obligations {
        if !obl.status.eq_ignore_ascii_case("met") {
            obligation_mismatch = true;
            extra_blockers.push(format!("OBLIGATION_UNMET:{}:{}", obl.id, obl.status));
            missing_fields.push(TypedObservationDiagnostic {
                code: "OBLIGATION_UNMET".to_string(),
                category: DiagnosticCategory::Missing,
                subject_ref: Some(obl.id.clone()),
                detail: format!(
                    "canonical obligation '{}' has status '{}' (not 'met')",
                    obl.id, obl.status
                ),
            });
        } else if !obligation_has_current_proof(obl, doc, snapshot.worktree.head_commit.as_deref())
        {
            obligation_mismatch = true;
            extra_blockers.push(format!("OBLIGATION_MET_WITHOUT_CURRENT_PROOF:{}", obl.id));
            missing_fields.push(TypedObservationDiagnostic {
                code: "OBLIGATION_MET_WITHOUT_CURRENT_PROOF".to_string(),
                category: DiagnosticCategory::Missing,
                subject_ref: Some(obl.id.clone()),
                detail: format!(
                    "canonical obligation '{}' is marked 'met' without an applicable current proof reference",
                    obl.id
                ),
            });
        }
    }

    // Never allow a caller query to narrow accepted plan criteria; evaluate the union in
    // canonical sorted order so input permutations cannot alter findings.
    let mut scoped_requirements: BTreeSet<String> = input
        .accepted_requirements
        .iter()
        .map(|r| r.trim().to_string())
        .filter(|r| !r.is_empty())
        .collect();
    if let Some(plan) = plan {
        for crit in &plan.acceptance_criteria {
            if !crit.criterion_id.trim().is_empty() {
                scoped_requirements.insert(crit.criterion_id.trim().to_string());
            }
        }
    }

    for req in &scoped_requirements {
        match resolve_requirement_mapping(
            req,
            doc,
            plan,
            &db.obligations,
            input.explicit_requirement_mappings,
        ) {
            RequirementMatchOutcome::Unmapped => {
                obligation_mismatch = true;
                missing_fields.push(TypedObservationDiagnostic {
                    code: "UNCOVERED_ACCEPTED_REQUIREMENT".to_string(),
                    category: DiagnosticCategory::Missing,
                    subject_ref: Some(req.clone()),
                    detail: format!(
                        "accepted requirement '{}' has no exact claim, explicit mapping, plan criterion, or canonical obligation",
                        req
                    ),
                });
            }
            RequirementMatchOutcome::AmbiguousAlias { detail, .. } => {
                obligation_mismatch = true;
                extra_blockers.push(format!("AMBIGUOUS_REQUIREMENT_ALIAS:{req}"));
                missing_fields.push(TypedObservationDiagnostic {
                    code: "AMBIGUOUS_REQUIREMENT_ALIAS".to_string(),
                    category: DiagnosticCategory::Missing,
                    subject_ref: Some(req.clone()),
                    detail,
                });
            }
            RequirementMatchOutcome::Mapped {
                matched_claim_ids,
                matched_obligation_ids,
                matched_plan_criteria,
                ..
            } => {
                // If matched solely via a canonical obligation that is unmet or lacks current proof,
                // keep obligation_mismatch set so mapping never fabricates proof.
                if matched_claim_ids.is_empty() && matched_plan_criteria.is_empty() {
                    let any_proven_obl = matched_obligation_ids.iter().any(|oid| {
                        db.obligations.iter().any(|o| {
                            &o.id == oid
                                && o.status.eq_ignore_ascii_case("met")
                                && obligation_has_current_proof(
                                    o,
                                    doc,
                                    snapshot.worktree.head_commit.as_deref(),
                                )
                        })
                    });
                    if !any_proven_obl {
                        obligation_mismatch = true;
                    }
                }
            }
        }
    }

    // 6. Custody / lease generation change (including authoring_bindings drift or retired/released custody)
    let mut custody_changed = false;
    if let Some(want_holder) = input
        .expected_custody_holder
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && custody_holder.as_deref() != Some(want_holder)
    {
        custody_changed = true;
        extra_blockers.push(format!(
            "CUSTODY_CHANGED:expected_holder={want_holder}:actual={}",
            custody_holder.as_deref().unwrap_or("none")
        ));
        staleness_reasons.push(TypedObservationDiagnostic {
            code: "CUSTODY_CHANGED".to_string(),
            category: DiagnosticCategory::Stale,
            subject_ref: active_task.map(|t| t.id.clone()),
            detail: format!(
                "expected custody holder '{want_holder}' differs from current holder {:?}",
                custody_holder
            ),
        });
    }
    if let Some(want_gen) = input.expected_lease_generation
        && lease_generation != Some(want_gen)
    {
        custody_changed = true;
        extra_blockers.push(format!(
            "CUSTODY_CHANGED:expected_lease_generation={want_gen}:actual={:?}",
            lease_generation
        ));
        staleness_reasons.push(TypedObservationDiagnostic {
            code: "CUSTODY_LEASE_GENERATION_CHANGED".to_string(),
            category: DiagnosticCategory::Stale,
            subject_ref: active_task.map(|t| t.id.clone()),
            detail: format!(
                "expected lease_generation {want_gen} differs from current {:?}",
                lease_generation
            ),
        });
    }
    if let Some(task) = active_task {
        for binding in &db.authoring_bindings {
            if binding.task_id == task.id
                && (binding.lease_generation != task.lease_generation
                    || (!task.assigned_to.is_empty() && binding.agent_id != task.assigned_to))
            {
                custody_changed = true;
                extra_blockers.push(format!(
                    "CUSTODY_BINDING_DRIFT:task={}:binding_gen={}:task_gen={}",
                    task.id, binding.lease_generation, task.lease_generation
                ));
                staleness_reasons.push(TypedObservationDiagnostic {
                    code: "CUSTODY_BINDING_DRIFT".to_string(),
                    category: DiagnosticCategory::Stale,
                    subject_ref: Some(binding.worktree_id.clone()),
                    detail: format!(
                        "authoring_binding for task '{}' has agent='{}' lease_generation={} vs task assigned_to='{}' lease_generation={}",
                        task.id,
                        binding.agent_id,
                        binding.lease_generation,
                        task.assigned_to,
                        task.lease_generation
                    ),
                });
            }
        }
    }

    // 7. Expired / unhealthy Health Engine claims
    let mut expired_health = false;
    for cid in &db.health.expired_claims {
        expired_health = true;
        extra_blockers.push(format!("EXPIRED_HEALTH_CLAIM:{cid}"));
        staleness_reasons.push(TypedObservationDiagnostic {
            code: "EXPIRED_HEALTH_CLAIM".to_string(),
            category: DiagnosticCategory::Expired,
            subject_ref: Some(cid.clone()),
            detail: format!("health claim '{cid}' proof SLA expired or health_cache is STALE"),
        });
    }
    for cid in &db.health.unhealthy_claims {
        expired_health = true;
        extra_blockers.push(format!("UNHEALTHY_CLAIM_FAILED:{cid}"));
        denial_reasons.push(TypedObservationDiagnostic {
            code: "UNHEALTHY_CLAIM_FAILED".to_string(),
            category: DiagnosticCategory::Denied,
            subject_ref: Some(cid.clone()),
            detail: format!("health claim '{cid}' has failed or contradicted proof evidence"),
        });
    }

    // 8. Stale / forged / missing evidence references (trajectory hash & proof_refs)
    let mut reference_invalid = false;
    if let Some(raw_val) = raw_val_section
        && let Ok(parsed_receipt) = serde_json::from_value::<ValidationReceipt>(raw_val.clone())
        && let Some(ref rec_traj_hash) = parsed_receipt.trajectory_artifact_hash
        && let Some(actual_traj_hash) = doc
            .and_then(|d| d.sections.get("trajectory"))
            .and_then(|t| t.get("artifact_hash"))
            .and_then(Value::as_str)
        && rec_traj_hash != actual_traj_hash
    {
        reference_invalid = true;
        extra_blockers
            .push("FORGED_OR_STALE_REFERENCE:trajectory_artifact_hash_mismatch".to_string());
        staleness_reasons.push(TypedObservationDiagnostic {
            code: "STALE_TRAJECTORY_REFERENCE".to_string(),
            category: DiagnosticCategory::Stale,
            subject_ref: Some(rec_traj_hash.clone()),
            detail: format!(
                "receipt trajectory_artifact_hash '{rec_traj_hash}' does not match current trajectory '{actual_traj_hash}'"
            ),
        });
    }
    let claim_proof_refs: Vec<(String, Vec<String>)> = if let Some(d) = doc {
        d.claims
            .iter()
            .map(|(id, c)| (id.clone(), c.proof_refs.clone()))
            .collect()
    } else if let Some(raw_claims) = input
        .raw_gov
        .and_then(|v| v.get("claims"))
        .and_then(Value::as_object)
    {
        raw_claims
            .iter()
            .map(|(id, v)| {
                let refs = v
                    .get("proof_refs")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(ToOwned::to_owned))
                            .collect()
                    })
                    .unwrap_or_default();
                (id.clone(), refs)
            })
            .collect()
    } else {
        Vec::new()
    };
    for (claim_id, proof_refs) in &claim_proof_refs {
        for pref in proof_refs {
            let candidate_path = pref.split("::").next().unwrap_or(pref.as_str()).trim();
            let looks_like_repo_file = (candidate_path.contains('/')
                || candidate_path.ends_with(".rs")
                || candidate_path.ends_with(".md")
                || candidate_path.ends_with(".json"))
                && !candidate_path.starts_with("http://")
                && !candidate_path.starts_with("https://")
                && !candidate_path.starts_with("sha256:")
                && !candidate_path.starts_with("git:");
            if looks_like_repo_file && !input.repo_root.join(candidate_path).exists() {
                reference_invalid = true;
                extra_blockers.push(format!("MISSING_EVIDENCE_REFERENCE:{claim_id}:{pref}"));
                missing_fields.push(TypedObservationDiagnostic {
                    code: "MISSING_EVIDENCE_REFERENCE".to_string(),
                    category: DiagnosticCategory::Missing,
                    subject_ref: Some(pref.clone()),
                    detail: format!(
                        "claim '{claim_id}' proof reference '{pref}' does not resolve to an existing file in repository"
                    ),
                });
            }
        }
    }

    // 9. Approval vs Execution (Authorization Without Execution)
    let has_human_approval = !active_approvals.is_empty();
    let plan_approved_only = plan.is_some_and(|p| {
        let st = format!("{:?}", p.state).to_ascii_uppercase();
        matches!(st.as_str(), "APPROVED" | "EXECUTING" | "DONE")
    });
    let approval_disposition = if has_human_approval {
        ApprovalDisposition::HumanAuthenticated
    } else if plan_approved_only {
        ApprovalDisposition::AgentPlanApprovedOnly
    } else if plan.is_some() {
        ApprovalDisposition::PendingHuman
    } else {
        ApprovalDisposition::Absent
    };

    let authorization_without_execution =
        (has_human_approval || plan_approved_only) && !input.receipt_summary.present;
    if authorization_without_execution {
        extra_blockers.push("AUTHORIZATION_WITHOUT_EXECUTION".to_string());
        denial_reasons.push(TypedObservationDiagnostic {
            code: "AUTHORIZATION_WITHOUT_EXECUTION".to_string(),
            category: DiagnosticCategory::AuthorizationWithoutExecution,
            subject_ref: grant_ref.clone(),
            detail: "approval or approved plan exists without any recorded validation execution receipt; authorization never implies verification".to_string(),
        });
    }

    // 10. Success string without canonical verification
    let unverified_success_string = applicable_receipt
        .retained_negative_findings
        .iter()
        .any(|f| f.starts_with("UNVERIFIED_SUCCESS_STRING_REJECTED"));
    if unverified_success_string {
        extra_blockers.push("UNVERIFIED_SUCCESS_STRING_REJECTED".to_string());
        denial_reasons.push(TypedObservationDiagnostic {
            code: "UNVERIFIED_SUCCESS_STRING_REJECTED".to_string(),
            category: DiagnosticCategory::Tampered,
            subject_ref: applicable_receipt.receipt_hash.clone(),
            detail: "success status string cannot establish verification when integrity, pass count, failure count, or commit binding is invalid".to_string(),
        });
    }

    // 11. Determine exact `current_applicability` for the current receipt binding.
    let head_matches = snapshot.worktree.head_commit.is_some()
        && applicable_receipt.candidate_head_sha == snapshot.worktree.head_commit;
    let base_moved = snapshot.baseline.baseline_moved_vs_change_base;

    applicable_receipt.current_applicability = if input.receipt_summary.forged_or_tampered
        || unverified_success_string
    {
        CurrentApplicability::Tampered
    } else if input.receipt_summary.present && input.receipt_summary.fail_count > 0 {
        CurrentApplicability::Failed
    } else if authorization_without_execution {
        CurrentApplicability::AuthorizationWithoutExecution
    } else if !input.receipt_summary.present {
        CurrentApplicability::NotProven
    } else if scope_mismatch {
        CurrentApplicability::ScopeMismatch
    } else if grant_mismatch {
        CurrentApplicability::GrantMismatch
    } else if applicable_receipt.historical_validity == HistoricalValidity::ValidOnImmutableSubject
        && !head_matches
    {
        CurrentApplicability::HistoricalValidNotCurrentlyApplicable
    } else if !head_matches {
        CurrentApplicability::StaleCandidateMoved
    } else if base_moved {
        CurrentApplicability::StaleBaseMoved
    } else if input.working_tree_dirty {
        CurrentApplicability::DirtyWorktree
    } else if policy_mismatch {
        CurrentApplicability::PolicyMismatch
    } else if obligation_mismatch {
        CurrentApplicability::ObligationMismatch
    } else if custody_changed {
        CurrentApplicability::CustodyChanged
    } else if expired_health {
        CurrentApplicability::ExpiredHealth
    } else if reference_invalid {
        CurrentApplicability::ReferenceInvalid
    } else if applicable_receipt.historical_validity == HistoricalValidity::ValidOnImmutableSubject
    {
        CurrentApplicability::Applicable
    } else {
        CurrentApplicability::NotProven
    };

    // 12. Separate 6-way epistemic dispositions
    let pass_result = if !input.receipt_summary.present {
        PassResultDisposition::Unrun
    } else if input.receipt_summary.fail_count > 0 {
        if input.receipt_summary.pass_count > 0 {
            PassResultDisposition::Partial
        } else {
            PassResultDisposition::Failed
        }
    } else if input.receipt_summary.pass_count > 0 {
        PassResultDisposition::Passed
    } else {
        PassResultDisposition::Unknown
    };

    let proof = match applicable_receipt.current_applicability {
        CurrentApplicability::Applicable => ProofDisposition::CurrentlyApplicableProof,
        CurrentApplicability::HistoricalValidNotCurrentlyApplicable => {
            ProofDisposition::HistoricalProofOnly
        }
        CurrentApplicability::Tampered => ProofDisposition::Tampered,
        CurrentApplicability::Failed => ProofDisposition::Failed,
        CurrentApplicability::ExpiredHealth => ProofDisposition::Expired,
        _ => {
            if historical_receipts
                .iter()
                .any(|h| h.historical_validity == HistoricalValidity::ValidOnImmutableSubject)
            {
                ProofDisposition::HistoricalProofOnly
            } else {
                ProofDisposition::NotProven
            }
        }
    };

    let verified_completion = if applicable_receipt.current_applicability
        == CurrentApplicability::Applicable
    {
        CompletionDisposition::CurrentCandidateVerified
    } else if applicable_receipt.historical_validity == HistoricalValidity::ValidOnImmutableSubject
        || historical_receipts
            .iter()
            .any(|h| h.historical_validity == HistoricalValidity::ValidOnImmutableSubject)
    {
        CompletionDisposition::HistoricallyVerifiedOnImmutableSubject
    } else if applicable_receipt.historical_validity == HistoricalValidity::Failed {
        CompletionDisposition::Failed
    } else {
        CompletionDisposition::Unverified
    };

    let authority_class = match proof {
        ProofDisposition::CurrentlyApplicableProof => {
            AuthorityEvidenceClass::CurrentlyApplicableProof
        }
        ProofDisposition::HistoricalProofOnly => AuthorityEvidenceClass::HistoricalVerification,
        _ if has_human_approval => AuthorityEvidenceClass::HumanAuthorization,
        _ => AuthorityEvidenceClass::RecordedObservation,
    };

    let subject_id = snapshot
        .worktree
        .head_commit
        .as_deref()
        .unwrap_or("candidate:unborn");
    let endpoint_semantics = build_endpoint_semantics(
        snapshot,
        "observe.validation_plan",
        "validation_plan",
        subject_id,
        "decapod::core::validation_history + governance_document",
        authority_class,
    );

    let mut coverage = build_bounded_coverage(
        snapshot,
        format!("candidate:{subject_id}"),
        1 + historical_receipts.len(),
        Some(1 + historical_receipts.len()),
        if snapshot.backend_profile == "cloud" {
            TotalsSemantics::Unknown
        } else {
            TotalsSemantics::Exact
        },
        false,
    );
    for field in &applicable_receipt.missing_binding_fields {
        coverage.missing_fields.push(TypedObservationDiagnostic {
            code: format!("MISSING_BINDING_FIELD:{field}"),
            category: DiagnosticCategory::Missing,
            subject_ref: Some(applicable_receipt.subject_ref.scoped_id.clone()),
            detail: format!("exact receipt binding field '{field}' is absent or unknown"),
        });
    }
    coverage.missing_fields.extend(missing_fields);
    coverage.denial_reasons.extend(denial_reasons);
    coverage.staleness_reasons.extend(staleness_reasons);

    let relationship_paths = build_typed_relationship_paths(
        snapshot,
        doc,
        plan,
        &db.tasks,
        &db.obligations,
        &applicable_receipt,
        &[],
    );

    let dispositions = EvidenceDispositions {
        pass_result,
        proof,
        verified_completion,
        approval: approval_disposition,
        publication: publication_disposition,
        readiness: OverallReadinessVerdict::NotProven, // filled from final overall_readiness by caller
        view_is_not_current_applicability: true,
    };

    QualificationEvalOutput {
        endpoint_semantics,
        coverage,
        dispositions,
        applicable_receipt,
        historical_receipts,
        relationship_paths,
        extra_blockers,
    }
}
