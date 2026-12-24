//! Strictly read-only supervisory re-entry delta and bounded actionable human
//! dependencies projection (#2053, #2054, #1949, #2294, #2277).
//!
//! Boundary invariants:
//! - Read-only (`read_only = true`, `authoritative = false`): never mutates
//!   Git, SQLite, or `.decapod/governance.json`, and never creates a new
//!   database, fifth invariant, scheduler, transcript store, per-user cursor,
//!   presence tracker, or urgency/cognition score.
//! - Prior observation references are explicitly tagged
//!   `is_observation_baseline_only = true`: never a claim that a human
//!   understood or approved the baseline.
//! - Partial, truncated, missing, or unresolvable baseline/history is reported
//!   explicitly as `partial` or `unavailable` with typed `unknowns` — NEVER
//!   as an empty "no changes" delta.
//! - Strictly separates `observed_recorded_fact`, `agent_declared_rationale`,
//!   `supported_potential_consequence`, and `unknown`; never fabricates causal
//!   links from timestamps, matching names, or coincidental IDs.
//! - P0 #1949/#2294 hygiene: `actionable_human_dependencies` surfaces ONLY
//!   irreducible human decisions/authentication with exact subject, revision,
//!   scope, why agent verification cannot settle it, options/consequences
//!   where known, required authority, expiry, and permitted continuation —
//!   ZERO routine Decapod kernel administration, ZERO human CLI commands,
//!   and ZERO manual receipt IDs.

use crate::core::db::Connection;
use crate::core::error::DecapodError;
use crate::core::governance_document::{self, GovernanceDocument};
use crate::core::observability_projections::qualification::{
    AuthorityEvidenceClass, BoundedCoverage, EndpointSemantics, TotalsSemantics,
    apply_remote_task_read_outcome, build_bounded_coverage, build_endpoint_semantics,
    resolve_and_validate_backend_profile, validate_requested_schema_version,
};
use crate::core::observability_projections::snapshot::{
    OBSERVE_SCHEMA_VERSION, ObservationSnapshot, ReadonlyTaskReadOutcome, TaskRecordView,
    capture_observation_with, is_cloud_backend, load_raw_governance_json_readonly,
    open_sqlite_readonly, read_tasks_readonly_for_backend, run_git_readonly,
    run_git_stdout_trimmed, sha256_hex,
};
use crate::core::observability_projections::specs::{
    PaginationMetadata, ReceiptIntegrityProjection, extract_intent_lineage,
    inspect_validation_receipt, inspect_validation_receipt_value,
};
use crate::core::observability_projections::timeline::ProofApplicability;
use crate::core::time;
use crate::core::trace;
use crate::plan_governance::GovernedPlan;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub const SUPERVISORY_SCHEMA_VERSION: &str = "decapod.observe-supervisory.v1";
const DEFAULT_SUPERVISORY_LIMIT: usize = 64;
const HARD_MAX_SUPERVISORY_LIMIT: usize = 256;
const MAX_REF_BYTES: usize = 256;
const MAX_SCANNED_ROWS: i64 = 512;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SupervisoryReentryQuery {
    /// Explicitly selected authorized prior Git commit SHA or ref.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_ref: Option<String>,
    /// Explicitly selected prior SQLite `events.seq` watermark.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since_seq: Option<u64>,
    /// Explicitly selected prior governance / instruction / snapshot revision digest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since_revision: Option<String>,
    /// Optional exact task scope filter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    /// Optional exact intent scope filter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent_id: Option<String>,
    /// Optional path/scope prefix filter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_filter: Option<String>,
    /// Deterministic pagination offset.
    #[serde(default)]
    pub offset: usize,
    /// Bounded page size (clamped 1..=256).
    #[serde(default = "default_supervisory_limit")]
    pub limit: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_schema_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend_profile: Option<String>,
}

impl Default for SupervisoryReentryQuery {
    fn default() -> Self {
        Self {
            baseline_ref: None,
            since_seq: None,
            since_revision: None,
            task_id: None,
            intent_id: None,
            scope_filter: None,
            offset: 0,
            limit: DEFAULT_SUPERVISORY_LIMIT,
            expected_schema_version: None,
            backend_profile: None,
        }
    }
}

fn default_supervisory_limit() -> usize {
    DEFAULT_SUPERVISORY_LIMIT
}

/// Explicit epistemic category distinguishing recorded evidence from declared
/// agent rationale, structural consequences, and unknowns (#2053, #2054).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum EpistemicClass {
    ObservedRecordedFact,
    AgentDeclaredRationale,
    SupportedPotentialConsequence,
    Unknown,
}

/// Explicit provenance basis for any relationship (#2053, #2277).
/// Never fabricated from timestamps, names, or coincidental IDs.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum RelationBasis {
    RecordedCausalOrContract,
    StructuralReachability,
    AgentDeclared,
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BaselineResolutionStatus {
    Resolved,
    Partial,
    Unavailable,
    NotSpecified,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HistoryCompleteness {
    Complete,
    Partial,
    Unavailable,
}

/// Prior observation baseline metadata. Always tagged
/// `is_observation_baseline_only = true` so a prior reference is never treated
/// as proof of human comprehension or approval (#2054).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BaselineObservationRef {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_baseline_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since_seq: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since_revision: Option<String>,
    /// Always `true`: a prior reference is strictly an observation baseline,
    /// never a claim that a person understood or approved it.
    pub is_observation_baseline_only: bool,
    pub resolution_status: BaselineResolutionStatus,
    pub completeness: HistoryCompleteness,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub completeness_reasons: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_min_event_seq: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_max_event_seq: Option<u64>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum DecisionAuthorityClass {
    OrdinaryDelegated,
    MaterialDelegated,
    ProposedIntentDeviation,
    ReservedAuthority,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum DecisionDisposition {
    AcceptedDecision,
    Superseded,
    Corrected,
    Proposed,
    Rejected,
    RequiresHuman,
    Unknown,
}

/// Material delegated decision or supersession delta record (#2053).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MaterialDecisionDelta {
    pub decision_id: String,
    pub decision_class: DecisionAuthorityClass,
    pub disposition: DecisionDisposition,
    pub accepted_decision: String,
    pub superseded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<String>,
    pub corrected: bool,
    /// Agent-declared rationale; explicitly non-authoritative.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stated_rationale: Option<String>,
    /// Observed effect only where recorded in canonical commits/receipts/events.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_effect: Option<String>,
    /// Only explicitly linked obligation IDs (never guessed by name/time).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub affected_obligations: Vec<String>,
    pub evidence_applicability: ProofApplicability,
    pub epistemic_class: EpistemicClass,
    pub relation_basis: RelationBasis,
    pub actor: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision_or_seq: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_refs: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub known_unknowns: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ObligationChangeKind {
    Added,
    StatusChanged,
    EvidenceInvalidated,
    Unchanged,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ObligationDeltaRecord {
    pub obligation_id: String,
    pub intent_ref: String,
    pub risk_tier: String,
    pub status: String,
    pub change_kind: ObligationChangeKind,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_proofs: Vec<String>,
    pub evidence_applicability: ProofApplicability,
    pub epistemic_class: EpistemicClass,
    pub relation_basis: RelationBasis,
    pub source_ref: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IntentConstraintDelta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub originating_intent_immutable: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_refined_intent: Option<String>,
    pub originating_request_preserved: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_instruction_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_instruction_revision: Option<String>,
    /// `None` when baseline governance history is unavailable (explicit unknown).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent_changed: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accepted_constraints_added: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accepted_constraints_removed: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub obligations_delta: Vec<ObligationDeltaRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AssumptionDeltaRecord {
    pub assumption_id: String,
    pub statement: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed_since_baseline: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub affected_obligations: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub affected_evidence_refs: Vec<String>,
    pub epistemic_class: EpistemicClass,
    pub relation_basis: RelationBasis,
    pub source_ref: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProofApplicabilityDelta {
    pub subject_kind: String,
    pub subject_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_applicability: Option<ProofApplicability>,
    pub current_applicability: ProofApplicability,
    pub invalidated_or_stale: bool,
    pub reason: String,
    pub evidence_ref: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bound_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_head: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AssumptionProofDelta {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assumption_changes: Vec<AssumptionDeltaRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proof_changes: Vec<ProofApplicabilityDelta>,
}

/// Read-only derived work/dependency classes (#2054). These are NOT new
/// independent work states.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum WorkDependencyClass {
    RequiredHumanDecision,
    PolicyRequiredHumanReview,
    AutonomousWorkInProgress,
    VerificationPending,
    AutonomousRepairPossible,
    BlockedOnAdmittedWork,
    ExternalEffectUnknown,
    StaleOrFailedEvidence,
    EligibleCompletion,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DecisionOptionConsequence {
    pub option: String,
    pub known_consequence: String,
    pub epistemic_class: EpistemicClass,
}

/// Bounded actionable human dependency (#2054, P0 #1949/#2294).
/// Contains ONLY irreducible human decisions or authentication — never routine
/// Decapod kernel administration, human CLI commands, or manual receipt IDs.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ActionableHumanDependency {
    pub dependency_id: String,
    pub class: WorkDependencyClass,
    pub subject_kind: String,
    pub subject_id: String,
    pub subject_revision: String,
    pub scope: String,
    pub decision_question: String,
    pub why_agent_cannot_settle: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options_and_consequences: Vec<DecisionOptionConsequence>,
    pub required_authority: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    pub freshness: String,
    pub permitted_continuation: String,
    pub admissible_dependency: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence_refs: Vec<String>,
    pub epistemic_class: EpistemicClass,
}

/// Explicit bounded counts of non-human work classes so generic blocked work,
/// autonomous recovery, or suppressed routine admin noise is never counted as
/// human attention (#2054, P0 #1949/#2294).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct NonHumanWorkSummary {
    pub autonomous_in_progress_count: usize,
    pub verification_pending_count: usize,
    pub autonomous_repair_possible_count: usize,
    pub blocked_on_admitted_work_count: usize,
    pub stale_or_failed_evidence_count: usize,
    pub external_effect_unknown_count: usize,
    pub eligible_completion_count: usize,
    pub suppressed_routine_admin_count: usize,
    pub deduplicated_count: usize,
}

/// Five-way controlling work-progress classification separating autonomous
/// in-scope engineering from genuine external prerequisites without mandatory
/// human approval ceremonies (#2054, #2294, #1949).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum AutonomousProgressClass {
    /// In-scope governed engineering, ordinary proof recovery, policy-transition
    /// reconciliation, or bounded local reflection — never a human approval gate.
    AutonomouslyResolvableWork,
    /// Independent kernel/CI proof is pending; never a human attention obligation
    /// and never counted as verified completion.
    IndependentProofPending,
    /// Kernel-rejected or invalid operation; agent repairs or stops, never routes
    /// through a synthetic human approval ceremony.
    RejectedOrInvalidOperation,
    /// Genuine external prerequisite strictly outside current repository/session
    /// authority (e.g., external credentials, OAuth, forge ruleset, cross-repo access).
    GenuineExternalPrerequisite,
    /// Independently verified completion backed by accepted kernel proof.
    VerifiedCompletion,
}

/// Typed external prerequisite blocker strictly distinct from internal approval ceremonies (#2054).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExternalPrerequisiteBlocker {
    pub blocker_id: String,
    pub subject_id: String,
    pub subject_revision: String,
    pub reason_code: String,
    pub required_external_scope: String,
    pub why_outside_in_scope_session: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence_refs: Vec<String>,
    /// Always `false`: internal approval ceremonies are never emitted as external blockers.
    pub is_internal_approval_ceremony: bool,
}

/// Read-only autonomous progress & genuine external blocker summary (#2054, 2026-12-10 correction).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AutonomousProgressReport {
    /// Always `true`: a valid Decapod session owns in-scope governed engineering with
    /// independent kernel adjudication and zero mandatory in-scope human approvals.
    pub no_mandatory_in_scope_human_approvals: bool,
    pub autonomously_resolvable_count: usize,
    pub independent_proof_pending_count: usize,
    pub rejected_or_invalid_operation_count: usize,
    pub genuine_external_prerequisite_count: usize,
    pub verified_completion_count: usize,
    /// Count of policy-transition requests, ordinary proof recovery, or agent uncertainty
    /// items routed back to autonomous/kernel handling instead of human approval obligations.
    pub filtered_internal_approval_ceremony_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub external_prerequisites: Vec<ExternalPrerequisiteBlocker>,
    /// Optional human controls strictly distinct from internal approval ceremonies.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub optional_human_actions_available: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SupervisoryStatement {
    pub code: String,
    pub summary: String,
    pub source_ref: String,
    pub relation_basis: RelationBasis,
    pub epistemic_class: EpistemicClass,
}

/// Explicit four-bucket epistemic summary separating facts, declared rationale,
/// supported structural consequences, and unknowns (#2053, #2054).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SupervisoryEpistemicSummary {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub observed_recorded_facts: Vec<SupervisoryStatement>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agent_declared_rationales: Vec<SupervisoryStatement>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub supported_potential_consequences: Vec<SupervisoryStatement>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unknowns: Vec<SupervisoryStatement>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SupervisoryReentryProjection {
    pub schema_version: String,
    pub projection_schema_version: String,
    pub read_only: bool,
    pub authoritative: bool,
    #[serde(default)]
    pub endpoint_semantics: EndpointSemantics,
    #[serde(default)]
    pub coverage: BoundedCoverage,
    pub no_fabricated_causal_links: bool,
    pub no_human_cli_instructions: bool,
    pub snapshot: ObservationSnapshot,
    pub baseline: BaselineObservationRef,
    pub intent_constraint_delta: IntentConstraintDelta,
    pub material_decisions: Vec<MaterialDecisionDelta>,
    pub material_decisions_pagination: PaginationMetadata,
    pub assumption_proof_delta: AssumptionProofDelta,
    pub actionable_human_dependencies: Vec<ActionableHumanDependency>,
    pub actionable_human_dependencies_pagination: PaginationMetadata,
    pub non_human_work_summary: NonHumanWorkSummary,
    #[serde(default)]
    pub autonomous_progress: AutonomousProgressReport,
    pub epistemic_summary: SupervisoryEpistemicSummary,
    /// Smallest actionable discrepancy plus canonical source reference (#2494),
    /// deterministically derived from proof applicability deltas, superseded
    /// decisions, or epistemic unknowns to drive bounded self-correction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smallest_actionable_discrepancy: Option<SupervisoryStatement>,
}

/// P0 #1949/#2294 hygiene predicate: returns true if a candidate text contains
/// routine Decapod kernel administration, human CLI invocations, operator env
/// var instructions, or manual receipt-ID pasting that MUST stay agent-owned
/// and NEVER appear as an actionable human dependency.
pub fn is_routine_kernel_admin_or_cli_noise(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let forbidden_markers = [
        "decapod session",
        "decapod workspace",
        "decapod validate",
        "decapod todo",
        "decapod govern",
        "decapod rpc",
        "decapod init",
        "decapod docs",
        "decapod cloud",
        "decapod observe",
        "decapod_agent_id=operator",
        "decapod_session_password",
        "decapod_repo_transition_",
        "--actor maintainer",
        "--actor operator",
        "manual receipt id",
        "paste receipt id",
        "run `decapod",
        "run decapod ",
        "wal checkpoint",
        "workspace gc",
        "specs.refresh",
        "refresh-specs",
        "lock retry",
    ];
    forbidden_markers.iter().any(|m| lower.contains(m))
}

fn validate_ref_token(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_REF_BYTES
        || trimmed.starts_with('-')
        || trimmed.bytes().any(|b| b == 0 || b.is_ascii_control())
        || trimmed.contains(char::is_whitespace)
        || trimmed.contains("..")
    {
        return None;
    }
    Some(trimmed.to_string())
}

fn load_governance_at_commit(repo_root: &Path, commit_sha: &str) -> Option<Value> {
    let spec = format!("{commit_sha}:.decapod/governance.json");
    let bytes = run_git_readonly(repo_root, &["show", &spec])?;
    if bytes.len() > 16 * 1024 * 1024 {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

fn extract_constraints_from_gov(gov: &Value) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    if let Some(intents) = gov.get("intents").and_then(Value::as_object) {
        for rec in intents.values() {
            if let Some(arr) = rec.get("constraints").and_then(Value::as_array) {
                for v in arr {
                    if let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        out.insert(trace::redact_string(s));
                    }
                }
            }
            if let Some(arr) = rec.get("acceptance_criteria").and_then(Value::as_array) {
                for v in arr {
                    if let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        out.insert(trace::redact_string(s));
                    }
                }
            }
        }
    }
    out
}

fn extract_assumptions_from_gov(gov: &Value) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    if let Some(intents) = gov.get("intents").and_then(Value::as_object) {
        for rec in intents.values() {
            if let Some(arr) = rec.get("assumptions").and_then(Value::as_array) {
                for v in arr {
                    if let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        out.insert(trace::redact_string(s));
                    }
                }
            }
        }
    }
    if let Some(arr) = gov
        .pointer("/sections/trajectory/unresolved_assumptions")
        .and_then(Value::as_array)
    {
        for v in arr {
            if let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                out.insert(trace::redact_string(s));
            }
        }
    }
    out
}

fn extract_raw_intent_from_gov(gov: &Value) -> Option<String> {
    if let Some(intents) = gov.get("intents").and_then(Value::as_object)
        && let Some(rec) = intents.values().next()
        && let Some(raw) = rec.get("raw_intent").and_then(Value::as_str)
    {
        return Some(trace::redact_string(raw));
    }
    gov.pointer("/sections/trajectory/original_intent")
        .and_then(Value::as_str)
        .map(trace::redact_string)
}

fn extract_instruction_revision_from_gov(gov: &Value) -> Option<String> {
    if let Some(rev) = gov
        .pointer("/sections/plan/instruction_revision")
        .and_then(Value::as_str)
    {
        return Some(rev.to_string());
    }
    if let Some(intents) = gov.get("intents").and_then(Value::as_object)
        && let Some(rec) = intents.values().next()
        && let Some(seq) = rec.get("updated_sequence").and_then(Value::as_u64)
    {
        return Some(format!("intent_seq:{seq}"));
    }
    None
}

fn classify_decision_authority(
    tree_or_type: &str,
    scope: &str,
    tags: &str,
    proposition: &str,
) -> DecisionAuthorityClass {
    let combined = format!("{tree_or_type} {scope} {tags} {proposition}").to_ascii_lowercase();
    if combined.contains("reserved_authority")
        || combined.contains("requires_human")
        || combined.contains("approval_required")
    {
        return DecisionAuthorityClass::ReservedAuthority;
    }
    if combined.contains("intent_deviation") || combined.contains("scope_deviation") {
        return DecisionAuthorityClass::ProposedIntentDeviation;
    }
    let material_markers = [
        "material",
        "public",
        "interface",
        "schema",
        "data_model",
        "invariant",
        "security",
        "privacy",
        "durability",
        "compat",
        "deploy",
        "default",
        "contract",
        "irreversible",
        "cost",
        "scope",
    ];
    if material_markers.iter().any(|m| combined.contains(m)) {
        DecisionAuthorityClass::MaterialDelegated
    } else {
        DecisionAuthorityClass::OrdinaryDelegated
    }
}

fn parse_epoch_z(ts: &str) -> Option<u64> {
    let trimmed = ts.trim();
    if let Some(stripped) = trimmed.strip_suffix('Z')
        && stripped.chars().all(|c| c.is_ascii_digit())
    {
        return stripped.parse::<u64>().ok();
    }
    None
}

fn is_expired_timestamp(expires_at: Option<&str>, now_epoch: u64) -> Option<bool> {
    let exp = expires_at?.trim();
    if exp.is_empty() {
        return None;
    }
    if let Some(epoch) = parse_epoch_z(exp) {
        return Some(epoch <= now_epoch);
    }
    if let Ok(dt) = time::parse_rfc3339(exp) {
        return Some(dt.unix_timestamp() <= now_epoch as i64);
    }
    None
}

fn paginate<T: Clone>(items: &[T], offset: usize, limit: usize) -> (Vec<T>, PaginationMetadata) {
    let total = items.len();
    let clamped_limit = limit.clamp(1, HARD_MAX_SUPERVISORY_LIMIT);
    let start = offset.min(total);
    let end = start.saturating_add(clamped_limit).min(total);
    let page = items[start..end].to_vec();
    let returned = page.len();
    let has_more = end < total;
    (
        page,
        PaginationMetadata {
            offset: start,
            limit: clamped_limit,
            total,
            returned,
            has_more,
        },
    )
}

#[derive(Debug, Default)]
struct SqliteSupervisoryFacts {
    db_present: bool,
    read_error: Option<String>,
    min_event_seq: Option<u64>,
    max_event_seq: Option<u64>,
    decisions: Vec<MaterialDecisionDelta>,
    obligations: Vec<ObligationDeltaRecord>,
    assumptions: Vec<AssumptionDeltaRecord>,
    proof_changes: Vec<ProofApplicabilityDelta>,
    human_deps: Vec<ActionableHumanDependency>,
    non_human: NonHumanWorkSummary,
    facts: Vec<SupervisoryStatement>,
    rationales: Vec<SupervisoryStatement>,
    consequences: Vec<SupervisoryStatement>,
    unknowns: Vec<SupervisoryStatement>,
}

struct MidReadOutput {
    baseline: BaselineObservationRef,
    intent_delta: IntentConstraintDelta,
    material_decisions: Vec<MaterialDecisionDelta>,
    assumption_proof: AssumptionProofDelta,
    human_deps: Vec<ActionableHumanDependency>,
    non_human: NonHumanWorkSummary,
    epistemic: SupervisoryEpistemicSummary,
    tasks_outcome: ReadonlyTaskReadOutcome,
}

fn query_sqlite_facts(
    conn: &Connection,
    query: &SupervisoryReentryQuery,
    head_commit: Option<&str>,
    now_epoch: u64,
) -> SqliteSupervisoryFacts {
    let mut out = SqliteSupervisoryFacts {
        db_present: true,
        ..SqliteSupervisoryFacts::default()
    };

    if let Ok((min_seq, max_seq)) =
        conn.query_row("SELECT MIN(seq), MAX(seq) FROM events", [], |row| {
            Ok((row.get::<_, Option<u64>>(0)?, row.get::<_, Option<u64>>(1)?))
        })
    {
        out.min_event_seq = min_seq;
        out.max_event_seq = max_seq;
    }

    // 1. Load explicit claim -> latest proof_event applicability (NEVER trust health_cache!).
    let mut claim_applicability: BTreeMap<String, (ProofApplicability, String, String)> =
        BTreeMap::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT id, subject, kind, COALESCE(provenance, ''), created_at
         FROM claims ORDER BY id ASC LIMIT ?1",
    ) && let Ok(rows) = stmt.query_map([MAX_SCANNED_ROWS], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
        ))
    }) {
        for (claim_id, subject, _kind, _prov, _created) in rows.filter_map(Result::ok) {
            if let Ok(Some((unrec_id, unrec_ts))) =
                crate::plugins::health::find_unreconciled_proof_execution(conn, &claim_id)
            {
                let reason =
                    format!("proof_observation_unrecorded(event_id={unrec_id},ts={unrec_ts})");
                claim_applicability.insert(
                    claim_id.clone(),
                    (
                        ProofApplicability::Unknown,
                        reason.clone(),
                        format!("sqlite:events/{unrec_id}"),
                    ),
                );
                out.proof_changes.push(ProofApplicabilityDelta {
                    subject_kind: "claim".to_string(),
                    subject_id: subject,
                    claim_id: Some(claim_id),
                    previous_applicability: None,
                    current_applicability: ProofApplicability::Unknown,
                    invalidated_or_stale: true,
                    reason,
                    evidence_ref: format!("sqlite:events/{unrec_id}"),
                    bound_commit: None,
                    current_head: head_commit.map(ToOwned::to_owned),
                });
                continue;
            }
            let latest: Option<(String, String, String, String, i64)> = conn
                .query_row(
                    "SELECT event_id, ts, surface, result, sla_seconds
                     FROM proof_events WHERE claim_id = ?1
                     ORDER BY ts DESC, event_id DESC LIMIT 1",
                    [&claim_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .ok();
            match latest {
                Some((ev_id, ts, surface, result, sla_seconds)) => {
                    let res_lower = result.to_ascii_lowercase();
                    let expired = parse_epoch_z(&ts)
                        .and_then(|t| {
                            u64::try_from(sla_seconds)
                                .ok()
                                .map(|s| t.saturating_add(s) <= now_epoch)
                        })
                        .unwrap_or(false);
                    let (app, invalidated, reason) = if res_lower == "pass" || res_lower == "passed"
                    {
                        if expired {
                            (
                                ProofApplicability::Stale,
                                true,
                                format!(
                                    "proof_event_sla_expired(surface={surface},sla={sla_seconds}s)"
                                ),
                            )
                        } else {
                            (
                                ProofApplicability::Proven,
                                false,
                                format!("proof_event_passed(surface={surface})"),
                            )
                        }
                    } else if res_lower == "fail" || res_lower == "failed" {
                        (
                            ProofApplicability::Failed,
                            true,
                            format!("proof_event_failed(surface={surface})"),
                        )
                    } else {
                        (
                            ProofApplicability::Unknown,
                            true,
                            format!("proof_event_result_unrecognized({result})"),
                        )
                    };
                    claim_applicability.insert(
                        claim_id.clone(),
                        (app, reason.clone(), format!("sqlite:proof_events/{ev_id}")),
                    );
                    if invalidated {
                        out.proof_changes.push(ProofApplicabilityDelta {
                            subject_kind: "claim".to_string(),
                            subject_id: subject,
                            claim_id: Some(claim_id),
                            previous_applicability: None,
                            current_applicability: app,
                            invalidated_or_stale: true,
                            reason,
                            evidence_ref: format!("sqlite:proof_events/{ev_id}"),
                            bound_commit: None,
                            current_head: head_commit.map(ToOwned::to_owned),
                        });
                    }
                }
                None => {
                    let reason = "no_proof_events_recorded_for_claim".to_string();
                    claim_applicability.insert(
                        claim_id.clone(),
                        (
                            ProofApplicability::NotProven,
                            reason.clone(),
                            format!("sqlite:claims/{claim_id}"),
                        ),
                    );
                    out.proof_changes.push(ProofApplicabilityDelta {
                        subject_kind: "claim".to_string(),
                        subject_id: subject,
                        claim_id: Some(claim_id.clone()),
                        previous_applicability: None,
                        current_applicability: ProofApplicability::NotProven,
                        invalidated_or_stale: false,
                        reason,
                        evidence_ref: format!("sqlite:claims/{claim_id}"),
                        bound_commit: None,
                        current_head: head_commit.map(ToOwned::to_owned),
                    });
                }
            }
        }
    }

    // 2. Load explicit task_verification bindings (checking commit SHA freshness in verification_artifacts).
    if let Ok(mut stmt) = conn.prepare(
        "SELECT todo_id, COALESCE(last_verified_status, ''), COALESCE(verification_artifacts, ''),
                COALESCE(updated_at, '')
         FROM task_verification ORDER BY todo_id ASC LIMIT ?1",
    ) && let Ok(rows) = stmt.query_map([MAX_SCANNED_ROWS], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
        ))
    }) {
        for (task_id, status, artifacts_raw, _updated) in rows.filter_map(Result::ok) {
            if let Some(ref filter_task) = query.task_id
                && filter_task != &task_id
            {
                continue;
            }
            let status_lower = status.to_ascii_lowercase();
            let verified_commit = serde_json::from_str::<Value>(&artifacts_raw)
                .ok()
                .and_then(|v| {
                    v.get("verified_commit_sha")
                        .or_else(|| v.get("commit_sha"))
                        .or_else(|| v.get("head_sha"))
                        .or_else(|| v.get("git_revision"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned)
                })
                .unwrap_or_default();
            let commit_mismatch = head_commit.is_some()
                && !verified_commit.is_empty()
                && head_commit != Some(verified_commit.as_str());
            if commit_mismatch {
                out.proof_changes.push(ProofApplicabilityDelta {
                    subject_kind: "task_verification".to_string(),
                    subject_id: task_id.clone(),
                    claim_id: None,
                    previous_applicability: Some(ProofApplicability::Proven),
                    current_applicability: ProofApplicability::Stale,
                    invalidated_or_stale: true,
                    reason: "verification_commit_mismatch_vs_current_head".to_string(),
                    evidence_ref: format!("sqlite:task_verification/{task_id}"),
                    bound_commit: Some(verified_commit),
                    current_head: head_commit.map(ToOwned::to_owned),
                });
                out.non_human.stale_or_failed_evidence_count += 1;
            } else if status_lower == "failed" {
                out.proof_changes.push(ProofApplicabilityDelta {
                    subject_kind: "task_verification".to_string(),
                    subject_id: task_id.clone(),
                    claim_id: None,
                    previous_applicability: None,
                    current_applicability: ProofApplicability::Failed,
                    invalidated_or_stale: true,
                    reason: "task_verification_status_failed".to_string(),
                    evidence_ref: format!("sqlite:task_verification/{task_id}"),
                    bound_commit: (!verified_commit.is_empty()).then_some(verified_commit),
                    current_head: head_commit.map(ToOwned::to_owned),
                });
                out.non_human.stale_or_failed_evidence_count += 1;
            }
        }
    }

    // 3. Load explicit obligations and check explicit required_proofs + state_commit_root.
    let mut obligation_ids: BTreeSet<String> = BTreeSet::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT id, intent_ref, risk_tier, required_proofs, state_commit_root, status, updated_at
         FROM obligations ORDER BY id ASC LIMIT ?1",
    ) && let Ok(rows) = stmt.query_map([MAX_SCANNED_ROWS], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, String>(6)?,
        ))
    }) {
        for (id, intent_ref, risk_tier, req_proofs_raw, commit_root, status, _updated) in
            rows.filter_map(Result::ok)
        {
            if let Some(ref filter_intent) = query.intent_id
                && filter_intent != &intent_ref
            {
                continue;
            }
            obligation_ids.insert(id.clone());
            let required_proofs: Vec<String> =
                serde_json::from_str(&req_proofs_raw).unwrap_or_default();
            let mut app = if required_proofs.is_empty() {
                ProofApplicability::NotProven
            } else {
                ProofApplicability::Proven
            };
            let mut any_invalidated = false;
            for pref in &required_proofs {
                if let Some((claim_app, _, _)) = claim_applicability.get(pref) {
                    match claim_app {
                        ProofApplicability::Failed => {
                            app = ProofApplicability::Failed;
                            any_invalidated = true;
                        }
                        ProofApplicability::Stale => {
                            if app != ProofApplicability::Failed {
                                app = ProofApplicability::Stale;
                            }
                            any_invalidated = true;
                        }
                        ProofApplicability::NotProven | ProofApplicability::Unknown => {
                            if app == ProofApplicability::Proven {
                                app = *claim_app;
                            }
                        }
                        ProofApplicability::Proven => {}
                    }
                } else if app == ProofApplicability::Proven {
                    app = ProofApplicability::Unknown;
                }
            }
            if let (Some(root_sha), Some(head)) = (commit_root.as_deref(), head_commit)
                && !root_sha.is_empty()
                && root_sha != head
            {
                app = ProofApplicability::Stale;
                any_invalidated = true;
            }
            let change_kind = if any_invalidated {
                ObligationChangeKind::EvidenceInvalidated
            } else if status.eq_ignore_ascii_case("failed") {
                ObligationChangeKind::StatusChanged
            } else {
                ObligationChangeKind::Unchanged
            };
            out.obligations.push(ObligationDeltaRecord {
                obligation_id: id.clone(),
                intent_ref,
                risk_tier,
                status,
                change_kind,
                required_proofs,
                evidence_applicability: app,
                epistemic_class: EpistemicClass::ObservedRecordedFact,
                relation_basis: RelationBasis::RecordedCausalOrContract,
                source_ref: format!("sqlite:obligations/{id}"),
            });
        }
    }

    // 4. Load explicit node_edges for supersession / contradiction / obligation linkage.
    // NEVER infer edges from names, timestamps, or matching IDs!
    let mut supersedes_map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut corrects_set: BTreeSet<String> = BTreeSet::new();
    let mut explicit_node_obligations: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if let Ok(mut stmt) = conn
        .prepare("SELECT source_id, target_id, edge_type FROM node_edges ORDER BY id ASC LIMIT ?1")
        && let Ok(rows) = stmt.query_map([MAX_SCANNED_ROWS], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })
    {
        for (source_id, target_id, edge_type) in rows.filter_map(Result::ok) {
            let et = edge_type.to_ascii_lowercase();
            if et == "supersedes" || et == "replaces" || et == "invalidates" {
                supersedes_map
                    .entry(target_id.clone())
                    .or_default()
                    .push(source_id.clone());
            } else if et == "corrects" {
                supersedes_map
                    .entry(target_id.clone())
                    .or_default()
                    .push(source_id.clone());
                corrects_set.insert(target_id.clone());
            } else if (et == "affects_obligation" || et == "governs" || et == "depends_on")
                && obligation_ids.contains(&target_id)
            {
                explicit_node_obligations
                    .entry(source_id)
                    .or_default()
                    .push(target_id);
            }
        }
    }

    // 5. Load decisions from `decisions` table.
    let mut seen_decision_ids: BTreeSet<String> = BTreeSet::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT id, session_id, question_id, tree_id, question_text, chosen_value, chosen_label,
                COALESCE(rationale, ''), COALESCE(user_note, ''), federation_node_id, created_at, actor
         FROM decisions ORDER BY created_at ASC, id ASC LIMIT ?1",
    ) && let Ok(rows) = stmt.query_map([MAX_SCANNED_ROWS], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, String>(6)?,
            r.get::<_, String>(7)?,
            r.get::<_, String>(8)?,
            r.get::<_, Option<String>>(9)?,
            r.get::<_, String>(10)?,
            r.get::<_, String>(11)?,
        ))
    }) {
        for (
            id,
            _session_id,
            question_id,
            tree_id,
            question_text,
            chosen_value,
            chosen_label,
            rationale,
            _user_note,
            fed_node_id,
            created_at,
            actor,
        ) in rows.filter_map(Result::ok)
        {
            seen_decision_ids.insert(id.clone());
            let superseded_by = fed_node_id
                .as_deref()
                .and_then(|nid| supersedes_map.get(nid))
                .or_else(|| supersedes_map.get(&id))
                .and_then(|v| v.last())
                .cloned();
            let superseded = superseded_by.is_some();
            let corrected = fed_node_id
                .as_deref()
                .is_some_and(|nid| corrects_set.contains(nid))
                || corrects_set.contains(&id);
            let affected_obligations = fed_node_id
                .as_deref()
                .and_then(|nid| explicit_node_obligations.get(nid))
                .cloned()
                .unwrap_or_default();
            let decision_class = classify_decision_authority(
                &tree_id,
                &question_id,
                "",
                &format!("{question_text} {chosen_label}"),
            );
            let disposition = if corrected {
                DecisionDisposition::Corrected
            } else if superseded {
                DecisionDisposition::Superseded
            } else {
                DecisionDisposition::AcceptedDecision
            };
            let stated_rationale =
                (!rationale.trim().is_empty()).then(|| trace::redact_string(rationale.trim()));
            let mut known_unknowns = Vec::new();
            if affected_obligations.is_empty() {
                known_unknowns.push("no_explicit_obligation_link_recorded".to_string());
            }
            known_unknowns.push("downstream_observed_effect_not_bound_to_decision_row".to_string());

            if let Some(ref rat) = stated_rationale {
                out.rationales.push(SupervisoryStatement {
                    code: "decision_stated_rationale".to_string(),
                    summary: format!("{id}: {rat}"),
                    source_ref: format!("sqlite:decisions/{id}"),
                    relation_basis: RelationBasis::AgentDeclared,
                    epistemic_class: EpistemicClass::AgentDeclaredRationale,
                });
            }
            out.facts.push(SupervisoryStatement {
                code: "decision_recorded".to_string(),
                summary: format!(
                    "Decision {id} ({tree_id}/{question_id}) chose '{chosen_label}' ({chosen_value}) by {actor}"
                ),
                source_ref: format!("sqlite:decisions/{id}"),
                relation_basis: RelationBasis::RecordedCausalOrContract,
                epistemic_class: EpistemicClass::ObservedRecordedFact,
            });
            out.decisions.push(MaterialDecisionDelta {
                decision_id: id.clone(),
                decision_class,
                disposition,
                accepted_decision: format!("{question_text} -> {chosen_label} ({chosen_value})"),
                superseded,
                superseded_by,
                corrected,
                stated_rationale,
                observed_effect: None,
                affected_obligations,
                evidence_applicability: ProofApplicability::Unknown,
                epistemic_class: EpistemicClass::ObservedRecordedFact,
                relation_basis: if superseded {
                    RelationBasis::RecordedCausalOrContract
                } else {
                    RelationBasis::Unknown
                },
                actor,
                revision_or_seq: Some(created_at),
                source_refs: vec![format!("sqlite:decisions/{id}")],
                known_unknowns,
            });
        }
    }

    // 6. Load federation nodes for `decision`, `assumption`, `hypothesis`, `constraint`.
    if let Ok(mut stmt) = conn.prepare(
        "SELECT id, node_type, status, priority, confidence, title, body, scope, tags, updated_at, actor
         FROM nodes
         WHERE LOWER(node_type) IN ('decision', 'assumption', 'hypothesis', 'constraint')
         ORDER BY updated_at ASC, id ASC LIMIT ?1",
    ) && let Ok(rows) = stmt.query_map([MAX_SCANNED_ROWS], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, String>(6)?,
            r.get::<_, String>(7)?,
            r.get::<_, String>(8)?,
            r.get::<_, String>(9)?,
            r.get::<_, String>(10)?,
        ))
    }) {
        for (id, node_type, status, _prio, _conf, title, body, scope, tags, updated_at, actor) in
            rows.filter_map(Result::ok)
        {
            if let Some(ref sf) = query.scope_filter
                && !scope.starts_with(sf.as_str())
                && !tags.contains(sf.as_str())
            {
                continue;
            }
            let nt = node_type.to_ascii_lowercase();
            let st = status.to_ascii_lowercase();
            let superseded_by = supersedes_map.get(&id).and_then(|v| v.last()).cloned();
            let affected_obligations = explicit_node_obligations
                .get(&id)
                .cloned()
                .unwrap_or_default();

            if nt == "assumption" || nt == "hypothesis" {
                let disproved_or_superseded = superseded_by.is_some()
                    || matches!(
                        st.as_str(),
                        "superseded" | "disproved" | "revoked" | "invalidated" | "deprecated"
                    );
                let relation_basis = if superseded_by.is_some() || !affected_obligations.is_empty()
                {
                    RelationBasis::RecordedCausalOrContract
                } else {
                    RelationBasis::AgentDeclared
                };
                if disproved_or_superseded && !affected_obligations.is_empty() {
                    out.consequences.push(SupervisoryStatement {
                        code: "assumption_invalidation_obligation_impact".to_string(),
                        summary: format!(
                            "Assumption {id} ({st}) has explicit linked obligations requiring review: {}",
                            affected_obligations.join(", ")
                        ),
                        source_ref: format!("sqlite:nodes/{id}"),
                        relation_basis: RelationBasis::StructuralReachability,
                        epistemic_class: EpistemicClass::SupportedPotentialConsequence,
                    });
                }
                out.assumptions.push(AssumptionDeltaRecord {
                    assumption_id: id.clone(),
                    statement: trace::redact_string(&title),
                    status: st,
                    changed_since_baseline: Some(disproved_or_superseded),
                    superseded_by,
                    affected_obligations,
                    affected_evidence_refs: Vec::new(),
                    epistemic_class: if disproved_or_superseded {
                        EpistemicClass::ObservedRecordedFact
                    } else {
                        EpistemicClass::AgentDeclaredRationale
                    },
                    relation_basis,
                    source_ref: format!("sqlite:nodes/{id}"),
                });
            } else if !seen_decision_ids.contains(&id) {
                let superseded = superseded_by.is_some() || st == "superseded" || st == "deprecated";
                let corrected = corrects_set.contains(&id) || st == "corrected";
                let decision_class = classify_decision_authority(&nt, &scope, &tags, &title);
                let disposition = if corrected {
                    DecisionDisposition::Corrected
                } else if superseded {
                    DecisionDisposition::Superseded
                } else if st == "rejected" || st == "revoked" {
                    DecisionDisposition::Rejected
                } else if st == "proposed" {
                    DecisionDisposition::Proposed
                } else if st == "requires_human" {
                    DecisionDisposition::RequiresHuman
                } else {
                    DecisionDisposition::AcceptedDecision
                };
                let stated_rationale =
                    (!body.trim().is_empty()).then(|| trace::redact_string(body.trim()));
                if let Some(ref rat) = stated_rationale {
                    out.rationales.push(SupervisoryStatement {
                        code: "node_decision_rationale".to_string(),
                        summary: format!("{id}: {rat}"),
                        source_ref: format!("sqlite:nodes/{id}"),
                        relation_basis: RelationBasis::AgentDeclared,
                        epistemic_class: EpistemicClass::AgentDeclaredRationale,
                    });
                }
                let mut known_unknowns = Vec::new();
                if affected_obligations.is_empty() {
                    known_unknowns.push("no_explicit_obligation_link_recorded".to_string());
                }
                out.decisions.push(MaterialDecisionDelta {
                    decision_id: id.clone(),
                    decision_class,
                    disposition,
                    accepted_decision: trace::redact_string(&title),
                    superseded,
                    superseded_by,
                    corrected,
                    stated_rationale,
                    observed_effect: None,
                    affected_obligations,
                    evidence_applicability: ProofApplicability::Unknown,
                    epistemic_class: EpistemicClass::ObservedRecordedFact,
                    relation_basis: if superseded {
                        RelationBasis::RecordedCausalOrContract
                    } else {
                        RelationBasis::AgentDeclared
                    },
                    actor,
                    revision_or_seq: Some(updated_at),
                    source_refs: vec![format!("sqlite:nodes/{id}")],
                    known_unknowns,
                });
            }
        }
    }

    // 7. Load events after `since_seq` (when supplied) for recorded material decision/intent/policy transitions.
    let min_seq_filter = query.since_seq.unwrap_or(0);
    if let Ok(mut stmt) = conn.prepare(
        "SELECT seq, event_id, stream, event_type, COALESCE(subject_kind, ''),
                COALESCE(subject_id, ''), actor, ts, payload
         FROM events
         WHERE seq > ?1
         ORDER BY seq ASC LIMIT ?2",
    ) && let Ok(rows) = stmt.query_map(
        crate::core::db::params![min_seq_filter as i64, MAX_SCANNED_ROWS],
        |r| {
            Ok((
                r.get::<_, u64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, String>(8)?,
            ))
        },
    ) {
        for (seq, event_id, stream, event_type, _subj_kind, subject_id, actor, _ts, payload_raw) in
            rows.filter_map(Result::ok)
        {
            if let Some(ref filter_task) = query.task_id
                && !subject_id.is_empty()
                && filter_task != &subject_id
            {
                continue;
            }
            let et_lower = event_type.to_ascii_lowercase();
            let raw_payload: Value = serde_json::from_str(&payload_raw).unwrap_or(Value::Null);
            let payload = raw_payload
                .get("payload")
                .filter(|v| v.is_object())
                .unwrap_or(&raw_payload);

            if et_lower.starts_with("decision.") || et_lower.starts_with("intent.") {
                let dec_id = payload
                    .get("decision_id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&event_id)
                    .to_string();
                let superseded_by = payload
                    .get("superseded_by")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned);
                let corrected = et_lower.contains("correct");
                let superseded = superseded_by.is_some() || et_lower.contains("supersed");
                let observed_effect = payload
                    .get("observed_effect")
                    .and_then(Value::as_str)
                    .map(trace::redact_string);
                let stated_rationale = payload
                    .get("rationale")
                    .and_then(Value::as_str)
                    .map(trace::redact_string);
                let affected_obligations: Vec<String> = payload
                    .get("affected_obligations")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(ToOwned::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
                let proposition = payload
                    .get("decision")
                    .or_else(|| payload.get("summary"))
                    .and_then(Value::as_str)
                    .map(trace::redact_string)
                    .unwrap_or_else(|| format!("{event_type} on {subject_id}"));
                let disposition = if corrected {
                    DecisionDisposition::Corrected
                } else if superseded {
                    DecisionDisposition::Superseded
                } else if et_lower.contains("reject") {
                    DecisionDisposition::Rejected
                } else {
                    DecisionDisposition::AcceptedDecision
                };
                out.decisions.push(MaterialDecisionDelta {
                    decision_id: dec_id,
                    decision_class: classify_decision_authority(
                        &event_type,
                        &stream,
                        "",
                        &proposition,
                    ),
                    disposition,
                    accepted_decision: proposition,
                    superseded,
                    superseded_by,
                    corrected,
                    stated_rationale,
                    observed_effect,
                    affected_obligations,
                    evidence_applicability: ProofApplicability::Unknown,
                    epistemic_class: EpistemicClass::ObservedRecordedFact,
                    relation_basis: RelationBasis::RecordedCausalOrContract,
                    actor,
                    revision_or_seq: Some(format!("seq:{seq}")),
                    source_refs: vec![format!("sqlite:events/{stream}:{seq}/{event_id}")],
                    known_unknowns: Vec::new(),
                });
            } else if et_lower.contains("human_decision")
                || et_lower.contains("escalation.admitted")
            {
                let question = payload
                    .get("question")
                    .or_else(|| payload.get("decision_question"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let why = payload
                    .get("why_agent_cannot_settle")
                    .and_then(Value::as_str)
                    .unwrap_or("Irreducible human judgment or independent authority required.")
                    .trim();
                let resolved = payload
                    .get("resolved")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if resolved || question.is_empty() {
                    continue;
                }
                if is_routine_kernel_admin_or_cli_noise(question)
                    || is_routine_kernel_admin_or_cli_noise(why)
                {
                    out.non_human.suppressed_routine_admin_count += 1;
                    out.non_human.autonomous_repair_possible_count += 1;
                    continue;
                }
                let required_authority = payload
                    .get("required_authority")
                    .and_then(Value::as_str)
                    .unwrap_or("repository_maintainer")
                    .to_string();
                let scope = payload
                    .get("scope")
                    .and_then(Value::as_str)
                    .unwrap_or("repository")
                    .to_string();
                let expires_at = payload
                    .get("expires_at")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned);
                if is_expired_timestamp(expires_at.as_deref(), now_epoch) == Some(true) {
                    continue;
                }
                let options: Vec<DecisionOptionConsequence> = payload
                    .get("options")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|opt| {
                                let label = opt.get("option").and_then(Value::as_str)?;
                                let cons = opt
                                    .get("consequence")
                                    .and_then(Value::as_str)
                                    .unwrap_or("consequence_unknown");
                                Some(DecisionOptionConsequence {
                                    option: trace::redact_string(label),
                                    known_consequence: trace::redact_string(cons),
                                    epistemic_class: EpistemicClass::SupportedPotentialConsequence,
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let rev = payload
                    .get("subject_revision")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| format!("seq:{seq}"));
                let dep_key = sha256_hex(
                    format!(
                        "event|{}|{}|{}|{}",
                        subject_id,
                        rev,
                        required_authority,
                        question.to_ascii_lowercase()
                    )
                    .as_bytes(),
                );
                out.human_deps.push(ActionableHumanDependency {
                    dependency_id: format!("hdep_{}", &dep_key[7..23]),
                    class: WorkDependencyClass::RequiredHumanDecision,
                    subject_kind: "event_escalation".to_string(),
                    subject_id: if subject_id.is_empty() {
                        event_id.clone()
                    } else {
                        subject_id
                    },
                    subject_revision: rev,
                    scope,
                    decision_question: trace::redact_string(question),
                    why_agent_cannot_settle: trace::redact_string(why),
                    options_and_consequences: options,
                    required_authority,
                    expires_at,
                    freshness: "current".to_string(),
                    permitted_continuation: "unrelated_authorized_work_may_continue_autonomously"
                        .to_string(),
                    admissible_dependency: true,
                    evidence_refs: vec![format!("sqlite:events/{stream}:{seq}/{event_id}")],
                    epistemic_class: EpistemicClass::ObservedRecordedFact,
                });
            }
        }
    }

    // 8. Check approvals table: expired approvals never count as active authorization.
    if let Ok(mut stmt) = conn.prepare(
        "SELECT approval_id, action_fingerprint, actor, ts, scope, expires_at
         FROM approvals ORDER BY ts DESC, approval_id ASC LIMIT ?1",
    ) && let Ok(rows) = stmt.query_map([MAX_SCANNED_ROWS], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, Option<String>>(5)?,
        ))
    }) {
        for (approval_id, fp, actor, _ts, scope, expires_at) in rows.filter_map(Result::ok) {
            if is_expired_timestamp(expires_at.as_deref(), now_epoch) == Some(true) {
                out.facts.push(SupervisoryStatement {
                    code: "approval_expired".to_string(),
                    summary: format!(
                        "Recorded approval {approval_id} by {actor} for scope '{scope}' (fingerprint {fp}) is expired and does not confer current authorization."
                    ),
                    source_ref: format!("sqlite:approvals/{approval_id}"),
                    relation_basis: RelationBasis::RecordedCausalOrContract,
                    epistemic_class: EpistemicClass::ObservedRecordedFact,
                });
            }
        }
    }

    out
}

fn classify_tasks_for_summary(tasks: &[TaskRecordView], summary: &mut NonHumanWorkSummary) {
    for t in tasks {
        let st = t.status.to_ascii_lowercase();
        if matches!(st.as_str(), "done" | "completed") {
            summary.eligible_completion_count += 1;
        } else if !t.depends_on.is_empty() && matches!(st.as_str(), "open" | "blocked") {
            summary.blocked_on_admitted_work_count += 1;
        } else if matches!(st.as_str(), "in_progress" | "claimed" | "open") {
            summary.autonomous_in_progress_count += 1;
        } else if st == "verification_pending" {
            summary.verification_pending_count += 1;
        }
    }
}

struct GovernanceDependencyInputs<'a> {
    doc: Option<&'a GovernanceDocument>,
    raw_gov: Option<&'a Value>,
    plan: Option<&'a GovernedPlan>,
    receipt: &'a ReceiptIntegrityProjection,
    head_commit: Option<&'a str>,
}

fn collect_governance_human_dependencies(
    inputs: &GovernanceDependencyInputs<'_>,
    deps: &mut Vec<ActionableHumanDependency>,
    non_human: &mut NonHumanWorkSummary,
    epistemic: &mut SupervisoryEpistemicSummary,
) {
    let GovernanceDependencyInputs {
        doc,
        raw_gov,
        plan,
        receipt,
        head_commit,
    } = *inputs;
    let subject_id = doc
        .and_then(|d| d.change.as_ref().map(|c| c.id.clone()))
        .unwrap_or_else(|| "active_change".to_string());
    let subject_rev = head_commit.unwrap_or("unborn").to_string();

    // Unresolved human questions & contradictions from governed plan (with raw JSON fallback
    // for partial/legacy governance.json documents).
    let mut plan_questions: Vec<String> = Vec::new();
    if let Some(p) = plan {
        plan_questions.extend(p.human_questions.iter().cloned());
        plan_questions.extend(p.unresolved_contradictions.iter().cloned());
    } else if let Some(raw) = raw_gov {
        for ptr in [
            "/sections/plan/human_questions",
            "/sections/plan/unresolved_contradictions",
        ] {
            if let Some(arr) = raw.pointer(ptr).and_then(Value::as_array) {
                for v in arr {
                    if let Some(s) = v.as_str() {
                        plan_questions.push(s.to_string());
                    }
                }
            }
        }
    }
    for q in &plan_questions {
        let trimmed = q.trim();
        if trimmed.is_empty() {
            continue;
        }
        if is_routine_kernel_admin_or_cli_noise(trimmed) {
            non_human.suppressed_routine_admin_count += 1;
            non_human.autonomous_repair_possible_count += 1;
            continue;
        }
        let dep_key = sha256_hex(
            format!(
                "gov_plan|{}|{}|{}",
                subject_id,
                subject_rev,
                trimmed.to_ascii_lowercase()
            )
            .as_bytes(),
        );
        deps.push(ActionableHumanDependency {
            dependency_id: format!("hdep_{}", &dep_key[7..23]),
            class: WorkDependencyClass::RequiredHumanDecision,
            subject_kind: "governed_plan".to_string(),
            subject_id: subject_id.clone(),
            subject_revision: subject_rev.clone(),
            scope: "accepted_intent_and_plan".to_string(),
            decision_question: trace::redact_string(trimmed),
            why_agent_cannot_settle:
                "Unresolved product/intent question or contradiction in governed plan cannot be settled by autonomous verification alone."
                    .to_string(),
            options_and_consequences: Vec::new(),
            required_authority: "repository_maintainer".to_string(),
            expires_at: None,
            freshness: "current".to_string(),
            permitted_continuation:
                "unrelated_authorized_work_may_continue_autonomously".to_string(),
            admissible_dependency: false,
            evidence_refs: vec![".decapod/governance.json#/sections/plan".to_string()],
            epistemic_class: EpistemicClass::AgentDeclaredRationale,
        });
    }

    // Explicit typed escalations recorded in governance.json sections.
    if let Some(raw) = raw_gov
        && let Some(arr) = raw
            .pointer("/sections/plan/escalations")
            .and_then(Value::as_array)
    {
        for item in arr {
            let permitted = item
                .get("human_escalation_permitted")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let resolved = item
                .get("resolved")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if !permitted || resolved {
                continue;
            }
            let question = item
                .get("question")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if question.is_empty() {
                continue;
            }
            if is_routine_kernel_admin_or_cli_noise(question) {
                non_human.suppressed_routine_admin_count += 1;
                non_human.autonomous_repair_possible_count += 1;
                continue;
            }
            let authority = item
                .get("required_authority")
                .and_then(Value::as_str)
                .unwrap_or("repository_maintainer")
                .to_string();
            let why = item
                .get("why_agent_cannot_settle")
                .or_else(|| item.get("limitations"))
                .and_then(Value::as_str)
                .unwrap_or("Admitted escalation requires independent human judgment or authority.")
                .to_string();
            let dep_key = sha256_hex(
                format!(
                    "gov_escalation|{}|{}|{}|{}",
                    subject_id,
                    subject_rev,
                    authority,
                    question.to_ascii_lowercase()
                )
                .as_bytes(),
            );
            deps.push(ActionableHumanDependency {
                dependency_id: format!("hdep_{}", &dep_key[7..23]),
                class: WorkDependencyClass::RequiredHumanDecision,
                subject_kind: "admitted_escalation".to_string(),
                subject_id: subject_id.clone(),
                subject_revision: subject_rev.clone(),
                scope: item
                    .get("scope")
                    .and_then(Value::as_str)
                    .unwrap_or("repository")
                    .to_string(),
                decision_question: trace::redact_string(question),
                why_agent_cannot_settle: trace::redact_string(&why),
                options_and_consequences: Vec::new(),
                required_authority: authority,
                expires_at: item
                    .get("expires_at")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
                freshness: "current".to_string(),
                permitted_continuation: "unrelated_authorized_work_may_continue_autonomously"
                    .to_string(),
                admissible_dependency: true,
                evidence_refs: vec![
                    ".decapod/governance.json#/sections/plan/escalations".to_string(),
                ],
                epistemic_class: EpistemicClass::ObservedRecordedFact,
            });
        }
    }

    // Stale/forged validation receipt is stale/failed evidence, NEVER human CLI work.
    if receipt.present && (receipt.forged_or_tampered || receipt.stale_vs_head) {
        non_human.stale_or_failed_evidence_count += 1;
        non_human.autonomous_repair_possible_count += 1;
        epistemic.observed_recorded_facts.push(SupervisoryStatement {
            code: if receipt.forged_or_tampered {
                "validation_receipt_tampered".to_string()
            } else {
                "validation_receipt_stale_vs_head".to_string()
            },
            summary: format!(
                "Validation receipt is not currently applicable to HEAD {} (integrity_valid={}, stale_vs_head={}); agent re-validation owns recovery.",
                subject_rev, receipt.integrity_valid, receipt.stale_vs_head
            ),
            source_ref: ".decapod/governance.json#/sections/validation".to_string(),
            relation_basis: RelationBasis::RecordedCausalOrContract,
            epistemic_class: EpistemicClass::ObservedRecordedFact,
        });
    }
}

fn deduplicate_and_sort_human_dependencies(
    raw: Vec<ActionableHumanDependency>,
    non_human: &mut NonHumanWorkSummary,
) -> Vec<ActionableHumanDependency> {
    let mut seen: BTreeSet<(String, String, String, String, String)> = BTreeSet::new();
    let mut out = Vec::new();
    for dep in raw {
        // Hard P0 #1949/#2294 final safety barrier: NEVER allow routine admin/CLI
        // instructions or non-human classes into actionable_human_dependencies.
        if !matches!(
            dep.class,
            WorkDependencyClass::RequiredHumanDecision
                | WorkDependencyClass::PolicyRequiredHumanReview
        ) {
            continue;
        }
        if is_routine_kernel_admin_or_cli_noise(&dep.decision_question)
            || is_routine_kernel_admin_or_cli_noise(&dep.why_agent_cannot_settle)
            || is_routine_kernel_admin_or_cli_noise(&dep.permitted_continuation)
        {
            non_human.suppressed_routine_admin_count += 1;
            non_human.autonomous_repair_possible_count += 1;
            continue;
        }
        let key = (
            dep.subject_kind.clone(),
            dep.subject_id.clone(),
            dep.subject_revision.clone(),
            dep.required_authority.to_ascii_lowercase(),
            dep.decision_question.trim().to_ascii_lowercase(),
        );
        if seen.insert(key) {
            out.push(dep);
        } else {
            non_human.deduplicated_count += 1;
        }
    }
    // Deterministic ordering: class priority (RequiredHumanDecision before
    // PolicyRequiredHumanReview), then subject_id, subject_revision, dependency_id.
    // Zero invented urgency scores.
    out.sort_by(|a, b| {
        a.class
            .cmp(&b.class)
            .then_with(|| a.subject_id.cmp(&b.subject_id))
            .then_with(|| a.subject_revision.cmp(&b.subject_revision))
            .then_with(|| a.dependency_id.cmp(&b.dependency_id))
    });
    out
}

/// Compute the canonical read-only supervisory re-entry delta and bounded
/// actionable human dependencies projection (#2053, #2054, #1949, #2294, #2277).
pub fn project_supervisory_reentry(
    repo_root: &Path,
    query: &SupervisoryReentryQuery,
) -> Result<SupervisoryReentryProjection, DecapodError> {
    validate_requested_schema_version(query.expected_schema_version.as_deref())?;
    resolve_and_validate_backend_profile(repo_root, query.backend_profile.as_deref())?;
    let is_cloud = is_cloud_backend(repo_root);
    let now_epoch = parse_epoch_z(&time::now_epoch_z()).unwrap_or(0);

    let (snapshot, mid) = capture_observation_with(repo_root, |root, data_root| {
        let mut epistemic = SupervisoryEpistemicSummary::default();
        let mut completeness_reasons = Vec::new();

        let head_commit = run_git_stdout_trimmed(root, &["rev-parse", "--verify", "HEAD"]);
        let current_doc = governance_document::load(root).ok().flatten();
        let current_raw_gov = load_raw_governance_json_readonly(root);
        let current_plan: Option<GovernedPlan> = current_doc
            .as_ref()
            .and_then(|d| d.sections.get("plan"))
            .and_then(|v| serde_json::from_value(v.clone()).ok());
        let current_lineage = extract_intent_lineage(current_doc.as_ref(), current_plan.as_ref());
        let current_receipt = current_doc
            .as_ref()
            .map(|d| inspect_validation_receipt(Some(d), head_commit.as_deref()))
            .or_else(|| {
                current_raw_gov
                    .as_ref()
                    .and_then(|v| v.pointer("/sections/validation"))
                    .map(|val| inspect_validation_receipt_value(Some(val), head_commit.as_deref()))
            })
            .unwrap_or(ReceiptIntegrityProjection {
                present: false,
                integrity_valid: false,
                forged_or_tampered: false,
                integrity_error: None,
                status: None,
                git_revision: None,
                stale_vs_head: false,
                pass_count: 0,
                fail_count: 0,
                warn_count: 0,
                receipt_hash: None,
            });

        // 1. Resolve explicit prior observation baseline.
        let has_any_ref = query.baseline_ref.is_some()
            || query.since_seq.is_some()
            || query.since_revision.is_some();

        let mut resolved_baseline_commit: Option<String> = None;
        let mut baseline_gov: Option<Value> = None;
        let mut resolution_status = if has_any_ref {
            BaselineResolutionStatus::Resolved
        } else {
            BaselineResolutionStatus::NotSpecified
        };
        let mut completeness = if has_any_ref {
            HistoryCompleteness::Complete
        } else {
            HistoryCompleteness::Unavailable
        };

        if !has_any_ref {
            completeness_reasons.push("no_baseline_reference_supplied".to_string());
            epistemic.unknowns.push(SupervisoryStatement {
                code: "baseline_not_specified".to_string(),
                summary: "No prior observation baseline (baseline_ref, since_seq, or since_revision) was supplied; delta relative to prior review is unavailable rather than empty."
                    .to_string(),
                source_ref: "query:baseline".to_string(),
                relation_basis: RelationBasis::Unknown,
                epistemic_class: EpistemicClass::Unknown,
            });
        }

        if let Some(ref raw_ref) = query.baseline_ref {
            match validate_ref_token(raw_ref) {
                None => {
                    resolution_status = BaselineResolutionStatus::Unavailable;
                    completeness = HistoryCompleteness::Unavailable;
                    completeness_reasons.push("invalid_baseline_ref_syntax".to_string());
                    epistemic.unknowns.push(SupervisoryStatement {
                        code: "baseline_ref_invalid".to_string(),
                        summary: "Supplied baseline_ref failed safety validation and could not be resolved; delta is unavailable, not empty.".to_string(),
                        source_ref: "query:baseline_ref".to_string(),
                        relation_basis: RelationBasis::Unknown,
                        epistemic_class: EpistemicClass::Unknown,
                    });
                }
                Some(valid_ref) => {
                    let rev_spec = format!("{valid_ref}^{{commit}}");
                    match run_git_stdout_trimmed(root, &["rev-parse", "--verify", &rev_spec]) {
                        Some(sha) => {
                            resolved_baseline_commit = Some(sha.clone());
                            baseline_gov = load_governance_at_commit(root, &sha);
                            if baseline_gov.is_none() {
                                resolution_status = BaselineResolutionStatus::Partial;
                                if completeness == HistoryCompleteness::Complete {
                                    completeness = HistoryCompleteness::Partial;
                                }
                                completeness_reasons
                                    .push("baseline_governance_json_unavailable".to_string());
                                epistemic.unknowns.push(SupervisoryStatement {
                                    code: "baseline_governance_unavailable".to_string(),
                                    summary: format!(
                                        "Git commit {sha} resolved, but .decapod/governance.json was absent or unreadable at that baseline; intent/constraint delta is partial."
                                    ),
                                    source_ref: format!("git:{sha}:.decapod/governance.json"),
                                    relation_basis: RelationBasis::Unknown,
                                    epistemic_class: EpistemicClass::Unknown,
                                });
                            } else {
                                epistemic.observed_recorded_facts.push(SupervisoryStatement {
                                    code: "baseline_git_resolved".to_string(),
                                    summary: format!(
                                        "Resolved prior observation baseline commit {sha} (observation baseline only; does not imply human approval)."
                                    ),
                                    source_ref: format!("git:{sha}"),
                                    relation_basis: RelationBasis::RecordedCausalOrContract,
                                    epistemic_class: EpistemicClass::ObservedRecordedFact,
                                });
                            }
                        }
                        None => {
                            resolution_status = BaselineResolutionStatus::Unavailable;
                            completeness = HistoryCompleteness::Unavailable;
                            completeness_reasons.push("baseline_ref_not_found".to_string());
                            epistemic.unknowns.push(SupervisoryStatement {
                                code: "baseline_ref_not_found".to_string(),
                                summary: format!(
                                    "Prior baseline_ref '{valid_ref}' was not found in repository Git history; delta is unavailable rather than empty."
                                ),
                                source_ref: format!("git:{valid_ref}"),
                                relation_basis: RelationBasis::Unknown,
                                epistemic_class: EpistemicClass::Unknown,
                            });
                        }
                    }
                }
            }
        }

        // 2. Read canonical SQLite state strictly read-only (`PRAGMA query_only = ON`).
        //    Never consult local SQLite in Cloud mode (zero implicit backend fallback).
        let mut sql_facts = if is_cloud {
            SqliteSupervisoryFacts {
                db_present: false,
                ..SqliteSupervisoryFacts::default()
            }
        } else {
            match open_sqlite_readonly(data_root) {
                Ok(Some(conn)) => {
                    query_sqlite_facts(&conn, query, head_commit.as_deref(), now_epoch)
                }
                Ok(None) => SqliteSupervisoryFacts {
                    db_present: false,
                    ..SqliteSupervisoryFacts::default()
                },
                Err(err) => SqliteSupervisoryFacts {
                    db_present: true,
                    read_error: Some(err),
                    ..SqliteSupervisoryFacts::default()
                },
            }
        };

        // Check SQLite event history completeness against `since_seq`.
        if let Some(since_seq) = query.since_seq {
            if !sql_facts.db_present || sql_facts.read_error.is_some() {
                if resolution_status == BaselineResolutionStatus::Resolved {
                    resolution_status = BaselineResolutionStatus::Unavailable;
                }
                completeness = HistoryCompleteness::Unavailable;
                completeness_reasons.push("sqlite_db_unavailable_for_since_seq".to_string());
                epistemic.unknowns.push(SupervisoryStatement {
                    code: "sqlite_unavailable".to_string(),
                    summary: "Canonical SQLite datastore is absent or unreadable; event delta since_seq is unavailable rather than empty.".to_string(),
                    source_ref: "sqlite:events".to_string(),
                    relation_basis: RelationBasis::Unknown,
                    epistemic_class: EpistemicClass::Unknown,
                });
            } else if let Some(max_seq) = sql_facts.max_event_seq {
                if since_seq > max_seq {
                    resolution_status = BaselineResolutionStatus::Unavailable;
                    completeness = HistoryCompleteness::Unavailable;
                    completeness_reasons
                        .push("since_seq_ahead_of_observed_event_stream".to_string());
                    epistemic.unknowns.push(SupervisoryStatement {
                        code: "since_seq_ahead_of_stream".to_string(),
                        summary: format!(
                            "Requested since_seq={since_seq} exceeds current observed max event seq={max_seq}; history may be reset, compacted, or from another store."
                        ),
                        source_ref: "sqlite:events".to_string(),
                        relation_basis: RelationBasis::Unknown,
                        epistemic_class: EpistemicClass::Unknown,
                    });
                } else if let Some(min_seq) = sql_facts.min_event_seq
                    && min_seq > since_seq.saturating_add(1)
                {
                    if resolution_status == BaselineResolutionStatus::Resolved {
                        resolution_status = BaselineResolutionStatus::Partial;
                    }
                    if completeness == HistoryCompleteness::Complete {
                        completeness = HistoryCompleteness::Partial;
                    }
                    completeness_reasons.push("event_retention_gap_before_since_seq".to_string());
                    epistemic.unknowns.push(SupervisoryStatement {
                        code: "event_history_gap".to_string(),
                        summary: format!(
                            "Retained event stream starts at seq={min_seq}, leaving a gap after requested since_seq={since_seq}; delta is partial."
                        ),
                        source_ref: "sqlite:events".to_string(),
                        relation_basis: RelationBasis::Unknown,
                        epistemic_class: EpistemicClass::Unknown,
                    });
                }
            } else if since_seq > 0 {
                resolution_status = BaselineResolutionStatus::Unavailable;
                completeness = HistoryCompleteness::Unavailable;
                completeness_reasons.push("event_stream_empty_for_nonzero_since_seq".to_string());
                epistemic.unknowns.push(SupervisoryStatement {
                    code: "event_stream_empty".to_string(),
                    summary: format!(
                        "Event stream is empty for requested since_seq={since_seq}; prior history is unavailable rather than unchanged."
                    ),
                    source_ref: "sqlite:events".to_string(),
                    relation_basis: RelationBasis::Unknown,
                    epistemic_class: EpistemicClass::Unknown,
                });
            }
        }

        // Check `since_revision` against current governance revision when supplied.
        let current_inst_rev = current_lineage.instruction_revision.clone().or_else(|| {
            current_raw_gov
                .as_ref()
                .and_then(extract_instruction_revision_from_gov)
        });
        if let Some(ref since_rev) = query.since_revision {
            let matches_current = current_inst_rev.as_deref() == Some(since_rev.as_str());
            if !matches_current && baseline_gov.is_none() && query.since_seq.is_none() {
                if resolution_status == BaselineResolutionStatus::Resolved {
                    resolution_status = BaselineResolutionStatus::Partial;
                }
                if completeness == HistoryCompleteness::Complete {
                    completeness = HistoryCompleteness::Partial;
                }
                completeness_reasons.push("prior_revision_snapshot_not_retained".to_string());
                epistemic.unknowns.push(SupervisoryStatement {
                    code: "prior_revision_unretained".to_string(),
                    summary: format!(
                        "Prior revision '{since_rev}' differs from current revision {:?}, and no Git baseline_ref was supplied to diff exact prior governance text; delta is partial.",
                        current_inst_rev
                    ),
                    source_ref: "query:since_revision".to_string(),
                    relation_basis: RelationBasis::Unknown,
                    epistemic_class: EpistemicClass::Unknown,
                });
            }
        }

        // 3. Compute intent, constraint, and assumption deltas (baseline vs current).
        let current_constraints = current_raw_gov
            .as_ref()
            .map(extract_constraints_from_gov)
            .unwrap_or_default();
        let current_assumptions = current_raw_gov
            .as_ref()
            .map(extract_assumptions_from_gov)
            .unwrap_or_default();
        let current_raw_intent = current_lineage.original_intent.clone().or_else(|| {
            current_raw_gov
                .as_ref()
                .and_then(extract_raw_intent_from_gov)
        });

        let (
            baseline_instruction_revision,
            intent_changed,
            originating_request_preserved,
            constraints_added,
            constraints_removed,
            mut gov_assumption_changes,
        ) = if let Some(ref bgov) = baseline_gov {
            let base_raw_intent = extract_raw_intent_from_gov(bgov);
            let base_rev = extract_instruction_revision_from_gov(bgov);
            let base_constraints = extract_constraints_from_gov(bgov);
            let base_assumptions = extract_assumptions_from_gov(bgov);

            let added: Vec<String> = current_constraints
                .difference(&base_constraints)
                .cloned()
                .collect();
            let removed: Vec<String> = base_constraints
                .difference(&current_constraints)
                .cloned()
                .collect();
            let raw_preserved = match (&base_raw_intent, &current_raw_intent) {
                (Some(a), Some(b)) => a == b,
                (None, _) => true,
                (Some(_), None) => false,
            };
            let changed = !added.is_empty()
                || !removed.is_empty()
                || !raw_preserved
                || base_rev != current_inst_rev;

            let mut a_changes = Vec::new();
            for added_a in current_assumptions.difference(&base_assumptions) {
                a_changes.push(AssumptionDeltaRecord {
                    assumption_id: format!(
                        "gov_assumption_{}",
                        &sha256_hex(added_a.as_bytes())[7..19]
                    ),
                    statement: added_a.clone(),
                    status: "added_since_baseline".to_string(),
                    changed_since_baseline: Some(true),
                    superseded_by: None,
                    affected_obligations: Vec::new(),
                    affected_evidence_refs: Vec::new(),
                    epistemic_class: EpistemicClass::AgentDeclaredRationale,
                    relation_basis: RelationBasis::AgentDeclared,
                    source_ref: ".decapod/governance.json#/intents".to_string(),
                });
            }
            for removed_a in base_assumptions.difference(&current_assumptions) {
                a_changes.push(AssumptionDeltaRecord {
                    assumption_id: format!(
                        "gov_assumption_{}",
                        &sha256_hex(removed_a.as_bytes())[7..19]
                    ),
                    statement: removed_a.clone(),
                    status: "removed_or_superseded_since_baseline".to_string(),
                    changed_since_baseline: Some(true),
                    superseded_by: None,
                    affected_obligations: Vec::new(),
                    affected_evidence_refs: Vec::new(),
                    epistemic_class: EpistemicClass::ObservedRecordedFact,
                    relation_basis: RelationBasis::RecordedCausalOrContract,
                    source_ref: ".decapod/governance.json#/intents".to_string(),
                });
            }
            (
                base_rev,
                Some(changed),
                raw_preserved,
                added,
                removed,
                a_changes,
            )
        } else {
            (None, None, true, Vec::new(), Vec::new(), Vec::new())
        };

        // Also include validation receipt staleness in proof_changes.
        if current_receipt.present
            && (current_receipt.forged_or_tampered || current_receipt.stale_vs_head)
        {
            sql_facts.proof_changes.push(ProofApplicabilityDelta {
                subject_kind: "validation_receipt".to_string(),
                subject_id: current_receipt
                    .receipt_hash
                    .clone()
                    .unwrap_or_else(|| "governance_validation_receipt".to_string()),
                claim_id: None,
                previous_applicability: Some(ProofApplicability::Proven),
                current_applicability: if current_receipt.forged_or_tampered {
                    ProofApplicability::Failed
                } else {
                    ProofApplicability::Stale
                },
                invalidated_or_stale: true,
                reason: if current_receipt.forged_or_tampered {
                    "validation_receipt_forged_or_tampered".to_string()
                } else {
                    "validation_receipt_stale_vs_head".to_string()
                },
                evidence_ref: ".decapod/governance.json#/sections/validation".to_string(),
                bound_commit: current_receipt.git_revision.clone(),
                current_head: head_commit.clone(),
            });
        }

        // #2492 & #2530: Evaluate active trajectory failed checks, blockers, dependent proof
        // bindings & open defects even at unchanged HEAD (`--baseline-ref <HEAD>`) so unresolved
        // failed checks or withheld credit always surface in supervisory re-entry.
        let current_trajectory: Option<crate::core::trajectory::TrajectoryArtifact> = current_doc
            .as_ref()
            .and_then(|d| d.sections.get("trajectory"))
            .or_else(|| {
                current_raw_gov
                    .as_ref()
                    .and_then(|v| v.pointer("/sections/trajectory"))
            })
            .and_then(|v| serde_json::from_value(v.clone()).ok());
        if let Some(ref traj) = current_trajectory {
            let trajectory_matches_task = query
                .task_id
                .as_deref()
                .is_none_or(|qid| traj.task_id.as_deref().is_none_or(|tid| tid == qid));
            if trajectory_matches_task {
                for check in &traj.checks {
                    if check.status == crate::core::trajectory::TrajectoryCheckStatus::Failed {
                        let source_ref = format!(
                            ".decapod/governance.json#/sections/trajectory/checks/{}",
                            check.name
                        );
                        let reason = format!(
                            "trajectory_check_failed(run_id={}, check={})",
                            traj.run_id, check.name
                        );
                        sql_facts.proof_changes.push(ProofApplicabilityDelta {
                            subject_kind: "trajectory_check".to_string(),
                            subject_id: check.name.clone(),
                            claim_id: traj.task_id.clone(),
                            previous_applicability: None,
                            current_applicability: ProofApplicability::Failed,
                            invalidated_or_stale: true,
                            reason,
                            evidence_ref: source_ref.clone(),
                            bound_commit: head_commit.clone(),
                            current_head: head_commit.clone(),
                        });
                        sql_facts.non_human.stale_or_failed_evidence_count += 1;
                        epistemic
                            .observed_recorded_facts
                            .push(SupervisoryStatement {
                                code: "trajectory_check_failed".to_string(),
                                summary: format!(
                                    "Trajectory check '{}' failed in run '{}' (status=failed).",
                                    check.name, traj.run_id
                                ),
                                source_ref,
                                relation_basis: RelationBasis::RecordedCausalOrContract,
                                epistemic_class: EpistemicClass::ObservedRecordedFact,
                            });
                    }
                }
                for blocker in &traj.blockers {
                    let trimmed = blocker.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    epistemic
                        .observed_recorded_facts
                        .push(SupervisoryStatement {
                            code: "trajectory_blocker".to_string(),
                            summary: format!(
                                "Active trajectory blocker in run '{}': {}",
                                traj.run_id,
                                trace::redact_string(trimmed)
                            ),
                            source_ref: ".decapod/governance.json#/sections/trajectory/blockers"
                                .to_string(),
                            relation_basis: RelationBasis::RecordedCausalOrContract,
                            epistemic_class: EpistemicClass::ObservedRecordedFact,
                        });
                }
            }
        }
        if let Some(ref traj) = current_trajectory
            && (!traj.dependent_proofs.is_empty() || !traj.defect_dispositions.is_empty())
        {
            let mut dep_revisions: Vec<crate::core::obligation_ledger::CurrentDependencyRevision> =
                Vec::new();
            let mut obl_deps: BTreeMap<String, Vec<String>> = BTreeMap::new();
            if !is_cloud && let Ok(Some(conn)) = open_sqlite_readonly(data_root) {
                let adopted = crate::plugins::decide::read_adopted_decisions_readonly(&conn, None);
                let mut active_by_id_count: BTreeMap<String, usize> = BTreeMap::new();
                for rec in &adopted {
                    if rec.effective_status == crate::plugins::decide::AdoptedDecisionStatus::Active
                    {
                        *active_by_id_count
                            .entry(rec.account.decision_id.clone())
                            .or_insert(0) += 1;
                    }
                }
                for rec in &adopted {
                    if rec.effective_status == crate::plugins::decide::AdoptedDecisionStatus::Active
                    {
                        let rev = crate::core::obligation_ledger::CurrentDependencyRevision {
                            dependency_id: format!(
                                "decision:{}@{}",
                                rec.account.decision_id, rec.account.scope
                            ),
                            current_revision: rec.account.decision_version.clone(),
                            current_digest: rec.account.decision_digest.clone(),
                            change_reason: Some(
                                crate::core::obligation_ledger::InvalidationReason::DependencyRevisionChanged,
                            ),
                            upstream_satisfied: true,
                        };
                        dep_revisions.push(rev);
                        if active_by_id_count
                            .get(&rec.account.decision_id)
                            .copied()
                            .unwrap_or(0)
                            == 1
                        {
                            dep_revisions.push(
                                crate::core::obligation_ledger::CurrentDependencyRevision {
                                    dependency_id: format!("decision:{}", rec.account.decision_id),
                                    current_revision: rec.account.decision_version.clone(),
                                    current_digest: rec.account.decision_digest.clone(),
                                    change_reason: Some(
                                        crate::core::obligation_ledger::InvalidationReason::DependencyRevisionChanged,
                                    ),
                                    upstream_satisfied: true,
                                },
                            );
                        }
                    }
                }
                if let Ok(mut stmt) = conn.prepare(
                    "SELECT from_id, to_id FROM obligation_edges WHERE kind = 'depends_on' ORDER BY from_id ASC, to_id ASC LIMIT ?1",
                ) && let Ok(rows) = stmt.query_map([MAX_SCANNED_ROWS], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                }) {
                    for (from_id, to_id) in rows.flatten() {
                        obl_deps.entry(from_id).or_default().push(to_id);
                    }
                }
            }

            let mut combined_defects = current_plan
                .as_ref()
                .map(|p| p.defect_dispositions.clone())
                .unwrap_or_default();
            combined_defects.extend(traj.defect_dispositions.iter().cloned());

            let bound_commits: BTreeMap<&str, &str> = traj
                .dependent_proofs
                .iter()
                .map(|p| (p.proof_id.as_str(), p.candidate_revision.as_str()))
                .collect();

            let dep_report = crate::core::obligation_ledger::evaluate_dependent_proof_invalidation(
                head_commit.as_deref().unwrap_or(""),
                &obl_deps,
                &dep_revisions,
                &combined_defects,
                &traj.dependent_proofs,
            );
            for inv in dep_report.invalidated_proofs {
                let is_unknown_coverage = inv.invalidating_dependencies.iter().any(|d| {
                    matches!(
                        d.disposition,
                        crate::core::obligation_ledger::DependencyDriftDisposition::MissingDependencyCoverage
                            | crate::core::obligation_ledger::DependencyDriftDisposition::ConflictingDependencyRevision
                    )
                });
                let current_applicability = if is_unknown_coverage {
                    ProofApplicability::Unknown
                } else {
                    ProofApplicability::Stale
                };
                let summary_parts: Vec<String> = inv
                    .invalidating_dependencies
                    .iter()
                    .map(|d| {
                        format!(
                            "{}:{:?}(bound={}->current={})",
                            d.dependency_id, d.disposition, d.bound_revision, d.current_revision
                        )
                    })
                    .collect();
                let reason = format!(
                    "dependent_proof_credit_withheld({})",
                    summary_parts.join("; ")
                );
                let bound_commit = bound_commits
                    .get(inv.proof_id.as_str())
                    .map(|s| (*s).to_string());
                sql_facts.proof_changes.push(ProofApplicabilityDelta {
                    subject_kind: "dependent_proof".to_string(),
                    subject_id: inv.proof_id.clone(),
                    claim_id: Some(inv.obligation_id.clone()),
                    previous_applicability: Some(ProofApplicability::Proven),
                    current_applicability,
                    invalidated_or_stale: true,
                    reason: reason.clone(),
                    evidence_ref: if inv.preserved_historical_evidence_ref.trim().is_empty() {
                        ".decapod/governance.json#/sections/trajectory/dependent_proofs".to_string()
                    } else {
                        inv.preserved_historical_evidence_ref.clone()
                    },
                    bound_commit,
                    current_head: head_commit.clone(),
                });
                sql_facts.non_human.stale_or_failed_evidence_count += 1;
                let stmt = SupervisoryStatement {
                    code: if is_unknown_coverage {
                        "dependent_proof_coverage_unknown_or_conflicting".to_string()
                    } else {
                        "dependent_proof_invalidated".to_string()
                    },
                    summary: format!(
                        "Dependent proof '{}' for obligation '{}' cannot retain current credit: {}",
                        inv.proof_id, inv.obligation_id, reason
                    ),
                    source_ref: ".decapod/governance.json#/sections/trajectory/dependent_proofs"
                        .to_string(),
                    relation_basis: if is_unknown_coverage {
                        RelationBasis::Unknown
                    } else {
                        RelationBasis::RecordedCausalOrContract
                    },
                    epistemic_class: if is_unknown_coverage {
                        EpistemicClass::Unknown
                    } else {
                        EpistemicClass::ObservedRecordedFact
                    },
                };
                if is_unknown_coverage {
                    epistemic.unknowns.push(stmt);
                } else {
                    epistemic.observed_recorded_facts.push(stmt);
                }
            }
        }

        // 4. Classify tasks for non-human summary and collect governance human dependencies.
        let tasks_outcome = read_tasks_readonly_for_backend(root, data_root, is_cloud, 512);
        classify_tasks_for_summary(&tasks_outcome.tasks, &mut sql_facts.non_human);
        collect_governance_human_dependencies(
            &GovernanceDependencyInputs {
                doc: current_doc.as_ref(),
                raw_gov: current_raw_gov.as_ref(),
                plan: current_plan.as_ref(),
                receipt: &current_receipt,
                head_commit: head_commit.as_deref(),
            },
            &mut sql_facts.human_deps,
            &mut sql_facts.non_human,
            &mut epistemic,
        );

        let deduped_human_deps =
            deduplicate_and_sort_human_dependencies(sql_facts.human_deps, &mut sql_facts.non_human);

        // Merge epistemic statements cleanly.
        epistemic.observed_recorded_facts.extend(sql_facts.facts);
        epistemic
            .agent_declared_rationales
            .extend(sql_facts.rationales);
        epistemic
            .supported_potential_consequences
            .extend(sql_facts.consequences);
        epistemic.unknowns.extend(sql_facts.unknowns);

        gov_assumption_changes.extend(sql_facts.assumptions);

        // Deterministic sort on material decisions & assumptions & proof changes.
        sql_facts.decisions.sort_by(|a, b| {
            a.decision_id
                .cmp(&b.decision_id)
                .then_with(|| a.revision_or_seq.cmp(&b.revision_or_seq))
        });
        gov_assumption_changes.sort_by(|a, b| a.assumption_id.cmp(&b.assumption_id));
        sql_facts.proof_changes.sort_by(|a, b| {
            a.subject_kind
                .cmp(&b.subject_kind)
                .then_with(|| a.subject_id.cmp(&b.subject_id))
                .then_with(|| a.claim_id.cmp(&b.claim_id))
        });

        Ok(MidReadOutput {
            baseline: BaselineObservationRef {
                baseline_ref: query.baseline_ref.clone(),
                resolved_baseline_commit,
                since_seq: query.since_seq,
                since_revision: query.since_revision.clone(),
                is_observation_baseline_only: true,
                resolution_status,
                completeness,
                completeness_reasons,
                observed_min_event_seq: sql_facts.min_event_seq,
                observed_max_event_seq: sql_facts.max_event_seq,
            },
            intent_delta: IntentConstraintDelta {
                intent_id: current_lineage.intent_id,
                originating_intent_immutable: current_raw_intent,
                current_refined_intent: current_lineage.refined_intent,
                originating_request_preserved,
                baseline_instruction_revision,
                current_instruction_revision: current_inst_rev,
                intent_changed,
                accepted_constraints_added: constraints_added,
                accepted_constraints_removed: constraints_removed,
                obligations_delta: sql_facts.obligations,
            },
            material_decisions: sql_facts.decisions,
            assumption_proof: AssumptionProofDelta {
                assumption_changes: gov_assumption_changes,
                proof_changes: sql_facts.proof_changes,
            },
            human_deps: deduped_human_deps,
            non_human: sql_facts.non_human,
            epistemic,
            tasks_outcome,
        })
    })?;

    // Reconcile snapshot consistency (concurrent mutation or reclaimed worktree)
    // into baseline completeness & unknowns so concurrent changes never masquerade
    // as a clean complete delta (#2054).
    let mut baseline = mid.baseline;
    let mut epistemic = mid.epistemic;
    if !snapshot.consistency.consistent {
        if baseline.completeness == HistoryCompleteness::Complete {
            baseline.completeness = HistoryCompleteness::Partial;
        }
        if baseline.resolution_status == BaselineResolutionStatus::Resolved {
            baseline.resolution_status = BaselineResolutionStatus::Partial;
        }
        baseline
            .completeness_reasons
            .push("concurrent_snapshot_inconsistency".to_string());
        epistemic.unknowns.push(SupervisoryStatement {
            code: "snapshot_inconsistent".to_string(),
            summary: format!(
                "Repository/datastore changed during read-only capture ({}); retry readback for a consistent view.",
                snapshot.consistency.inconsistent_reasons.join(", ")
            ),
            source_ref: format!("snapshot:{}", snapshot.snapshot_id),
            relation_basis: RelationBasis::Unknown,
            epistemic_class: EpistemicClass::Unknown,
        });
    }

    let autonomous_progress = build_autonomous_progress_report(
        &mid.human_deps,
        &mid.non_human,
        &mid.assumption_proof.proof_changes,
    );

    let (decisions_page, decisions_pagination) =
        paginate(&mid.material_decisions, query.offset, query.limit);
    let (human_deps_page, human_deps_pagination) =
        paginate(&mid.human_deps, query.offset, query.limit);

    let endpoint_semantics = build_endpoint_semantics(
        &snapshot,
        "observe.supervisory",
        "supervisory_reentry",
        query
            .task_id
            .as_deref()
            .or(snapshot.worktree.head_commit.as_deref())
            .unwrap_or("repository"),
        "decapod::core::observability_projections::supervisory",
        AuthorityEvidenceClass::RecordedObservation,
    );
    let total_items = decisions_pagination.total + human_deps_pagination.total;
    let returned_items = decisions_page.len() + human_deps_page.len();
    let has_more = decisions_pagination.has_more || human_deps_pagination.has_more;
    let mut coverage = build_bounded_coverage(
        &snapshot,
        "supervisory_reentry",
        returned_items,
        if is_cloud { None } else { Some(total_items) },
        if is_cloud {
            TotalsSemantics::Unknown
        } else {
            TotalsSemantics::Exact
        },
        has_more,
    );
    apply_remote_task_read_outcome(
        &mut coverage,
        &mid.tasks_outcome,
        &snapshot.repository.repo_id,
    );

    let mut projection = SupervisoryReentryProjection {
        schema_version: OBSERVE_SCHEMA_VERSION.to_string(),
        projection_schema_version: SUPERVISORY_SCHEMA_VERSION.to_string(),
        read_only: true,
        authoritative: false,
        endpoint_semantics,
        coverage,
        no_fabricated_causal_links: true,
        no_human_cli_instructions: true,
        snapshot,
        baseline,
        intent_constraint_delta: mid.intent_delta,
        material_decisions: decisions_page,
        material_decisions_pagination: decisions_pagination,
        assumption_proof_delta: mid.assumption_proof,
        actionable_human_dependencies: human_deps_page,
        actionable_human_dependencies_pagination: human_deps_pagination,
        non_human_work_summary: mid.non_human,
        autonomous_progress,
        epistemic_summary: epistemic,
        smallest_actionable_discrepancy: None,
    };
    projection.smallest_actionable_discrepancy = smallest_actionable_discrepancy(&projection);
    Ok(projection)
}

/// Classify a candidate dependency under the 2026-12-10 #2054/#2294/#1949 controlling
/// product correction: policy-transition requests, ordinary proof recovery, and agent
/// uncertainty remain autonomously resolvable (or rejected/invalid), NEVER mandatory
/// human approval ceremonies. Only genuine external prerequisites outside current
/// repository/session scope classify as `GenuineExternalPrerequisite`.
pub fn classify_candidate_as_autonomous_or_external(
    dep: &ActionableHumanDependency,
) -> AutonomousProgressClass {
    let combined = format!(
        "{} {} {} {}",
        dep.decision_question, dep.why_agent_cannot_settle, dep.required_authority, dep.scope
    )
    .to_ascii_lowercase();

    // 1. Explicitly filter internal approval ceremonies / ordinary engineering recovery
    //    back into autonomous or rejected kernel buckets.
    let internal_ceremony_markers = [
        "policy transition",
        "policy_transition",
        "ordinary proof recovery",
        "proof recovery",
        "agent uncertainty",
        "local reflection",
        "routine approval",
        "internal approval",
    ];
    if is_routine_kernel_admin_or_cli_noise(&combined)
        || internal_ceremony_markers
            .iter()
            .any(|m| combined.contains(m))
    {
        return if combined.contains("reject")
            || combined.contains("invalid")
            || combined.contains("tamper")
        {
            AutonomousProgressClass::RejectedOrInvalidOperation
        } else {
            AutonomousProgressClass::AutonomouslyResolvableWork
        };
    }

    // 2. Genuine external prerequisites strictly outside current in-scope session authority.
    let external_prereq_markers = [
        "external credential",
        "external access",
        "external_access",
        "oauth",
        "ruleset",
        "branch protection",
        "billing",
        "org_admin",
        "cross-repo",
        "cross_repo",
        "third-party",
        "hosted account",
        "outside current scope",
        "external authority",
    ];
    if external_prereq_markers.iter().any(|m| combined.contains(m)) {
        return AutonomousProgressClass::GenuineExternalPrerequisite;
    }

    // 3. Fallback by existing read-only dependency class.
    match dep.class {
        WorkDependencyClass::VerificationPending => {
            AutonomousProgressClass::IndependentProofPending
        }
        WorkDependencyClass::StaleOrFailedEvidence => {
            AutonomousProgressClass::RejectedOrInvalidOperation
        }
        WorkDependencyClass::EligibleCompletion => AutonomousProgressClass::VerifiedCompletion,
        WorkDependencyClass::AutonomousWorkInProgress
        | WorkDependencyClass::AutonomousRepairPossible
        | WorkDependencyClass::BlockedOnAdmittedWork => {
            AutonomousProgressClass::AutonomouslyResolvableWork
        }
        WorkDependencyClass::ExternalEffectUnknown => {
            AutonomousProgressClass::GenuineExternalPrerequisite
        }
        WorkDependencyClass::RequiredHumanDecision
        | WorkDependencyClass::PolicyRequiredHumanReview => {
            if dep.admissible_dependency {
                AutonomousProgressClass::GenuineExternalPrerequisite
            } else {
                AutonomousProgressClass::AutonomouslyResolvableWork
            }
        }
    }
}

/// Derive the five-way autonomous progress and genuine external blocker report (#2054).
pub fn build_autonomous_progress_report(
    human_deps: &[ActionableHumanDependency],
    non_human: &NonHumanWorkSummary,
    proof_changes: &[ProofApplicabilityDelta],
) -> AutonomousProgressReport {
    let mut autonomously_resolvable_count = non_human.autonomous_in_progress_count
        + non_human.autonomous_repair_possible_count
        + non_human.blocked_on_admitted_work_count;
    let mut independent_proof_pending_count = non_human.verification_pending_count;
    let mut rejected_or_invalid_operation_count = non_human.stale_or_failed_evidence_count
        + proof_changes
            .iter()
            .filter(|p| p.current_applicability == ProofApplicability::Failed)
            .count();
    let mut verified_completion_count = non_human.eligible_completion_count;
    let mut filtered_internal_approval_ceremony_count = non_human.suppressed_routine_admin_count;
    let mut external_prerequisites: Vec<ExternalPrerequisiteBlocker> = Vec::new();

    for dep in human_deps {
        match classify_candidate_as_autonomous_or_external(dep) {
            AutonomousProgressClass::AutonomouslyResolvableWork => {
                autonomously_resolvable_count += 1;
                filtered_internal_approval_ceremony_count += 1;
            }
            AutonomousProgressClass::IndependentProofPending => {
                independent_proof_pending_count += 1;
            }
            AutonomousProgressClass::RejectedOrInvalidOperation => {
                rejected_or_invalid_operation_count += 1;
                filtered_internal_approval_ceremony_count += 1;
            }
            AutonomousProgressClass::VerifiedCompletion => {
                verified_completion_count += 1;
            }
            AutonomousProgressClass::GenuineExternalPrerequisite => {
                external_prerequisites.push(ExternalPrerequisiteBlocker {
                    blocker_id: dep.dependency_id.clone(),
                    subject_id: dep.subject_id.clone(),
                    subject_revision: dep.subject_revision.clone(),
                    reason_code: "GENUINE_EXTERNAL_PREREQUISITE".to_string(),
                    required_external_scope: dep.required_authority.clone(),
                    why_outside_in_scope_session: dep.why_agent_cannot_settle.clone(),
                    evidence_refs: dep.evidence_refs.clone(),
                    is_internal_approval_ceremony: false,
                });
            }
        }
    }

    AutonomousProgressReport {
        no_mandatory_in_scope_human_approvals: true,
        autonomously_resolvable_count,
        independent_proof_pending_count,
        rejected_or_invalid_operation_count,
        genuine_external_prerequisite_count: external_prerequisites.len(),
        verified_completion_count,
        filtered_internal_approval_ceremony_count,
        external_prerequisites,
        optional_human_actions_available: vec![
            "optional_observation".to_string(),
            "cancellation".to_string(),
            "new_intent".to_string(),
        ],
    }
}

/// Return the single smallest actionable discrepancy plus its canonical source reference
/// from a read-only [`SupervisoryReentryProjection`] to drive bounded self-correction (#2494).
pub fn smallest_actionable_discrepancy(
    proj: &SupervisoryReentryProjection,
) -> Option<SupervisoryStatement> {
    // 1. Prioritize invalidated/failed/stale/unknown proof applicability deltas deterministically.
    let best_proof = proj
        .assumption_proof_delta
        .proof_changes
        .iter()
        .filter(|p| p.invalidated_or_stale)
        .min_by_key(|p| {
            let sev = match p.current_applicability {
                ProofApplicability::Failed => 0u8,
                ProofApplicability::Stale => 1u8,
                ProofApplicability::Unknown => 2u8,
                _ => 3u8,
            };
            (sev, p.subject_kind.clone(), p.subject_id.clone())
        });
    if let Some(p) = best_proof {
        return Some(SupervisoryStatement {
            code: format!("proof_discrepancy:{}", p.subject_kind),
            summary: format!("{} ({}): {}", p.subject_id, p.subject_kind, p.reason),
            source_ref: p.evidence_ref.clone(),
            relation_basis: if p.current_applicability == ProofApplicability::Unknown {
                RelationBasis::Unknown
            } else {
                RelationBasis::RecordedCausalOrContract
            },
            epistemic_class: if p.current_applicability == ProofApplicability::Unknown {
                EpistemicClass::Unknown
            } else {
                EpistemicClass::ObservedRecordedFact
            },
        });
    }

    // 2. Otherwise check superseded material decisions whose evidence is not currently proven.
    if let Some(dec) = proj
        .material_decisions
        .iter()
        .find(|d| d.superseded && d.evidence_applicability != ProofApplicability::Proven)
    {
        return Some(SupervisoryStatement {
            code: "decision_superseded_reassessment".to_string(),
            summary: format!(
                "Decision '{}' superseded by {:?}; dependent work requires reassessment.",
                dec.decision_id, dec.superseded_by
            ),
            source_ref: dec
                .source_refs
                .first()
                .cloned()
                .unwrap_or_else(|| format!("sqlite:decisions/{}", dec.decision_id)),
            relation_basis: dec.relation_basis,
            epistemic_class: dec.epistemic_class,
        });
    }

    // 3. Check unresolved active trajectory blockers recorded in governance.json (#2530).
    if let Some(blocker) = proj
        .epistemic_summary
        .observed_recorded_facts
        .iter()
        .find(|fact| fact.code == "trajectory_blocker")
    {
        return Some(blocker.clone());
    }

    // 4. Fallback to first recorded epistemic unknown.
    proj.epistemic_summary.unknowns.first().cloned()
}

pub fn render_supervisory_human(proj: &SupervisoryReentryProjection) -> String {
    let mut out = format!(
        "Decapod Supervisory Re-entry ({})\n  snapshot_id: {} (consistent={})\n  baseline: status={:?} completeness={:?} observation_baseline_only={}\n  decisions: {}/{} | assumptions: {} | proof_changes: {} | actionable_human_dependencies: {}/{}\n  non_human_work: autonomous={} blocked_work={} stale_proof={} suppressed_admin={}\n  autonomous_progress: resolvable={} proof_pending={} rejected_invalid={} external_prereqs={} verified={} filtered_ceremonies={}\n  epistemic: facts={} rationales={} consequences={} unknowns={}\n",
        proj.schema_version,
        proj.snapshot.snapshot_id,
        proj.snapshot.consistency.consistent,
        proj.baseline.resolution_status,
        proj.baseline.completeness,
        proj.baseline.is_observation_baseline_only,
        proj.material_decisions.len(),
        proj.material_decisions_pagination.total,
        proj.assumption_proof_delta.assumption_changes.len(),
        proj.assumption_proof_delta.proof_changes.len(),
        proj.actionable_human_dependencies.len(),
        proj.actionable_human_dependencies_pagination.total,
        proj.non_human_work_summary.autonomous_in_progress_count,
        proj.non_human_work_summary.blocked_on_admitted_work_count,
        proj.non_human_work_summary.stale_or_failed_evidence_count,
        proj.non_human_work_summary.suppressed_routine_admin_count,
        proj.autonomous_progress.autonomously_resolvable_count,
        proj.autonomous_progress.independent_proof_pending_count,
        proj.autonomous_progress.rejected_or_invalid_operation_count,
        proj.autonomous_progress.genuine_external_prerequisite_count,
        proj.autonomous_progress.verified_completion_count,
        proj.autonomous_progress
            .filtered_internal_approval_ceremony_count,
        proj.epistemic_summary.observed_recorded_facts.len(),
        proj.epistemic_summary.agent_declared_rationales.len(),
        proj.epistemic_summary
            .supported_potential_consequences
            .len(),
        proj.epistemic_summary.unknowns.len(),
    );
    if let Some(ref disc) = proj.smallest_actionable_discrepancy {
        out.push_str(&format!(
            "  smallest_actionable_discrepancy: [{}] {} ({})\n",
            disc.code, disc.summary, disc.source_ref
        ));
    }
    out
}

#[cfg(test)]
mod autonomous_progress_2054_tests {
    use super::*;

    fn sample_dep(
        id: &str,
        class: WorkDependencyClass,
        question: &str,
        why: &str,
        authority: &str,
    ) -> ActionableHumanDependency {
        ActionableHumanDependency {
            dependency_id: id.into(),
            class,
            subject_kind: "task".into(),
            subject_id: "feat_01test".into(),
            subject_revision: "rev-abc".into(),
            scope: "repo".into(),
            decision_question: question.into(),
            why_agent_cannot_settle: why.into(),
            options_and_consequences: vec![],
            required_authority: authority.into(),
            expires_at: None,
            freshness: "current".into(),
            permitted_continuation: "continue_other_tasks".into(),
            admissible_dependency: true,
            evidence_refs: vec![".decapod/governance.json".into()],
            epistemic_class: EpistemicClass::ObservedRecordedFact,
        }
    }

    #[test]
    fn filters_policy_transitions_proof_recovery_and_agent_uncertainty_without_approval_routing_2054()
     {
        let deps = vec![
            sample_dep(
                "dep-policy-tx",
                WorkDependencyClass::PolicyRequiredHumanReview,
                "Approve policy transition for repo config update",
                "Candidate requests policy transition",
                "maintainer",
            ),
            sample_dep(
                "dep-proof-rec",
                WorkDependencyClass::RequiredHumanDecision,
                "Should agent retry ordinary proof recovery after flaky test?",
                "Ordinary proof recovery failed once",
                "developer",
            ),
            sample_dep(
                "dep-uncertainty",
                WorkDependencyClass::RequiredHumanDecision,
                "Agent uncertainty on naming",
                "Resolve via local reflection",
                "developer",
            ),
            sample_dep(
                "dep-ext-oauth",
                WorkDependencyClass::RequiredHumanDecision,
                "Supply external credential for org OAuth app",
                "External access outside current scope requires org_admin OAuth token",
                "org_admin",
            ),
        ];
        let non_human = NonHumanWorkSummary {
            autonomous_in_progress_count: 2,
            verification_pending_count: 1,
            eligible_completion_count: 1,
            ..Default::default()
        };
        let proof_changes = vec![ProofApplicabilityDelta {
            subject_kind: "validation_receipt".into(),
            subject_id: "rcpt-1".into(),
            claim_id: None,
            previous_applicability: Some(ProofApplicability::Proven),
            current_applicability: ProofApplicability::Failed,
            invalidated_or_stale: true,
            reason: "validation_receipt_forged_or_tampered".into(),
            evidence_ref: ".decapod/governance.json#/sections/validation".into(),
            bound_commit: Some("deadbeef".into()),
            current_head: Some("cafebabe".into()),
        }];

        let report = build_autonomous_progress_report(&deps, &non_human, &proof_changes);
        assert!(report.no_mandatory_in_scope_human_approvals);
        // 3 internal approval ceremonies filtered back to autonomous work, never external blockers!
        assert_eq!(report.filtered_internal_approval_ceremony_count, 3);
        assert_eq!(report.autonomously_resolvable_count, 5);
        assert_eq!(report.independent_proof_pending_count, 1);
        assert_eq!(report.rejected_or_invalid_operation_count, 1);
        assert_eq!(report.verified_completion_count, 1);
        // Only the genuine external OAuth credential prerequisite surfaces!
        assert_eq!(report.genuine_external_prerequisite_count, 1);
        assert_eq!(report.external_prerequisites.len(), 1);
        assert_eq!(report.external_prerequisites[0].blocker_id, "dep-ext-oauth");
        assert!(!report.external_prerequisites[0].is_internal_approval_ceremony);
        assert!(
            report
                .optional_human_actions_available
                .contains(&"optional_observation".to_string())
        );
    }

    #[test]
    fn smallest_actionable_discrepancy_surfaces_failed_trajectory_check_and_blocker_2530() {
        use crate::core::trajectory::{
            TrajectoryCheck, TrajectoryCheckStatus, TrajectoryInit, fresh_trajectory,
        };
        use std::process::Command;

        let dir = tempfile::TempDir::new().expect("tempdir");
        let root = dir.path();
        for args in [
            vec!["init", "-b", "main"],
            vec!["config", "user.name", "Supervisory Unit Test"],
            vec!["config", "user.email", "supervisory@example.invalid"],
        ] {
            let status = Command::new("git")
                .args(&args)
                .current_dir(root)
                .status()
                .expect("git init/config");
            assert!(status.success(), "git {args:?} failed");
        }
        std::fs::create_dir_all(root.join(".decapod")).expect("mkdir .decapod");

        let write_and_commit = |checks: Vec<TrajectoryCheck>, blockers: Vec<String>, msg: &str| {
            let mut traj = fresh_trajectory(
                root,
                TrajectoryInit {
                    run_id: "run-2530".to_string(),
                    task_id: Some("bugs_01m9test2530".to_string()),
                    intent_id: Some("intent-2530".to_string()),
                    original_intent: "Surface failed trajectory checks".to_string(),
                    derived_intent: "Surface failed trajectory checks".to_string(),
                    active_boundaries: vec!["src/".to_string()],
                    repo_scope: vec!["src/".to_string()],
                    destination: None,
                    current_phase: None,
                    next_transitions: Vec::new(),
                    blockers,
                },
            )
            .expect("fresh_trajectory");
            traj.checks = checks;
            let mut doc = GovernanceDocument::default();
            doc.sections.insert(
                "trajectory".to_string(),
                serde_json::to_value(&traj).expect("serialize trajectory"),
            );
            std::fs::write(
                root.join(".decapod/governance.json"),
                serde_json::to_string_pretty(&doc).expect("serialize governance.json"),
            )
            .expect("write governance.json");
            for args in [
                vec!["add", ".decapod/governance.json"],
                vec!["commit", "-m", msg],
            ] {
                let status = Command::new("git")
                    .args(&args)
                    .current_dir(root)
                    .status()
                    .expect("git add/commit");
                assert!(status.success(), "git {args:?} failed");
            }
            String::from_utf8(
                Command::new("git")
                    .args(["rev-parse", "HEAD"])
                    .current_dir(root)
                    .output()
                    .expect("rev-parse HEAD")
                    .stdout,
            )
            .expect("utf8 head")
            .trim()
            .to_string()
        };

        // 1. Failed trajectory check with baseline_ref == HEAD surfaces immediately.
        let head1 = write_and_commit(
            vec![TrajectoryCheck {
                name: "lint_gate".to_string(),
                status: TrajectoryCheckStatus::Failed,
            }],
            Vec::new(),
            "chore: record failed trajectory check",
        );
        let proj_failed = project_supervisory_reentry(
            root,
            &SupervisoryReentryQuery {
                baseline_ref: Some(head1.clone()),
                ..Default::default()
            },
        )
        .expect("project_supervisory_reentry failed check");
        let disc = proj_failed
            .smallest_actionable_discrepancy
            .expect("failed trajectory check must surface when baseline_ref == HEAD");
        assert_eq!(disc.code, "proof_discrepancy:trajectory_check");
        assert_eq!(
            disc.source_ref,
            ".decapod/governance.json#/sections/trajectory/checks/lint_gate"
        );
        assert!(disc.summary.contains("lint_gate"));

        // 2. Scoped query for an unrelated task_id excludes the failed trajectory check.
        let proj_other_task = project_supervisory_reentry(
            root,
            &SupervisoryReentryQuery {
                baseline_ref: Some(head1),
                task_id: Some("bugs_other_task".to_string()),
                ..Default::default()
            },
        )
        .expect("project_supervisory_reentry unrelated task");
        assert!(
            proj_other_task.smallest_actionable_discrepancy.is_none(),
            "unrelated task_id should not inherit another task's failed check"
        );

        // 3. Passed checks + active trajectory blocker surfaces trajectory_blocker.
        let head2 = write_and_commit(
            vec![TrajectoryCheck {
                name: "lint_gate".to_string(),
                status: TrajectoryCheckStatus::Passed,
            }],
            vec!["missing schema migration".to_string()],
            "chore: record active trajectory blocker",
        );
        let proj_blocker = project_supervisory_reentry(
            root,
            &SupervisoryReentryQuery {
                baseline_ref: Some(head2),
                ..Default::default()
            },
        )
        .expect("project_supervisory_reentry blocker");
        let blocker_disc = proj_blocker
            .smallest_actionable_discrepancy
            .expect("active trajectory blocker must surface when baseline_ref == HEAD");
        assert_eq!(blocker_disc.code, "trajectory_blocker");
        assert!(blocker_disc.summary.contains("missing schema migration"));

        // 4. Passed checks + zero blockers clears smallest_actionable_discrepancy to None.
        let head3 = write_and_commit(
            vec![TrajectoryCheck {
                name: "lint_gate".to_string(),
                status: TrajectoryCheckStatus::Passed,
            }],
            Vec::new(),
            "chore: clear trajectory checks and blockers",
        );
        let proj_clean = project_supervisory_reentry(
            root,
            &SupervisoryReentryQuery {
                baseline_ref: Some(head3),
                ..Default::default()
            },
        )
        .expect("project_supervisory_reentry clean");
        assert!(
            proj_clean.smallest_actionable_discrepancy.is_none(),
            "clean passed checks and zero blockers must yield None, got: {:?}",
            proj_clean.smallest_actionable_discrepancy
        );
    }
}
