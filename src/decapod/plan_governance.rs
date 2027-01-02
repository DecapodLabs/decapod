use crate::core::db::OptionalExtension;
use crate::core::error;
use crate::core::validation_rules::{
    EvaluationPhase, RuleAuthority, RuleId, RuleRemediation, RuleSeverity, RuleVerdict,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const PLAN_SCHEMA_VERSION: &str = "1.1.0";
pub const PLAN_PATH: &str = crate::core::governance_document::GOVERNANCE_PATH;

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PlanState {
    Draft,
    Annotating,
    Approved,
    Executing,
    Done,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScopeConstraints {
    #[serde(default)]
    pub forbidden_paths: Vec<String>,
    pub file_touch_budget: Option<usize>,
}

/// Represents a gate that must be satisfied to enter or exit a phase
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Gate {
    /// Human-readable description of what this gate validates
    pub description: String,
    /// Required artifacts that must exist (file paths relative to project root)
    #[serde(default)]
    pub required_artifacts: Vec<String>,
    /// Validation checks that must pass
    #[serde(default)]
    pub validation_checks: Vec<String>,
    /// Whether this gate has been satisfied
    #[serde(default)]
    pub satisfied: bool,
    /// Timestamp when the gate was last satisfied
    #[serde(default)]
    pub satisfied_at: Option<String>,
}

/// A phase in a gated execution process
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Phase {
    /// Unique identifier for the phase
    pub id: String,
    /// Human-readable name of the phase
    pub name: String,
    /// Description of what this phase accomplishes
    pub description: String,
    /// Gates that must be satisfied to enter this phase
    #[serde(default)]
    pub entry_gates: Vec<Gate>,
    /// Gates that must be satisfied to exit this phase
    #[serde(default)]
    pub exit_gates: Vec<Gate>,
    /// Whether this phase has been entered
    #[serde(default)]
    pub entered: bool,
    /// Whether this phase has been completed (exited)
    #[serde(default)]
    pub completed: bool,
    /// Timestamp when the phase was entered
    #[serde(default)]
    pub entered_at: Option<String>,
    /// Timestamp when the phase was completed
    #[serde(default)]
    pub completed_at: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct GovernedPlan {
    pub schema_version: String,
    pub title: String,
    pub intent: String,
    pub state: PlanState,
    /// Accepted semantic revision of the selected-work policy, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_selected_work_revision: Option<String>,
    #[serde(default)]
    pub todo_ids: Vec<String>,
    #[serde(default)]
    pub proof_hooks: Vec<String>,
    #[serde(default)]
    pub unknowns: Vec<String>,
    #[serde(default)]
    pub human_questions: Vec<String>,
    #[serde(default)]
    pub stop_conditions: Vec<String>,
    #[serde(default)]
    pub unresolved_contradictions: Vec<String>,
    #[serde(default)]
    pub deferred_questions: Vec<String>,
    #[serde(default)]
    pub constraints: ScopeConstraints,
    /// Phases in the execution process
    #[serde(default)]
    pub phases: Vec<Phase>,
    pub updated_at: String,
    /// Agent-authored review evidence, never a claim of independent semantic proof.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spec_reviews: Vec<SpecReview>,
    /// Bounded continuation receipts; never plan acceptance or execution proof.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reflection: Option<crate::core::mentor::reflection::Journal>,
    /// Full lossless human outcome request retained alongside short title/intent (#1981).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_request: Option<String>,
    /// Accepted user clarifications combined with the governing request (#1981).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clarifications: Vec<String>,
    /// Outcome-implied ordinary professional responsibilities (#1981/#1982).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub derived_duties: Vec<crate::core::professional_defaults::DerivedProfessionalDuty>,
    /// Standing delivery endpoint resolved from accepted base policy + request (#1983).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_endpoint: Option<crate::core::professional_defaults::ResolvedDeliveryContract>,
    /// Current delivery progression status (#1983).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_phase: Option<crate::core::professional_defaults::DeliveryPhaseStatus>,
    /// Evidence-backed local vs structural defect dispositions attached to this plan (#2146).
    /// Never grants authority or replaces independent proof.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub defect_dispositions: Vec<crate::core::obligation_ledger::DefectDispositionRecord>,
    /// Human-sourced accepted outcome kept distinct from agent candidate interpretation (#2036).
    /// Terse requests fall back cleanly to `original_request` / `intent` without extra ceremony.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_user_outcome: Option<String>,
    /// Agent's candidate interpretation of how to fulfill the accepted outcome (#2036).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_interpretation: Option<String>,
    /// Predeclared, versioned acceptance criteria with admissible falsifiers and producer provenance (#2036).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub acceptance_criteria: Vec<AcceptanceCriterion>,
}

/// Authority class governing who established or revised an acceptance criterion (#2036).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CriterionAuthority {
    HumanAccepted,
    AcceptedBasePolicy,
    DerivedProfessionalDuty,
    AgentCandidate,
}

impl CriterionAuthority {
    /// Returns true if this authority is human/policy-bound and cannot be silently
    /// weakened by an unbacked agent-only rewrite.
    pub fn is_protected_external_authority(&self) -> bool {
        matches!(self, Self::HumanAccepted | Self::AcceptedBasePolicy)
    }
}

/// Provenance class of the evidence producer exercising a criterion (#2036).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceProducerClass {
    IndependentCiOrHarness,
    ExternalBehavioralCheck,
    IndependentReviewer,
    AuthorWrittenCheck,
    Unassigned,
}

/// Immutable history record of a discovery-driven criterion revision (#2036).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct CriterionRevision {
    pub version: u32,
    pub previous_statement: String,
    pub updated_statement: String,
    pub previous_falsifier: String,
    pub updated_falsifier: String,
    pub authority: CriterionAuthority,
    pub impact: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rationale: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorized_by: Option<String>,
    pub revised_at: String,
    /// Prior proof refs invalidated when this criterion changed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub invalidated_proof_refs: Vec<String>,
}

/// Versioned predeclared acceptance criterion bound to an admissible falsifier
/// and explicit evidence producer (#2036).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AcceptanceCriterion {
    pub criterion_id: String,
    pub version: u32,
    pub statement: String,
    pub admissible_falsifier: String,
    pub authority: CriterionAuthority,
    pub evidence_producer: EvidenceProducerClass,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub linked_duty_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared_at_revision: Option<String>,
    /// Proof refs tied to the exact current version (cleared on revision).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub current_proof_refs: Vec<String>,
    /// Criterion version that `current_proof_refs` actually established.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proven_version: Option<u32>,
    /// Preserved history of discovery-driven revisions and invalidated prior proofs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub revision_history: Vec<CriterionRevision>,
}

/// Input for predeclaring an acceptance criterion on a governed plan (#2036).
#[derive(Clone, Debug)]
pub struct DeclareAcceptanceCriterionInput {
    pub criterion_id: String,
    pub statement: String,
    pub admissible_falsifier: String,
    pub authority: CriterionAuthority,
    pub evidence_producer: EvidenceProducerClass,
    pub linked_duty_ids: Vec<String>,
    pub declared_at_revision: Option<String>,
    pub accepted_user_outcome: Option<String>,
    pub candidate_interpretation: Option<String>,
}

/// Input for a versioned discovery-driven criterion revision (#2036).
#[derive(Clone, Debug)]
pub struct ReviseAcceptanceCriterionInput {
    pub criterion_id: String,
    pub updated_statement: String,
    pub updated_falsifier: String,
    pub authority: CriterionAuthority,
    pub impact: String,
    pub rationale: Option<String>,
    pub authorized_by: Option<String>,
    pub evidence_producer: Option<EvidenceProducerClass>,
}

/// Input for recording executed proof against an exact acceptance criterion version (#2036).
#[derive(Clone, Debug)]
pub struct CriterionProofRecordInput {
    pub criterion_id: String,
    pub criterion_version: u32,
    pub proof_refs: Vec<String>,
    pub evidence_producer: Option<EvidenceProducerClass>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum SpecReviewDisposition {
    Updated,
    UnchangedWithReason,
    RequiresDecision,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SpecReview {
    pub path: String,
    pub spec_material_hash: String,
    pub reviewed_code_fingerprint: String,
    pub disposition: SpecReviewDisposition,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed_diff_fingerprint: Option<String>,
}

pub const PUBLICATION_REVIEW_SPECS: &[&str] = &[
    ".decapod/managed/specs/INTERFACES.md",
    ".decapod/managed/specs/ARCHITECTURE.md",
    ".decapod/managed/specs/SECURITY.md",
];

pub const OPERATIONAL_REVIEW_SPEC: &str = ".decapod/managed/specs/OPERATIONS.md";

pub const REVIEWABLE_LIVING_SPECS: &[&str] = &[
    ".decapod/managed/specs/INTERFACES.md",
    ".decapod/managed/specs/ARCHITECTURE.md",
    ".decapod/managed/specs/SECURITY.md",
    ".decapod/managed/specs/OPERATIONS.md",
];

/// Record the agent's review against bytes actually present in this workspace.
/// This is evidence of explicit review, not automatic semantic verification.
pub fn review_spec(
    project_root: &Path,
    path: &str,
    disposition: SpecReviewDisposition,
    reason: &str,
) -> Result<GovernedPlan, error::DecapodError> {
    crate::core::governance_document::with_lock(project_root, || {
        if !REVIEWABLE_LIVING_SPECS.contains(&path) || reason.trim().is_empty() {
            return Err(error::DecapodError::ValidationError(format!(
                "Review requires a canonical INTERFACES, ARCHITECTURE, SECURITY, or OPERATIONS spec path and a non-empty substantive reason. Accepted --path values: {}.",
                REVIEWABLE_LIVING_SPECS.join(", ")
            )));
        }
        if disposition == SpecReviewDisposition::UnchangedWithReason
            && !crate::core::project_specs::is_substantive_spec_review_reason(reason)
        {
            return Err(error::DecapodError::ValidationError("SPEC_REVIEW_REASON_INSUFFICIENT: unchanged-with-reason requires substantive review findings (not trivial or boilerplate text).".into()));
        }
        let mut plan = load_plan(project_root)?.ok_or_else(|| {
            error::DecapodError::ValidationError(
                "Initialize the governed plan before recording spec reviews.".into(),
            )
        })?;
        crate::core::project_specs::check_review_projections(project_root)?;
        let body =
            fs::read_to_string(project_root.join(path)).map_err(error::DecapodError::IoError)?;
        let hash = crate::core::project_specs::material_spec_body_hash(&body);
        let fingerprint = crate::core::project_specs::repo_signal_fingerprint(project_root)?;
        let reviewed_diff_fingerprint =
            crate::core::project_specs::current_workspace_diff_fingerprint(project_root)?;
        // A generic new review cannot silently turn an unresolved human decision
        // into an approval, even after a code change. Refresh a pending request
        // against current bytes, then resolve it through the deliberate command.
        if plan.spec_reviews.iter().any(|review| {
            review.path == path && review.disposition == SpecReviewDisposition::RequiresDecision
        }) && disposition != SpecReviewDisposition::RequiresDecision
        {
            return Err(error::DecapodError::ValidationError("SPEC_REVIEW_DECISION_REQUIRED: this contract still requires human judgment. Preserve the decision request; do not replace it with agent self-approval. After obtaining the human decision, use `decapod govern plan resolve-spec-review --path <path> --decision-ref <human decision reference> --reason <accepted rationale>`; ordinary review cannot grant approval.".into()));
        }
        let requires_decision = disposition == SpecReviewDisposition::RequiresDecision;
        plan.spec_reviews.retain(|review| review.path != path);
        plan.spec_reviews.push(SpecReview {
            path: path.to_string(),
            spec_material_hash: hash,
            reviewed_code_fingerprint: fingerprint,
            disposition,
            reason: reason.trim().to_string(),
            decision_ref: None,
            reviewed_diff_fingerprint,
        });
        plan.spec_reviews.sort_by(|a, b| a.path.cmp(&b.path));
        if requires_decision {
            invalidate_plan_acceptance(&mut plan);
        }
        plan.schema_version = PLAN_SCHEMA_VERSION.to_string();
        plan.updated_at = crate::core::time::now_epoch_z();
        save_plan(project_root, &plan)?;
        Ok(plan)
    })
}

/// Deliberate resolution under the same declared-human-approval authority as
/// `govern plan approve`. The reference is provenance, not authenticated identity.
pub fn resolve_spec_review(
    project_root: &Path,
    path: &str,
    decision_ref: &str,
    reason: &str,
) -> Result<GovernedPlan, error::DecapodError> {
    crate::core::governance_document::with_lock(project_root, || {
        if !REVIEWABLE_LIVING_SPECS.contains(&path)
            || decision_ref.trim().is_empty()
            || reason.trim().is_empty()
        {
            return Err(error::DecapodError::ValidationError("Explicit spec review resolution requires a canonical path, human decision reference, and accepted rationale.".into()));
        }
        let mut plan = load_plan(project_root)?
            .ok_or_else(|| error::DecapodError::ValidationError("Missing governed plan.".into()))?;
        let review = plan
            .spec_reviews
            .iter_mut()
            .find(|review| {
                review.path == path && review.disposition == SpecReviewDisposition::RequiresDecision
            })
            .ok_or_else(|| {
                error::DecapodError::ValidationError(
                    "No pending spec decision exists for this path.".into(),
                )
            })?;
        crate::core::project_specs::check_review_projections(project_root)?;
        let body =
            fs::read_to_string(project_root.join(path)).map_err(error::DecapodError::IoError)?;
        let current_diff_fp =
            crate::core::project_specs::current_workspace_diff_fingerprint(project_root)?;
        let diff_stale = match (
            review.reviewed_diff_fingerprint.as_deref(),
            current_diff_fp.as_deref(),
        ) {
            (Some(recorded), Some(current)) => recorded != current,
            (None, Some(_)) => true,
            _ => false,
        };
        if review.spec_material_hash != crate::core::project_specs::material_spec_body_hash(&body)
            || review.reviewed_code_fingerprint
                != crate::core::project_specs::repo_signal_fingerprint(project_root)?
            || diff_stale
        {
            return Err(error::DecapodError::ValidationError("STALE_SPEC_REVIEW: code/spec changed after the decision request; present current content to the human and record a new decision request first.".into()));
        }
        review.disposition = SpecReviewDisposition::UnchangedWithReason;
        review.reason = format!(
            "Decision request: {}\nAccepted rationale: {}",
            review.reason,
            reason.trim()
        );
        review.decision_ref = Some(decision_ref.trim().to_string());
        review.reviewed_diff_fingerprint = current_diff_fp;
        invalidate_plan_acceptance(&mut plan);
        plan.schema_version = PLAN_SCHEMA_VERSION.to_string();
        plan.updated_at = crate::core::time::now_epoch_z();
        save_plan(project_root, &plan)?;
        Ok(plan)
    })
}

#[derive(Clone, Debug, Default)]
pub struct PlanPatch {
    pub title: Option<String>,
    pub intent: Option<String>,
    pub state: Option<PlanState>,
    pub todo_ids: Option<Vec<String>>,
    pub proof_hooks: Option<Vec<String>>,
    pub unknowns: Option<Vec<String>>,
    pub human_questions: Option<Vec<String>>,
    pub stop_conditions: Option<Vec<String>>,
    pub unresolved_contradictions: Option<Vec<String>>,
    pub deferred_questions: Option<Vec<String>>,
    pub constraints: Option<ScopeConstraints>,
    pub phases: Option<Vec<Phase>>,
}

pub struct InitPlanInput {
    pub title: String,
    pub intent: String,
    pub todo_ids: Vec<String>,
    pub proof_hooks: Vec<String>,
    pub unknowns: Vec<String>,
    pub human_questions: Vec<String>,
    pub stop_conditions: Vec<String>,
    pub unresolved_contradictions: Vec<String>,
    pub deferred_questions: Vec<String>,
    pub constraints: ScopeConstraints,
    pub phases: Vec<Phase>,
}

pub struct ExecuteCheckInput<'a> {
    pub project_root: &'a Path,
    pub store_root: &'a Path,
    pub todo_id: Option<&'a str>,
}

#[allow(dead_code)]
pub fn plan_path(project_root: &Path) -> PathBuf {
    project_root.join(PLAN_PATH)
}

pub fn load_plan(project_root: &Path) -> Result<Option<GovernedPlan>, error::DecapodError> {
    crate::core::governance_document::read_section(project_root, "plan")?
        .map(|value| {
            serde_json::from_value(value).map_err(|e| {
                error::DecapodError::ValidationError(format!("Invalid governed plan: {e}"))
            })
        })
        .transpose()
}

pub fn save_plan(project_root: &Path, plan: &GovernedPlan) -> Result<(), error::DecapodError> {
    let value = serde_json::to_value(plan)
        .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?;
    crate::core::governance_document::write_section(project_root, "plan", &value)
}

pub fn init_plan(
    project_root: &Path,
    input: InitPlanInput,
) -> Result<GovernedPlan, error::DecapodError> {
    crate::core::governance_document::with_lock(project_root, || {
        // Reinitializing a plan must not erase a live or exhausted budget.
        let previous = load_plan(project_root)?;
        let spec_reviews = previous
            .as_ref()
            .into_iter()
            .flat_map(|plan| &plan.spec_reviews)
            .filter(|review| review.disposition == SpecReviewDisposition::RequiresDecision)
            .cloned()
            .collect();
        let reflection = previous.and_then(|plan| plan.reflection);
        let plan = GovernedPlan {
            schema_version: PLAN_SCHEMA_VERSION.to_string(),
            title: input.title,
            intent: input.intent,
            state: PlanState::Draft,
            accepted_selected_work_revision: None,
            todo_ids: input.todo_ids,
            proof_hooks: input.proof_hooks,
            unknowns: input.unknowns,
            human_questions: input.human_questions,
            stop_conditions: input.stop_conditions,
            unresolved_contradictions: input.unresolved_contradictions,
            deferred_questions: input.deferred_questions,
            constraints: input.constraints,
            phases: input.phases,
            spec_reviews,
            reflection,
            original_request: None,
            clarifications: Vec::new(),
            derived_duties: Vec::new(),
            delivery_endpoint: None,
            delivery_phase: None,
            defect_dispositions: Vec::new(),
            accepted_user_outcome: None,
            candidate_interpretation: None,
            acceptance_criteria: Vec::new(),
            updated_at: crate::core::time::now_epoch_z(),
        };
        save_plan(project_root, &plan)?;
        Ok(plan)
    })
}

pub fn patch_plan(
    project_root: &Path,
    patch: PlanPatch,
) -> Result<GovernedPlan, error::DecapodError> {
    crate::core::governance_document::with_lock(project_root, || {
        let mut plan = load_plan(project_root)?.ok_or_else(|| {
            marker_error(
                "NEEDS_PLAN_APPROVAL",
                "Plan artifact is missing. Run `decapod govern plan init` first.",
                None,
            )
        })?;

        let previous = plan.clone();
        if let Some(title) = patch.title {
            plan.title = title;
        }
        if let Some(intent) = patch.intent {
            plan.intent = intent;
        }
        if let Some(todo_ids) = patch.todo_ids {
            plan.todo_ids = todo_ids;
        }
        if let Some(proof_hooks) = patch.proof_hooks {
            plan.proof_hooks = proof_hooks;
        }
        if let Some(unknowns) = patch.unknowns {
            plan.unknowns = unknowns;
        }
        if let Some(human_questions) = patch.human_questions {
            plan.human_questions = human_questions;
        }
        if let Some(stop_conditions) = patch.stop_conditions {
            plan.stop_conditions = stop_conditions;
        }
        if let Some(unresolved_contradictions) = patch.unresolved_contradictions {
            plan.unresolved_contradictions = unresolved_contradictions;
        }
        if let Some(deferred_questions) = patch.deferred_questions {
            plan.deferred_questions = deferred_questions;
        }
        if let Some(constraints) = patch.constraints {
            plan.constraints = constraints;
        }
        if let Some(phases) = patch.phases {
            plan.phases = phases;
        }
        if plan != previous {
            if matches!(
                patch.state,
                Some(PlanState::Approved | PlanState::Executing | PlanState::Done)
            ) {
                return Err(marker_error(
                    "PLAN_CHANGED_REQUIRES_APPROVAL",
                    "Update the plan contract first, then explicitly approve the revised plan in a separate transition.",
                    None,
                ));
            }
            invalidate_plan_acceptance(&mut plan);
        }
        if patch.state == Some(PlanState::Approved) {
            let readiness =
                observe_instruction_readiness(project_root, &plan, EvaluationPhase::PreExecution)?;
            let revision = readiness
                .global_consistency
                .as_ref()
                .map(|model| model.source_revision.clone());
            ensure_instruction_report_ready(readiness, "NEEDS_HUMAN_INPUT")?;
            if plan.accepted_selected_work_revision != revision {
                invalidate_plan_acceptance(&mut plan);
            }
            plan.accepted_selected_work_revision = revision;
        }
        if let Some(state) = patch.state {
            plan.state = state;
        }
        if matches!(
            plan.state,
            PlanState::Approved | PlanState::Executing | PlanState::Done
        ) {
            ensure_instruction_ready_at(
                project_root,
                &plan,
                crate::core::validation_rules::EvaluationPhase::PreExecution,
                "NEEDS_HUMAN_INPUT",
            )?;
        }
        validate_plan_progress(&plan)?;
        plan.updated_at = crate::core::time::now_epoch_z();
        save_plan(project_root, &plan)?;
        Ok(plan)
    })
}

/// Contract edits cannot carry acceptance or measured phase progress from the
/// previous contract. This does not authenticate the later approval's author.
pub(crate) fn invalidate_plan_acceptance(plan: &mut GovernedPlan) {
    plan.state = PlanState::Draft;
    plan.accepted_selected_work_revision = None;
    for phase in &mut plan.phases {
        phase.entered = false;
        phase.completed = false;
        phase.entered_at = None;
        phase.completed_at = None;
        for gate in phase.entry_gates.iter_mut().chain(&mut phase.exit_gates) {
            gate.satisfied = false;
            gate.satisfied_at = None;
        }
    }
}

fn require_phase_acceptance(root: &Path, plan: &GovernedPlan) -> Result<(), error::DecapodError> {
    ensure_instruction_ready_at(
        root,
        plan,
        crate::core::validation_rules::EvaluationPhase::DuringExecution,
        "NEEDS_HUMAN_INPUT",
    )?;
    if !matches!(plan.state, PlanState::Approved | PlanState::Executing) {
        return Err(marker_error(
            "NEEDS_PLAN_APPROVAL",
            "Phase progress requires APPROVED or EXECUTING state. Review the current contract and run `decapod govern plan approve` before entering or completing a phase.",
            None,
        ));
    }
    Ok(())
}

pub fn add_phase(project_root: &Path, phase: Phase) -> Result<GovernedPlan, error::DecapodError> {
    crate::core::governance_document::with_lock(project_root, || {
        let mut plan = load_plan(project_root)?.ok_or_else(|| {
            marker_error(
                "NEEDS_PLAN_APPROVAL",
                "Plan artifact is missing. Run `decapod govern plan init` first.",
                None,
            )
        })?;
        if phase.id.trim().is_empty() || phase.name.trim().is_empty() {
            return Err(marker_error(
                "INVALID_PHASE_CONTRACT",
                "Phase id and name must not be empty",
                None,
            ));
        }
        if plan.phases.iter().any(|existing| existing.id == phase.id) {
            return Err(marker_error(
                "INVALID_PHASE_CONTRACT",
                &format!("Phase '{}' already exists", phase.id),
                None,
            ));
        }
        plan.phases.push(phase);
        invalidate_plan_acceptance(&mut plan);
        plan.updated_at = crate::core::time::now_epoch_z();
        save_plan(project_root, &plan)?;
        Ok(plan)
    })
}

pub fn update_phase(
    project_root: &Path,
    phase_id: &str,
    name: Option<String>,
    description: Option<String>,
) -> Result<GovernedPlan, error::DecapodError> {
    crate::core::governance_document::with_lock(project_root, || {
        let mut plan = load_plan(project_root)?.ok_or_else(|| {
            marker_error(
                "NEEDS_PLAN_APPROVAL",
                "Plan artifact is missing. Run `decapod govern plan init` first.",
                None,
            )
        })?;
        let previous = plan.clone();
        let phase = plan
            .phases
            .iter_mut()
            .find(|phase| phase.id == phase_id)
            .ok_or_else(|| {
                marker_error(
                    "PHASE_NOT_FOUND",
                    &format!("Phase with ID '{phase_id}' not found"),
                    None,
                )
            })?;
        if let Some(name) = name
            && !name.trim().is_empty()
        {
            phase.name = name;
        }
        if let Some(description) = description {
            phase.description = description;
        }
        if plan != previous {
            invalidate_plan_acceptance(&mut plan);
        }
        plan.updated_at = crate::core::time::now_epoch_z();
        save_plan(project_root, &plan)?;
        Ok(plan)
    })
}

pub fn add_gate(
    project_root: &Path,
    phase_id: &str,
    is_entry_gate: bool,
    gate: Gate,
) -> Result<GovernedPlan, error::DecapodError> {
    crate::core::governance_document::with_lock(project_root, || {
        let mut plan = load_plan(project_root)?.ok_or_else(|| {
            marker_error(
                "NEEDS_PLAN_APPROVAL",
                "Plan artifact is missing. Run `decapod govern plan init` first.",
                None,
            )
        })?;
        let phase = plan
            .phases
            .iter_mut()
            .find(|phase| phase.id == phase_id)
            .ok_or_else(|| {
                marker_error(
                    "PHASE_NOT_FOUND",
                    &format!("Phase with ID '{phase_id}' not found"),
                    None,
                )
            })?;
        if is_entry_gate {
            phase.entry_gates.push(gate);
        } else {
            phase.exit_gates.push(gate);
        }
        invalidate_plan_acceptance(&mut plan);
        plan.updated_at = crate::core::time::now_epoch_z();
        save_plan(project_root, &plan)?;
        Ok(plan)
    })
}

pub fn update_gate(
    project_root: &Path,
    phase_id: &str,
    is_entry_gate: bool,
    gate_index: usize,
    description: String,
) -> Result<GovernedPlan, error::DecapodError> {
    crate::core::governance_document::with_lock(project_root, || {
        let mut plan = load_plan(project_root)?.ok_or_else(|| {
            marker_error(
                "NEEDS_PLAN_APPROVAL",
                "Plan artifact is missing. Run `decapod govern plan init` first.",
                None,
            )
        })?;
        let previous = plan.clone();
        let phase = plan
            .phases
            .iter_mut()
            .find(|phase| phase.id == phase_id)
            .ok_or_else(|| {
                marker_error(
                    "PHASE_NOT_FOUND",
                    &format!("Phase with ID '{phase_id}' not found"),
                    None,
                )
            })?;
        let gates = if is_entry_gate {
            &mut phase.entry_gates
        } else {
            &mut phase.exit_gates
        };
        let gate = gates.get_mut(gate_index).ok_or_else(|| {
            marker_error(
                "INVALID_GATE_INDEX",
                &format!("Gate index {gate_index} is out of bounds"),
                None,
            )
        })?;
        gate.description = description;
        if plan != previous {
            invalidate_plan_acceptance(&mut plan);
        }
        plan.updated_at = crate::core::time::now_epoch_z();
        save_plan(project_root, &plan)?;
        Ok(plan)
    })
}

/// Reuse the same recorded instruction obligations at every governed boundary.
/// Preparation is allowed to collect open questions, never to approve them.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstructionBlocker {
    pub id: String,
    pub source: String,
    pub question: String,
    pub authority: crate::core::validation_rules::RuleAuthority,
}

/// Recorded plan readiness only. Neither the source digest nor an accepted plan
/// authenticates a human principal or proves unexpressed semantic requirements.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstructionReadiness {
    pub schema_version: String,
    pub rule_id: RuleId,
    pub authority: crate::core::validation_rules::RuleAuthority,
    pub severity: crate::core::validation_rules::RuleSeverity,
    pub phase: crate::core::validation_rules::EvaluationPhase,
    pub verdict: crate::core::validation_rules::RuleVerdict,
    pub source_revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instruction_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global_consistency: Option<crate::core::intent_reconcile::selected::ConstraintJudgment>,
    pub blockers: Vec<InstructionBlocker>,
    pub questions: Vec<String>,
    pub remediation: Option<RuleRemediation>,
}

pub fn instruction_readiness(plan: &GovernedPlan) -> InstructionReadiness {
    instruction_readiness_for_phase(plan, EvaluationPhase::PreExecution)
}

fn instruction_readiness_for_phase(
    plan: &GovernedPlan,
    phase: EvaluationPhase,
) -> InstructionReadiness {
    let mut blockers = Vec::new();
    let mut add = |field: &str, question: String| {
        let source = format!("{PLAN_PATH}#/sections/plan/{field}");
        let identity = json!([plan.todo_ids, source, question]);
        blockers.push(InstructionBlocker {
            id: format!("instruction:{:x}", Sha256::digest(identity.to_string())),
            source,
            question,
            authority: RuleAuthority::TaskConstraints,
        });
    };
    if plan.intent.trim().is_empty() {
        add(
            "intent",
            "What is the single-sentence intent for this change?".into(),
        );
    }
    for (index, question) in plan.human_questions.iter().enumerate() {
        add(&format!("human_questions/{index}"), question.clone());
    }
    for (index, unknown) in plan.unknowns.iter().enumerate() {
        add(
            &format!("unknowns/{index}"),
            format!("Resolve unknown before execution: {unknown}"),
        );
    }
    for (index, contradiction) in plan.unresolved_contradictions.iter().enumerate() {
        add(
            &format!("unresolved_contradictions/{index}"),
            format!("Resolve conflicting requests before execution: {contradiction}"),
        );
    }
    for (index, review) in plan.spec_reviews.iter().enumerate() {
        if review.disposition == SpecReviewDisposition::RequiresDecision {
            add(
                &format!("spec_reviews/{index}"),
                format!(
                    "Resolve pending human spec review for {}: {}",
                    review.path, review.reason
                ),
            );
        }
    }
    // Acceptance and measured progress do not alter instruction identity.
    // Content and task changes do, including pending review source changes.
    let source = json!({
        "intent": plan.intent, "todo_ids": plan.todo_ids,
        "unknowns": plan.unknowns, "human_questions": plan.human_questions,
        "unresolved_contradictions": plan.unresolved_contradictions,
        "spec_reviews": plan.spec_reviews,
    });
    let pending_spec_review = plan
        .spec_reviews
        .iter()
        .any(|r| r.disposition == SpecReviewDisposition::RequiresDecision);
    let human_required = !plan.human_questions.is_empty() || pending_spec_review;
    let remediation = (!blockers.is_empty())
        .then(|| instruction_remediation(&blockers, human_required, pending_spec_review));
    InstructionReadiness {
        schema_version: "1.1.0".into(),
        rule_id: RuleId::new("recorded_instruction_readiness"),
        authority: RuleAuthority::TaskConstraints,
        severity: RuleSeverity::Error,
        phase,
        verdict: if blockers.is_empty() {
            RuleVerdict::Pass
        } else {
            RuleVerdict::Fail
        },
        source_revision: format!("sha256:{:x}", Sha256::digest(source.to_string())),
        instruction_revision: None,
        global_consistency: None,
        questions: blockers
            .iter()
            .map(|blocker| blocker.question.clone())
            .collect(),
        blockers,
        remediation,
    }
}

fn instruction_remediation(
    blockers: &[InstructionBlocker],
    human_required: bool,
    pending_spec_review: bool,
) -> RuleRemediation {
    let mut required_steps = vec![
        "Consult the recorded governing sources and resolve their obligations through supported plan/review operations".into(),
    ];
    if pending_spec_review {
        required_steps.push("Obtain the required human spec decision, then record it with `decapod govern plan resolve-spec-review`; the decision reference records provenance, not authenticated identity".into());
    }
    required_steps
        .push("Separately reaccept the revised execution contract and rerun affected proof".into());
    RuleRemediation {
        error_code: "NEEDS_HUMAN_INPUT".into(),
        violation_description: "Recorded instructions have unresolved obligations".into(),
        expected_condition: "No current required instruction blocker".into(),
        observed_condition: format!("{} recorded blockers", blockers.len()),
        affected_paths: blockers.iter().map(|b| b.source.clone()).collect(),
        required_steps,
        autonomous_remediation_permitted: !human_required,
        human_authorization_required: human_required,
        evidence_for_revalidation: vec![
            "Current plan/review source revision and fresh applicable proof".into(),
        ],
        related_rules: vec![],
    }
}

pub(crate) fn unresolved_instruction_questions(plan: &GovernedPlan) -> Vec<String> {
    instruction_readiness(plan).questions
}

pub(crate) fn ensure_instruction_ready(
    plan: &GovernedPlan,
    phase: crate::core::validation_rules::EvaluationPhase,
    marker: &str,
) -> Result<(), error::DecapodError> {
    let readiness = instruction_readiness_for_phase(plan, phase);
    ensure_instruction_report_ready(readiness, marker)
}

pub fn instruction_lineage_for_plan(
    root: &Path,
    plan: &GovernedPlan,
) -> Result<Option<crate::core::custody::InstructionLineage>, error::DecapodError> {
    let Some(artifact) = crate::core::trajectory::load_trajectory_cookie(root)? else {
        return Ok(None);
    };
    if artifact
        .task_id
        .as_ref()
        .is_none_or(|task| !plan.todo_ids.contains(task))
    {
        return Ok(None);
    }
    artifact
        .intent_id
        .as_deref()
        .and_then(|id| artifact.custody.intents.get(id))
        .map(|record| {
            record
                .instruction_lineage()
                .map_err(|e| error::DecapodError::ValidationError(e.to_string()))
        })
        .transpose()
}

pub fn instruction_readiness_at(
    root: &Path,
    plan: &GovernedPlan,
    phase: EvaluationPhase,
) -> Result<InstructionReadiness, error::DecapodError> {
    let mut report = observe_instruction_readiness(root, plan, phase)?;
    let current = report
        .global_consistency
        .as_ref()
        .map(|model| model.source_revision.as_str());
    if report.blockers.is_empty()
        && matches!(
            plan.state,
            PlanState::Approved | PlanState::Executing | PlanState::Done
        )
        && plan.accepted_selected_work_revision.as_deref() != current
    {
        let source = format!("{PLAN_PATH}#/sections/plan/accepted_selected_work_revision");
        let question = "Approve the plan against the current accepted selected-work revision and rerun affected proof".to_string();
        report.blockers.push(InstructionBlocker {
            id: format!(
                "instruction:{:x}",
                Sha256::digest(json!([plan.todo_ids, source, current]).to_string())
            ),
            source,
            question: question.clone(),
            authority: RuleAuthority::ProjectOverride,
        });
        report.questions.push(question);
        report.verdict = RuleVerdict::Fail;
        let mut remediation = instruction_remediation(&report.blockers, false, false);
        remediation.error_code = "NEEDS_PLAN_APPROVAL".into();
        remediation.violation_description =
            "Plan approval is stale for the accepted selected-work policy".into();
        remediation.expected_condition =
            "Plan approval binds the current accepted selected-work revision".into();
        remediation.required_steps = vec![
            "Run `decapod govern plan approve` against the current accepted policy, then rerun affected proof".into(),
        ];
        report.remediation = Some(remediation);
    }
    Ok(report)
}

fn observe_instruction_readiness(
    root: &Path,
    plan: &GovernedPlan,
    phase: EvaluationPhase,
) -> Result<InstructionReadiness, error::DecapodError> {
    let mut report = instruction_readiness_for_phase(plan, phase);
    if let Some(lineage) = instruction_lineage_for_plan(root, plan)? {
        report.schema_version = "1.2.0".into();
        report.source_revision = format!(
            "sha256:{:x}",
            Sha256::digest(
                json!([report.source_revision, lineage.intent_id, lineage.revision]).to_string()
            )
        );
        report.instruction_revision = Some(lineage.revision);
    }
    use crate::core::{
        intent_reconcile::selected,
        validation_rules::{RuleAuthority, RuleVerdict},
    };
    let mut selected_blocker = None;
    match selected::cached_selection(root) {
        Ok(Some(selection)) => {
            let model = &selection.work;
            let revision = model.source_revision()?;
            let (verdict, conflicts, unsupported) = selected::consistency(model)?;
            let source = format!(
                "{}:.decapod/config.toml#/proof/selected_work",
                selection.source_commit
            );
            report.source_revision = format!(
                "sha256:{:x}",
                Sha256::digest(
                    json!([report.source_revision, selection.source_commit, revision]).to_string()
                )
            );
            if !selection.candidate_matches {
                selected_blocker = Some((source, "Preserve the exact accepted selected-work policy; a candidate rewrite is not acceptance".into(), false));
            } else if report.instruction_revision.as_deref()
                != Some(model.instruction_revision.as_str())
            {
                selected_blocker = Some((source, "Reconcile the selected recorded instruction revision with independently accepted roots before execution".into(), false));
            } else if verdict != RuleVerdict::Pass {
                selected_blocker = Some((
                    source,
                    format!(
                        "Resolve accepted global relations through an authority decision: conflicting={conflicts:?}, unsupported={unsupported:?}"
                    ),
                    true,
                ));
            }
            report.global_consistency = Some(selected::ConstraintJudgment {
                source_commit: selection.source_commit,
                source_revision: revision,
                instruction_revision: model.instruction_revision.clone(),
                source_authority: "cached_target_ref".into(),
                verdict,
                conflicting_relations: conflicts,
                unsupported_relations: unsupported,
            });
            report.schema_version = "1.3.0".into();
        }
        Ok(None) => {}
        Err(error) => {
            selected_blocker = Some((
                ".decapod/config.toml#/proof/selected_work".into(),
                error.to_string(),
                false,
            ))
        }
    }
    if let Some((source, question, requires_authority)) = selected_blocker {
        let id = format!(
            "instruction:{:x}",
            Sha256::digest(json!([plan.todo_ids, source, question]).to_string())
        );
        report.blockers.push(InstructionBlocker {
            id,
            source: source.clone(),
            question: question.clone(),
            authority: RuleAuthority::ProjectOverride,
        });
        report.questions.push(question);
        report.verdict = RuleVerdict::Fail;
        let remediation = report
            .remediation
            .get_or_insert_with(|| instruction_remediation(&[], false, false));
        remediation.affected_paths.push(source);
        remediation.observed_condition = format!("{} recorded blockers", report.blockers.len());
        remediation.human_authorization_required |= requires_authority;
        remediation.autonomous_remediation_permitted = !remediation.human_authorization_required;
        remediation.required_steps.push("Repair the source binding through supported operations. Genuine policy conflicts require the existing authority path; then separately reaccept the plan and obtain fresh proof".into());
    }
    Ok(report)
}

pub(crate) fn ensure_instruction_ready_at(
    root: &Path,
    plan: &GovernedPlan,
    phase: crate::core::validation_rules::EvaluationPhase,
    marker: &str,
) -> Result<(), error::DecapodError> {
    ensure_instruction_report_ready(instruction_readiness_at(root, plan, phase)?, marker)
}

fn ensure_instruction_report_ready(
    readiness: InstructionReadiness,
    marker: &str,
) -> Result<(), error::DecapodError> {
    if readiness.blockers.is_empty() {
        return Ok(());
    }
    let stale_approval = readiness
        .remediation
        .as_ref()
        .is_some_and(|remediation| remediation.error_code == "NEEDS_PLAN_APPROVAL");
    let (marker, message) = if stale_approval {
        (
            "NEEDS_PLAN_APPROVAL",
            "Plan approval is stale for the accepted selected-work policy.",
        )
    } else if marker == "NEEDS_HUMAN_INPUT" {
        (marker, "Recorded instructions require resolution.")
    } else {
        (
            marker,
            "NEEDS_HUMAN_INPUT: recorded instructions require resolution.",
        )
    };
    Err(marker_error(
        marker,
        message,
        Some(json!({ "questions": readiness.questions, "instruction_readiness": readiness })),
    ))
}

pub(crate) fn has_unresolved_intent_requirements(plan: &GovernedPlan) -> bool {
    !unresolved_instruction_questions(plan).is_empty()
}

pub fn ensure_execute_ready(
    input: ExecuteCheckInput<'_>,
) -> Result<GovernedPlan, error::DecapodError> {
    let plan = load_plan(input.project_root)?.ok_or_else(|| {
        marker_error(
            "NEEDS_PLAN_APPROVAL",
            "Execution blocked: missing governed plan artifact.",
            None,
        )
    })?;

    ensure_instruction_ready_at(
        input.project_root,
        &plan,
        crate::core::validation_rules::EvaluationPhase::DuringExecution,
        "NEEDS_HUMAN_INPUT",
    )?;

    if !matches!(
        plan.state,
        PlanState::Approved | PlanState::Executing | PlanState::Done
    ) {
        return Err(marker_error(
            "NEEDS_PLAN_APPROVAL",
            "Execution blocked: plan state must be APPROVED.",
            Some(json!({ "current_state": format!("{:?}", plan.state).to_uppercase() })),
        ));
    }

    let candidate_todo_ids = if let Some(todo_id) = input.todo_id {
        vec![todo_id.to_string()]
    } else {
        plan.todo_ids.clone()
    };

    if candidate_todo_ids.is_empty() {
        return Err(marker_error(
            "NEEDS_HUMAN_INPUT",
            "Execution blocked: no TODO selected for execution scope.",
            Some(json!({
                "questions": ["Which TODO ID should this execution run against?"]
            })),
        ));
    }

    let mut found = false;
    if crate::core::broker::DbBroker::new(input.store_root).is_cloud()
        || crate::core::cloud_workspace::is_cloud_project(input.project_root)
    {
        if crate::core::cloud_workspace::is_container_relay_active() {
            let relay = crate::core::cloud_workspace::RelayProofControlTransport::from_env()?;
            found = candidate_todo_ids.iter().any(|id| id == relay.task_id());
        } else {
            let main_root = crate::core::workspace::get_main_repo_root(input.project_root)
                .unwrap_or_else(|_| input.project_root.to_path_buf());
            let config_root = crate::core::cloud_workspace::resolve_cloud_config_root(
                &main_root,
                input.project_root,
            );
            let identity = crate::core::repo_identity::resolve_repository_identity(config_root)
                .or_else(|_| crate::core::repo_identity::resolve_repository_identity(&main_root))?;
            for todo_id in &candidate_todo_ids {
                if crate::core::cloud_workspace::fetch_hosted_task_blocking(
                    config_root,
                    &identity,
                    todo_id,
                )?
                .is_some()
                {
                    found = true;
                    break;
                }
            }
        }
    } else if crate::core::state_runtime::is_state_store_root(input.store_root)
        || crate::core::state_runtime::is_state_project(input.project_root)
    {
        for todo_id in &candidate_todo_ids {
            if crate::core::todo::get_task(input.store_root, todo_id)?.is_some() {
                found = true;
                break;
            }
        }
    } else {
        let db_path = crate::core::todo::todo_db_path(input.store_root);
        if db_path.exists() {
            let probe = crate::core::db::with_local_readonly_bounded(
                &db_path,
                crate::core::db::DEFAULT_LOCAL_READ_CONTENTION_TIMEOUT,
                "govern.plan.check-execute",
                "Retry `decapod govern plan check-execute --todo-id <id> --format json` or inspect `decapod todo work-claim --id <id> --format json` once concurrent Local datastore transactions finish.",
                |conn| {
                    for todo_id in &candidate_todo_ids {
                        let exists: Option<i64> = conn
                            .query_row(
                                "SELECT 1 FROM tasks WHERE id = ?1 LIMIT 1",
                                crate::core::db::params![todo_id],
                                |row| row.get(0),
                            )
                            .optional()
                            .map_err(error::DecapodError::StorageError)?;
                        if exists.is_some() {
                            return Ok(true);
                        }
                    }
                    Ok(false)
                },
            );
            match probe {
                Ok(present) => found = present,
                Err(err) if crate::core::db::is_local_store_read_contention(&err) => {
                    return Err(marker_error(
                        crate::core::db::LOCAL_READ_CONTENTION_CODE,
                        "Execution readiness check could not read the Local datastore within its deadline due to concurrent SQLite lock contention. No governed write was admitted.",
                        Some(json!({
                            "kind": "local_store_contention",
                            "operation": "govern.plan.check-execute",
                            "todo_ids": candidate_todo_ids,
                            "retryable": true,
                            "detail": err.to_string(),
                            "safe_readback": "decapod todo work-claim --id <id> --format json",
                            "safe_retry": "decapod govern plan check-execute --todo-id <id> --format json",
                        })),
                    ));
                }
                Err(err) => return Err(err),
            }
        }
    }
    if !found {
        // A task lookup cannot determine whether the agent still holds the
        // user's request. Keep the coordination gate closed, but do not turn
        // an absent local projection into an intent clarification request.
        return Err(marker_error(
            "TODO_PROJECTION_MISSING",
            "Execution coordination blocked: referenced TODO is absent from the selected store. Agent-held request context is not invalidated.",
            Some(json!({
                "kind": "coordination_projection_missing",
                "todo_ids": candidate_todo_ids,
                "project_root": input.project_root,
                "store_root": input.store_root,
                "intent_check": "passed",
                "execution_ready": false,
                "ownership": "not_established_by_absence",
                "recovery": [
                    "Preserve the prompt, plan, scope, proof expectations, and this diagnostic in trajectory evidence; do not request redundant intent clarification.",
                    "Inspect `decapod todo get --id <id>`, `decapod todo claim-status --id <id>`, and `decapod workspace status` in the intended control plane; verify ownership and collision state.",
                    "Recover the correct governed workspace/store or its supported container snapshot, then rerun `decapod govern plan check-execute --todo-id <id>` in the execution workspace.",
                    "Do not fabricate a replacement todo, copy database files by hand, or bypass a gate. If coordination cannot be recovered, report that blocker separately from any actual intent ambiguity."
                ]
            })),
        ));
    }

    validate_plan_progress(&plan)?;
    if let Some(active) = plan
        .phases
        .iter()
        .find(|phase| phase.entered && !phase.completed)
    {
        let (entry_ok, entry_failures) = check_phase_entry_gates(input.project_root, &active.id)?;
        if !entry_ok {
            return Err(marker_error(
                "PHASE_GATE_NOT_SATISFIED",
                &format!(
                    "Entry gate not satisfied for phase '{}': {}",
                    active.name,
                    entry_failures.join("; ")
                ),
                Some(json!({ "phase": active.id, "failures": entry_failures })),
            ));
        }
    } else if plan.phases.iter().any(|phase| !phase.completed) {
        return Err(marker_error(
            "PHASE_REQUIRED",
            "Execution is blocked until the next declared phase is entered.",
            Some(
                json!({ "next_phase": plan.phases.iter().find(|phase| !phase.completed).map(|phase| phase.id.clone()) }),
            ),
        ));
    }

    enforce_scope_constraints(input.project_root, &plan.constraints)?;
    crate::core::mentor::reflection::check_execute(
        input.project_root,
        input.store_root,
        &plan,
        input.todo_id,
    )?;

    Ok(plan)
}

/// Structural progress must agree with the current contract even when a caller
/// loads old state. Shared by explicit transitions, execution and publication.
pub fn validate_plan_progress(plan: &GovernedPlan) -> Result<(), error::DecapodError> {
    validate_plan_progress_at(
        plan,
        crate::core::validation_rules::EvaluationPhase::PreExecution,
    )
}

pub(crate) fn validate_plan_progress_at(
    plan: &GovernedPlan,
    phase: crate::core::validation_rules::EvaluationPhase,
) -> Result<(), error::DecapodError> {
    validate_phase_contract(&plan.phases)?;
    if matches!(
        plan.state,
        PlanState::Approved | PlanState::Executing | PlanState::Done
    ) && has_unresolved_intent_requirements(plan)
    {
        ensure_instruction_ready(plan, phase, "NEEDS_HUMAN_INPUT")?;
    }
    if plan.state == PlanState::Done && plan.phases.iter().any(|phase| !phase.completed) {
        return Err(marker_error(
            "PHASES_INCOMPLETE",
            "Plan cannot reach DONE until every declared phase is completed.",
            None,
        ));
    }
    if plan.phases.iter().any(|phase| {
        phase.completed
            && phase
                .entry_gates
                .iter()
                .chain(&phase.exit_gates)
                .any(|gate| !gate.satisfied)
    }) {
        return Err(marker_error(
            "PHASE_GATE_NOT_SATISFIED",
            "Completed phases must satisfy every gate in the current contract; revise the contract and replay its phase progress.",
            None,
        ));
    }
    if plan.state == PlanState::Done
        && plan
            .defect_dispositions
            .iter()
            .any(crate::core::obligation_ledger::DefectDispositionRecord::is_open_blocking)
    {
        return Err(marker_error(
            "OPEN_BOUNDARY_DEFECT_UNRECONCILED",
            "Plan cannot reach DONE while an open blocking local or structural defect disposition remains unreconciled.",
            None,
        ));
    }
    validate_duty_coverage_if_applicable(None, plan)?;
    validate_acceptance_criteria_if_applicable(plan)?;
    Ok(())
}

pub(crate) fn validate_plan_progress_at_root(
    root: &Path,
    plan: &GovernedPlan,
    phase: crate::core::validation_rules::EvaluationPhase,
) -> Result<(), error::DecapodError> {
    ensure_instruction_ready_at(root, plan, phase.clone(), "NEEDS_HUMAN_INPUT")?;
    validate_phase_contract(&plan.phases)?;
    if matches!(
        plan.state,
        PlanState::Approved | PlanState::Executing | PlanState::Done
    ) && has_unresolved_intent_requirements(plan)
    {
        ensure_instruction_ready(plan, phase, "NEEDS_HUMAN_INPUT")?;
    }
    if plan.state == PlanState::Done && plan.phases.iter().any(|phase| !phase.completed) {
        return Err(marker_error(
            "PHASES_INCOMPLETE",
            "Plan cannot reach DONE until every declared phase is completed.",
            None,
        ));
    }
    if plan.phases.iter().any(|phase| {
        phase.completed
            && phase
                .entry_gates
                .iter()
                .chain(&phase.exit_gates)
                .any(|gate| !gate.satisfied)
    }) {
        return Err(marker_error(
            "PHASE_GATE_NOT_SATISFIED",
            "Completed phases must satisfy every gate in the current contract; revise the contract and replay its phase progress.",
            None,
        ));
    }
    if plan.state == PlanState::Done
        && plan
            .defect_dispositions
            .iter()
            .any(crate::core::obligation_ledger::DefectDispositionRecord::is_open_blocking)
    {
        return Err(marker_error(
            "OPEN_BOUNDARY_DEFECT_UNRECONCILED",
            "Plan cannot reach DONE while an open blocking local or structural defect disposition remains unreconciled.",
            None,
        ));
    }
    validate_duty_coverage_if_applicable(Some(root), plan)?;
    validate_acceptance_criteria_if_applicable(plan)?;
    Ok(())
}

/// Enforce predeclared acceptance criteria accountability before completion (#2036).
/// Terse plans with no declared `acceptance_criteria` pass without extra ceremony;
/// once criteria are declared, every criterion must have fresh proof for its exact
/// current version and must never reuse proof invalidated by a criterion revision.
pub(crate) fn validate_acceptance_criteria_if_applicable(
    plan: &GovernedPlan,
) -> Result<(), error::DecapodError> {
    if plan.acceptance_criteria.is_empty() {
        return Ok(());
    }
    let mut seen_ids = std::collections::BTreeSet::new();
    for criterion in &plan.acceptance_criteria {
        if criterion.criterion_id.trim().is_empty()
            || criterion.statement.trim().is_empty()
            || criterion.admissible_falsifier.trim().is_empty()
            || criterion.version == 0
        {
            return Err(marker_error(
                "INVALID_ACCEPTANCE_CRITERION",
                "Acceptance criteria require non-empty id, statement, admissible_falsifier, and version >= 1.",
                None,
            ));
        }
        if !seen_ids.insert(criterion.criterion_id.as_str()) {
            return Err(marker_error(
                "DUPLICATE_ACCEPTANCE_CRITERION",
                &format!(
                    "Duplicate acceptance criterion id '{}'",
                    criterion.criterion_id
                ),
                None,
            ));
        }
        let invalidated: std::collections::BTreeSet<&str> = criterion
            .revision_history
            .iter()
            .flat_map(|rev| rev.invalidated_proof_refs.iter().map(String::as_str))
            .collect();
        if criterion
            .current_proof_refs
            .iter()
            .any(|r| r.trim().is_empty() || invalidated.contains(r.as_str()))
        {
            return Err(marker_error(
                "STALE_POST_REVISION_PROOF",
                &format!(
                    "Criterion '{}' reuses proof invalidated by a criterion revision; execute fresh proof on version {}.",
                    criterion.criterion_id, criterion.version
                ),
                None,
            ));
        }
        if plan.state == PlanState::Done
            && (criterion.proven_version != Some(criterion.version)
                || criterion.current_proof_refs.is_empty())
        {
            return Err(marker_error(
                "UNPROVEN_ACCEPTANCE_CRITERION",
                &format!(
                    "Plan cannot reach DONE while acceptance criterion '{}' (v{}) lacks fresh proof for its current version.",
                    criterion.criterion_id, criterion.version
                ),
                None,
            ));
        }
    }
    Ok(())
}

fn validate_phase_contract(phases: &[Phase]) -> Result<(), error::DecapodError> {
    let mut ids = std::collections::BTreeSet::new();
    let mut active_phases = Vec::new();
    for (idx, phase) in phases.iter().enumerate() {
        if phase.id.trim().is_empty() || phase.name.trim().is_empty() {
            return Err(marker_error(
                "INVALID_PHASE_CONTRACT",
                "Phase id and name must not be empty",
                None,
            ));
        }
        if !ids.insert(&phase.id) {
            return Err(marker_error(
                "INVALID_PHASE_CONTRACT",
                &format!("Duplicate phase id '{}'", phase.id),
                None,
            ));
        }
        if phase.completed && !phase.entered {
            return Err(marker_error(
                "INVALID_PHASE_CONTRACT",
                &format!("Phase '{}' is completed but was never entered", phase.id),
                None,
            ));
        }
        if phase.entered && !phase.completed {
            active_phases.push(phase.id.as_str());
        }
        if phase.entered && phases[..idx].iter().any(|prev| !prev.completed) {
            return Err(marker_error(
                "PHASE_LIFECYCLE_CONTRADICTION",
                &format!(
                    "Phase '{}' is entered while an earlier declared phase is incomplete; revise the plan contract and replay phases in order.",
                    phase.id
                ),
                None,
            ));
        }
        if phase.entered && phase.entry_gates.iter().any(|gate| !gate.satisfied) {
            return Err(marker_error(
                "PHASE_GATE_NOT_SATISFIED",
                &format!(
                    "Entered phase '{}' has unsatisfied entry gates; revise the contract and satisfy entry gates before entering.",
                    phase.id
                ),
                None,
            ));
        }
    }
    if active_phases.len() > 1 {
        return Err(marker_error(
            "PHASE_LIFECYCLE_CONTRADICTION",
            &format!(
                "Multiple phases ({:?}) are simultaneously active; revise the plan contract to restore single-phase execution.",
                active_phases
            ),
            None,
        ));
    }
    Ok(())
}

pub fn enter_phase(
    project_root: &Path,
    phase_id: &str,
) -> Result<GovernedPlan, error::DecapodError> {
    crate::core::governance_document::with_lock(project_root, || {
        let mut plan = load_plan(project_root)?.ok_or_else(|| {
            marker_error(
                "NEEDS_PLAN_APPROVAL",
                "Plan asset is missing. Run `decapod govern plan init` first.",
                None,
            )
        })?;

        require_phase_acceptance(project_root, &plan)?;

        // Find the phase
        let phase_index = plan
            .phases
            .iter()
            .position(|p| p.id == phase_id)
            .ok_or_else(|| {
                marker_error(
                    "PHASE_NOT_FOUND",
                    &format!("Phase with ID '{}' not found", phase_id),
                    None,
                )
            })?;

        validate_phase_contract(&plan.phases)?;

        // Check ordering and exclusive activation.
        if plan.phases[..phase_index]
            .iter()
            .any(|phase| !phase.completed)
        {
            return Err(marker_error(
                "INVALID_PHASE_TRANSITION",
                "Phases must be entered and completed in declaration order.",
                Some(json!({ "phase": phase_id })),
            ));
        }
        if plan
            .phases
            .iter()
            .enumerate()
            .any(|(index, phase)| index != phase_index && phase.entered && !phase.completed)
        {
            return Err(marker_error(
                "PHASE_LOCKED",
                "Another phase is already active; complete it before entering the next phase.",
                None,
            ));
        }

        let phase = &mut plan.phases[phase_index];

        // Check if already entered
        if phase.entered {
            return Err(marker_error(
                "PHASE_ALREADY_ENTERED",
                &format!("Phase '{}' has already been entered", phase.name),
                None,
            ));
        }

        // Check all entry gates
        for gate in &phase.entry_gates {
            if !gate.satisfied {
                return Err(marker_error(
                    "PHASE_ENTRY_GATE_NOT_SATISFIED",
                    &format!(
                        "Entry gate not satisfied for phase '{}': {}",
                        phase.name, gate.description
                    ),
                    Some(json!({ "phase": phase.name, "gate_description": gate.description })),
                ));
            }
        }

        // Mark phase as entered
        phase.entered = true;
        phase.entered_at = Some(crate::core::time::now_epoch_z());
        plan.updated_at = crate::core::time::now_epoch_z();
        if plan.state == PlanState::Approved {
            plan.state = PlanState::Executing;
        }
        save_plan(project_root, &plan)?;
        Ok(plan)
    })
}

pub fn complete_phase(
    project_root: &Path,
    phase_id: &str,
) -> Result<GovernedPlan, error::DecapodError> {
    crate::core::governance_document::with_lock(project_root, || {
        let mut plan = load_plan(project_root)?.ok_or_else(|| {
            marker_error(
                "NEEDS_PLAN_APPROVAL",
                "Plan asset is missing. Run `decapod govern plan init` first.",
                None,
            )
        })?;

        require_phase_acceptance(project_root, &plan)?;

        // Find the phase
        let phase_index = plan
            .phases
            .iter()
            .position(|p| p.id == phase_id)
            .ok_or_else(|| {
                marker_error(
                    "PHASE_NOT_FOUND",
                    &format!("Phase with ID '{}' not found", phase_id),
                    None,
                )
            })?;

        validate_phase_contract(&plan.phases)?;

        let phase = &mut plan.phases[phase_index];

        // Check if phase has been entered
        if !phase.entered {
            return Err(marker_error(
                "PHASE_NOT_ENTERED",
                &format!("Phase '{}' has not been entered yet", phase.name),
                None,
            ));
        }

        if !phase.entry_gates.iter().all(|gate| gate.satisfied) {
            return Err(marker_error(
                "PHASE_GATE_NOT_SATISFIED",
                "All entry gates must be satisfied before phase completion.",
                None,
            ));
        }

        // Check if already completed
        if phase.completed {
            return Err(marker_error(
                "PHASE_ALREADY_COMPLETED",
                &format!("Phase '{}' has already been completed", phase.name),
                None,
            ));
        }

        // Check all exit gates
        for gate in &phase.exit_gates {
            if !gate.satisfied {
                return Err(marker_error(
                    "PHASE_EXIT_GATE_NOT_SATISFIED",
                    &format!(
                        "Exit gate not satisfied for phase '{}': {}",
                        phase.name, gate.description
                    ),
                    Some(json!({ "phase": phase.name, "gate_description": gate.description })),
                ));
            }
        }

        // Mark phase as completed
        phase.completed = true;
        phase.completed_at = Some(crate::core::time::now_epoch_z());
        plan.updated_at = crate::core::time::now_epoch_z();
        if plan.phases.iter().all(|candidate| candidate.completed) {
            plan.state = PlanState::Done;
        }
        validate_plan_progress_at_root(
            project_root,
            &plan,
            crate::core::validation_rules::EvaluationPhase::DuringExecution,
        )?;
        save_plan(project_root, &plan)?;
        Ok(plan)
    })
}

pub fn satisfy_gate(
    project_root: &Path,
    phase_id: &str,
    gate_type: &str, // "entry" or "exit"
    gate_index: usize,
) -> Result<GovernedPlan, error::DecapodError> {
    crate::core::governance_document::with_lock(project_root, || {
        let mut plan = load_plan(project_root)?.ok_or_else(|| {
            marker_error(
                "NEEDS_PLAN_APPROVAL",
                "Plan asset is missing. Run `decapod govern plan init` first.",
                None,
            )
        })?;

        // Find the phase
        let phase_index = plan
            .phases
            .iter()
            .position(|p| p.id == phase_id)
            .ok_or_else(|| {
                marker_error(
                    "PHASE_NOT_FOUND",
                    &format!("Phase with ID '{}' not found", phase_id),
                    None,
                )
            })?;

        let phase = &mut plan.phases[phase_index];

        // Get the appropriate gate
        let gate = match gate_type {
            "entry" => {
                if gate_index >= phase.entry_gates.len() {
                    return Err(marker_error(
                        "INVALID_GATE_INDEX",
                        &format!(
                            "Entry gate index {} is out of bounds for phase '{}' (has {} gates)",
                            gate_index,
                            phase.name,
                            phase.entry_gates.len()
                        ),
                        None,
                    ));
                }
                &mut phase.entry_gates[gate_index]
            }
            "exit" => {
                if gate_index >= phase.exit_gates.len() {
                    return Err(marker_error(
                        "INVALID_GATE_INDEX",
                        &format!(
                            "Exit gate index {} is out of bounds for phase '{}' (has {} gates)",
                            gate_index,
                            phase.name,
                            phase.exit_gates.len()
                        ),
                        None,
                    ));
                }
                &mut phase.exit_gates[gate_index]
            }
            _ => {
                return Err(marker_error(
                    "INVALID_GATE_TYPE",
                    "Gate type must be 'entry' or 'exit'",
                    None,
                ));
            }
        };

        // Mark gate as satisfied
        gate.satisfied = true;
        gate.satisfied_at = Some(crate::core::time::now_epoch_z());
        plan.updated_at = crate::core::time::now_epoch_z();
        save_plan(project_root, &plan)?;
        Ok(plan)
    })
}

fn verify_artifact_exists(project_root: &Path, artifact_path: &str) -> bool {
    let path = project_root.join(artifact_path);
    path.exists()
}

pub fn check_phase_entry_gates(
    project_root: &Path,
    phase_id: &str,
) -> Result<(bool, Vec<String>), error::DecapodError> {
    let plan = load_plan(project_root)?.ok_or_else(|| {
        marker_error(
            "NEEDS_PLAN_APPROVAL",
            "Plan asset is missing. Run `decapod govern plan init` first.",
            None,
        )
    })?;

    // Find the phase
    let phase = plan
        .phases
        .iter()
        .find(|p| p.id == phase_id)
        .ok_or_else(|| {
            marker_error(
                "PHASE_NOT_FOUND",
                &format!("Phase with ID '{}' not found", phase_id),
                None,
            )
        })?;

    let mut unsatisfied = Vec::new();
    for gate in &phase.entry_gates {
        for artifact in &gate.required_artifacts {
            if !verify_artifact_exists(project_root, artifact) {
                unsatisfied.push(format!(
                    "Missing required artifact: {} (for gate: {})",
                    artifact, gate.description
                ));
            }
        }
        if !gate.satisfied {
            unsatisfied.push(format!("Gate not satisfied: {}", gate.description));
        }
    }

    Ok((unsatisfied.is_empty(), unsatisfied))
}

pub fn collect_unverified_done_todos(
    store_root: &Path,
) -> Result<Vec<String>, error::DecapodError> {
    let broker = crate::core::broker::DbBroker::new(store_root);
    if broker.is_cloud() || broker.is_state() {
        return Ok(Vec::new());
    }
    let db_path = crate::core::todo::todo_db_path(store_root);
    if !db_path.exists() {
        return Ok(Vec::new());
    }
    crate::core::db::with_local_readonly_bounded(
        &db_path,
        crate::core::db::DEFAULT_LOCAL_READ_CONTENTION_TIMEOUT,
        "plan.collect_unverified_done_todos",
        "Retry the governance readback once concurrent Local datastore transactions finish.",
        |conn| {
            if !conn.has_table("tasks")? {
                return Ok(Vec::new());
            }
            let has_verification = conn.has_table("task_verification")?;
            let query = if has_verification {
                "SELECT t.id, t.revision, v.last_verified_status, v.verification_artifacts
                 FROM tasks t
                 LEFT JOIN task_verification v ON v.todo_id = t.id
                 WHERE t.status = 'done'
                 ORDER BY t.updated_at DESC"
            } else {
                "SELECT t.id, t.revision, NULL, NULL
                 FROM tasks t
                 WHERE t.status = 'done'
                 ORDER BY t.updated_at DESC"
            };
            let mut stmt = conn
                .prepare(query)
                .map_err(error::DecapodError::StorageError)?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                    ))
                })
                .map_err(error::DecapodError::StorageError)?;
            let verifying_ids = verifying_todo_ids();
            let mut out = Vec::new();
            for row in rows {
                let (id, revision, status, artifacts) =
                    row.map_err(error::DecapodError::StorageError)?;
                let artifacts = artifacts
                    .as_deref()
                    .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok());
                let current_status = crate::core::todo::effective_verification_status(
                    status.as_deref(),
                    artifacts.as_ref(),
                    &id,
                    revision,
                );
                if current_status.is_some_and(|value| {
                    matches!(
                        value.to_ascii_lowercase().as_str(),
                        "pass" | "passed" | "verified"
                    )
                }) {
                    continue;
                }
                if !verifying_ids.iter().any(|verifying_id| verifying_id == &id) {
                    out.push(id);
                }
            }
            Ok(out)
        },
    )
}

pub fn count_done_todos(store_root: &Path) -> Result<usize, error::DecapodError> {
    let broker = crate::core::broker::DbBroker::new(store_root);
    if broker.is_cloud() || broker.is_state() {
        return Ok(0);
    }
    let db_path = crate::core::todo::todo_db_path(store_root);
    if !db_path.exists() {
        return Ok(0);
    }
    crate::core::db::with_local_readonly_bounded(
        &db_path,
        crate::core::db::DEFAULT_LOCAL_READ_CONTENTION_TIMEOUT,
        "plan.count_done_todos",
        "Retry the governance readback once concurrent Local datastore transactions finish.",
        |conn| {
            if !conn.has_table("tasks")? {
                return Ok(0);
            }
            // Verification may defer only its own proof-admission check. A completed
            // task still requires a governed plan while its proof is being refreshed.
            let count: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM tasks WHERE status = 'done'",
                    [],
                    |row| row.get(0),
                )
                .map_err(error::DecapodError::StorageError)?;
            Ok(count.max(0) as usize)
        },
    )
}

fn verifying_todo_ids() -> Vec<String> {
    std::env::var("DECAPOD_VERIFYING_TODO")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

pub fn marker_error(
    marker: &str,
    message: &str,
    payload: Option<serde_json::Value>,
) -> error::DecapodError {
    match payload {
        Some(payload) => {
            error::DecapodError::ValidationError(format!("{marker}: {message} payload={payload}"))
        }
        None => error::DecapodError::ValidationError(format!("{marker}: {message}")),
    }
}

/// Check declared scope against the complete accepted-base/candidate inventory.
pub(crate) fn enforce_scope_paths(
    constraints: &ScopeConstraints,
    changed_files: &std::collections::BTreeSet<String>,
) -> Result<(), error::DecapodError> {
    if let Some(limit) = constraints.file_touch_budget
        && changed_files.len() > limit
    {
        return Err(marker_error(
            "SCOPE_VIOLATION",
            "Touched files exceed plan file-touch budget.",
            Some(json!({
                "touched_files": changed_files.len(),
                "file_touch_budget": limit
            })),
        ));
    }

    let mut forbidden_hits = Vec::new();
    for file in changed_files {
        if constraints
            .forbidden_paths
            .iter()
            .any(|prefix| file == prefix || file.starts_with(&format!("{prefix}/")))
        {
            forbidden_hits.push(file.clone());
        }
    }
    if !forbidden_hits.is_empty() {
        return Err(marker_error(
            "SCOPE_VIOLATION",
            "Touched files violate forbidden path constraints.",
            Some(json!({ "forbidden_hits": forbidden_hits })),
        ));
    }
    Ok(())
}
fn scope_git_output(root: &Path, args: &[&str]) -> Result<Vec<u8>, error::DecapodError> {
    use crate::core::bounded_process::BoundedCommand;

    let mut command = Command::new("git");
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("GIT_") {
            command.env_remove(key);
        }
    }
    let output = command
        .arg("--no-replace-objects")
        .args(args)
        .current_dir(root)
        .bounded_output(std::time::Duration::from_secs(30))
        .map_err(error::DecapodError::IoError)?;
    if !output.status.success() {
        return Err(marker_error(
            "SCOPE_EVIDENCE_UNAVAILABLE",
            "Cannot read the complete candidate path inventory; repair Git state and retry.",
            None,
        ));
    }
    Ok(output.stdout)
}

fn scope_git_text(root: &Path, args: &[&str]) -> Result<String, error::DecapodError> {
    String::from_utf8(scope_git_output(root, args)?).map_err(|_| {
        marker_error(
            "SCOPE_EVIDENCE_UNAVAILABLE",
            "Git scope evidence must be valid UTF-8.",
            None,
        )
    })
}

fn staged_scope_baselines(
    root: &Path,
    base: &str,
) -> Result<(String, String), error::DecapodError> {
    let git_path = scope_git_text(root, &["rev-parse", "--git-path", "MERGE_HEAD"])?;
    let merge_head_path = root.join(git_path.trim_end_matches(['\r', '\n']));
    let merge_head = match fs::read_to_string(merge_head_path) {
        Ok(merge_head) => merge_head,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok((base.to_owned(), base.to_owned()));
        }
        Err(err) => return Err(error::DecapodError::IoError(err)),
    };
    let accepted = scope_git_text(
        root,
        &["rev-parse", "--verify", &format!("{base}^{{commit}}")],
    )?;
    let accepted = accepted.trim();
    if merge_head.trim() != accepted
        || !scope_git_output(root, &["ls-files", "--unmerged", "-z"])?.is_empty()
    {
        return Err(marker_error(
            "SCOPE_EVIDENCE_UNAVAILABLE",
            "Execution scope requires a fully staged merge with the single accepted target.",
            None,
        ));
    }
    let merge_bases = scope_git_text(root, &["merge-base", "--all", accepted, "HEAD"])?;
    let mut merge_bases = merge_bases.split_ascii_whitespace();
    match (merge_bases.next(), merge_bases.next()) {
        (Some(committed_base), None) => Ok((committed_base.to_owned(), accepted.to_owned())),
        _ => Err(marker_error(
            "SCOPE_EVIDENCE_UNAVAILABLE",
            "The staged merge must have one common base for checking prior branch changes.",
            None,
        )),
    }
}

pub(crate) fn collect_candidate_changed_files(
    project_root: &Path,
) -> Result<std::collections::BTreeSet<String>, error::DecapodError> {
    let base_branch = crate::core::workspace::resolve_base_branch(project_root, None);
    let base = crate::core::workspace::base_ref_for_branch(project_root, &base_branch).ok_or_else(
        || {
            marker_error(
                "SCOPE_EVIDENCE_UNAVAILABLE",
                "Fetch the accepted base before checking the complete change scope.",
                None,
            )
        },
    )?;
    let (committed_base, prospective_base) = staged_scope_baselines(project_root, &base)?;
    let mut changed_files = std::collections::BTreeSet::new();
    // Include committed, staged, unstaged and untracked work. Disabling rename
    // detection counts source and destination. NUL framing preserves path bytes.
    // During an accepted merge, the common ancestor preserves prior branch
    // changes, while the accepted target excludes inherited staged bytes.
    for args in [
        vec![
            "diff",
            "--name-only",
            "-z",
            "--no-renames",
            &committed_base,
            "HEAD",
            "--",
        ],
        vec![
            "diff",
            "--name-only",
            "-z",
            "--no-renames",
            &prospective_base,
            "--",
        ],
        vec![
            "diff",
            "--cached",
            "--name-only",
            "-z",
            "--no-renames",
            &prospective_base,
            "--",
        ],
        vec!["ls-files", "--others", "--exclude-standard", "-z"],
    ] {
        let output = scope_git_output(project_root, &args)?;
        if !output.is_empty() && output.last() != Some(&0) {
            return Err(marker_error(
                "SCOPE_EVIDENCE_UNAVAILABLE",
                "Cannot read the complete candidate path inventory; repair Git state and retry.",
                None,
            ));
        }
        for path in output
            .split(|byte| *byte == 0)
            .filter(|path| !path.is_empty())
        {
            let path = std::str::from_utf8(path).map_err(|_| {
                marker_error(
                    "SCOPE_EVIDENCE_UNAVAILABLE",
                    "Non-UTF-8 candidate paths cannot be checked against declared scope.",
                    None,
                )
            })?;
            changed_files.insert(path.to_owned());
        }
    }
    Ok(changed_files)
}

pub(crate) fn enforce_scope_constraints(
    project_root: &Path,
    constraints: &ScopeConstraints,
) -> Result<(), error::DecapodError> {
    let main_root = crate::core::workspace::get_main_repo_root(project_root)
        .unwrap_or_else(|_| project_root.to_path_buf());
    let store_root = main_root.join(".decapod").join("data");
    let active_task =
        crate::core::effective_grant::find_active_task_for_checkout(project_root, &store_root)
            .ok()
            .flatten();
    if constraints.file_touch_budget.is_none()
        && constraints.forbidden_paths.is_empty()
        && active_task.is_none()
    {
        return Ok(());
    }
    let changed_files = collect_candidate_changed_files(project_root)?;
    enforce_scope_paths(constraints, &changed_files)?;
    if let Some(task_id) = active_task {
        let non_bookkeeping: Vec<String> = changed_files
            .iter()
            .filter(|p| *p != ".decapod/governance.json" && !p.starts_with(".decapod/managed/"))
            .cloned()
            .collect();
        crate::core::effective_grant::enforce_task_operation_if_delegated(
            project_root,
            &store_root,
            "plan.execute",
            &crate::current_agent_id(),
            &task_id,
            None,
            &non_bookkeeping,
        )?;
    }
    Ok(())
}

fn git_rev_parse(root: &Path, rev: &str) -> Option<String> {
    if !root.join(".git").exists() {
        return None;
    }
    let output = std::process::Command::new("git")
        .current_dir(root)
        .args(["rev-parse", "--verify", "--quiet", rev])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let val = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if val.is_empty() { None } else { Some(val) }
}

pub(crate) fn current_candidate_and_target_commits(root: &Path) -> (String, String) {
    let candidate = git_rev_parse(root, "HEAD").unwrap_or_default();
    let target = [
        "origin/master",
        "origin/main",
        "refs/heads/master",
        "refs/heads/main",
    ]
    .into_iter()
    .find_map(|r| git_rev_parse(root, r))
    .unwrap_or_default();
    (candidate, target)
}

pub(crate) fn resolve_delivery_policy_from_repo(
    project_root: &Path,
    governing_request: &str,
) -> crate::core::professional_defaults::DeliveryResolutionInput {
    use sha2::{Digest, Sha256};

    let candidate = crate::cli::DecapodProjectConfig::load(project_root).ok();
    let main_root = crate::core::workspace::get_main_repo_root(project_root)
        .unwrap_or_else(|_| project_root.to_path_buf());
    // Hash exactly the policy we resolved, never a second read of candidate-controlled bytes.
    let accepted = crate::core::db_maintenance::resolve_repository_policy(&main_root).ok();
    let has_pr_contract = |cfg: &crate::cli::DecapodProjectConfig| {
        cfg.proof.ci_attested.is_some()
            || cfg.proof.validation_github_actions_preflights
            || cfg.proof.validation_buildkite_preflights
            || cfg.proof.repository_contract.is_some()
            || cfg.governance.standing_pr_merge
            || cfg.governance.require_human_pr_review
    };
    let mut policy = crate::core::professional_defaults::DeliveryResolutionInput {
        governing_request: governing_request.to_string(),
        accepted_main_merge: false,
        candidate_main_merge: candidate.as_ref().is_some_and(|c| c.governance.main_merge),
        candidate_policy_widening: false,
        requires_pr_workflow: project_root.join(".github/workflows").exists()
            || candidate.as_ref().is_some_and(has_pr_contract),
        standing_pr_merge_delegated: false,
        requires_review: false,
        requires_ci_checks: false,
        policy_revision: "unresolved".to_string(),
    };
    if let Some((bytes, cfg, revision, violation)) = accepted {
        let base = revision.split(':').next().unwrap_or_default();
        let accepted_pr = has_pr_contract(&cfg)
            || git_rev_parse(&main_root, &format!("{base}:.github/workflows")).is_some();
        let trusted = (revision.ends_with(":clean") || revision.ends_with(":accepted-ref"))
            && violation.is_none()
            && candidate.is_some()
            && project_root.join(".decapod/config.toml").is_file();
        policy.policy_revision = format!("sha256:{:x}", Sha256::digest(&bytes));
        policy.candidate_policy_widening = candidate.as_ref().is_some_and(|c| {
            c.governance
                .merge_policy_widening(&cfg.governance)
                .is_some()
        });
        policy.requires_pr_workflow |= accepted_pr;
        policy.requires_review = cfg.governance.require_human_pr_review;
        policy.accepted_main_merge = trusted && cfg.governance.main_merge;
        policy.standing_pr_merge_delegated = trusted && accepted_pr && !policy.requires_review;
    }
    policy.requires_ci_checks = policy.requires_pr_workflow;
    policy
}

pub(crate) fn validate_duty_coverage_if_applicable(
    root: Option<&Path>,
    plan: &GovernedPlan,
) -> Result<(), error::DecapodError> {
    if plan.state != PlanState::Done || plan.derived_duties.is_empty() {
        return Ok(());
    }
    let (candidate_commit, target_commit, policy_revision) = if let Some(r) = root {
        let policy = resolve_delivery_policy_from_repo(r, &plan.intent).policy_revision;
        if r.join(".git").exists() {
            let (cand, targ) = current_candidate_and_target_commits(r);
            (cand, targ, policy)
        } else {
            let fallback_cand = plan
                .derived_duties
                .iter()
                .find_map(|d| d.subject_commit.clone())
                .unwrap_or_default();
            let fallback_targ = plan
                .derived_duties
                .iter()
                .find_map(|d| d.target_commit.clone())
                .unwrap_or_default();
            (fallback_cand, fallback_targ, policy)
        }
    } else {
        let policy = plan
            .delivery_endpoint
            .as_ref()
            .map(|d| d.policy_revision.clone())
            .or_else(|| {
                plan.derived_duties
                    .first()
                    .map(|d| d.policy_revision.clone())
            })
            .unwrap_or_else(|| "accepted-policy".to_string());
        let fallback_cand = plan
            .derived_duties
            .iter()
            .find_map(|d| d.subject_commit.clone())
            .unwrap_or_default();
        let fallback_targ = plan
            .derived_duties
            .iter()
            .find_map(|d| d.target_commit.clone())
            .unwrap_or_default();
        (fallback_cand, fallback_targ, policy)
    };
    let report = crate::core::professional_defaults::evaluate_duty_coverage(
        &plan.derived_duties,
        &candidate_commit,
        &target_commit,
        &policy_revision,
    );
    if !report.ready {
        let first = &report.unmet_duties[0];
        return Err(marker_error(
            &first.code,
            &format!("{} ({})", first.reason, first.next_admissible_action),
            Some(serde_json::to_value(&report).unwrap_or_default()),
        ));
    }
    Ok(())
}

/// Derive ordinary professional duties and standing delivery endpoint for the current plan (#1981/#1983).
pub fn derive_plan_duties(
    project_root: &Path,
    original_request: Option<&str>,
    clarifications: &[String],
    affected_paths: &[String],
    owner: Option<&str>,
) -> Result<GovernedPlan, error::DecapodError> {
    crate::core::governance_document::with_lock(project_root, || {
        let mut plan = load_plan(project_root)?.ok_or_else(|| {
            marker_error(
                "NEEDS_PLAN_APPROVAL",
                "Plan artifact is missing. Run `decapod govern plan init` first.",
                None,
            )
        })?;
        let previous = plan.clone();

        let eff_original = original_request
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| plan.original_request.clone())
            .unwrap_or_else(|| plan.intent.clone());
        let mut merged_clarifications = plan.clarifications.clone();
        for clar in clarifications {
            let trimmed = clar.trim();
            if !trimmed.is_empty() && !merged_clarifications.iter().any(|c| c == trimmed) {
                merged_clarifications.push(trimmed.to_string());
            }
        }
        let full_request = crate::core::professional_defaults::compose_governing_request(
            Some(&eff_original),
            Some(&plan.title),
            Some(&plan.intent),
            &merged_clarifications,
        );
        let project_intent = crate::cli::DecapodProjectConfig::load(project_root)
            .ok()
            .map(|c| {
                format!(
                    "{} ({}; {})",
                    c.repo.product_summary.as_deref().unwrap_or(""),
                    c.repo.architecture_direction.as_deref().unwrap_or(""),
                    c.repo.product_type.as_deref().unwrap_or("")
                )
            });
        let delivery_policy = resolve_delivery_policy_from_repo(project_root, &full_request);
        let (cand_sha, _) = current_candidate_and_target_commits(project_root);
        let derived = crate::core::professional_defaults::derive_professional_contract(
            &crate::core::professional_defaults::OutcomeDerivationInput {
                original_request: Some(eff_original.clone()),
                task_title: Some(plan.title.clone()),
                task_description: Some(plan.intent.clone()),
                clarifications: merged_clarifications.clone(),
                project_intent,
                affected_paths: affected_paths.to_vec(),
                source_revision: if cand_sha.is_empty() {
                    "working-tree".to_string()
                } else {
                    cand_sha
                },
                owner: owner
                    .map(str::to_string)
                    .unwrap_or_else(crate::current_agent_id),
                delivery_policy,
            },
        );
        plan.original_request = Some(eff_original.clone());
        if plan.accepted_user_outcome.is_none() {
            plan.accepted_user_outcome = Some(eff_original);
        }
        plan.clarifications = merged_clarifications;
        plan.derived_duties = derived.duties;
        plan.delivery_endpoint = Some(derived.delivery_endpoint);
        if plan.delivery_phase.is_none() {
            plan.delivery_phase =
                Some(crate::core::professional_defaults::DeliveryPhaseStatus::Planned);
        }
        if plan != previous {
            invalidate_plan_acceptance(&mut plan);
        }
        plan.schema_version = PLAN_SCHEMA_VERSION.to_string();
        plan.updated_at = crate::core::time::now_epoch_z();
        save_plan(project_root, &plan)?;
        Ok(plan)
    })
}

/// Update behavior-relevant evidence or exclusion rationale on a derived duty (#1982).
pub fn refine_plan_duty(
    project_root: &Path,
    update: crate::core::professional_defaults::DutyRefinementUpdate,
) -> Result<GovernedPlan, error::DecapodError> {
    crate::core::governance_document::with_lock(project_root, || {
        let mut plan = load_plan(project_root)?.ok_or_else(|| {
            marker_error(
                "NEEDS_PLAN_APPROVAL",
                "Plan artifact is missing. Run `decapod govern plan init` first.",
                None,
            )
        })?;
        crate::core::professional_defaults::refine_duty_disposition(
            &mut plan.derived_duties,
            &update,
        )
        .map_err(|msg| {
            let code = msg.split(':').next().unwrap_or("DUTY_REFINEMENT_REJECTED");
            marker_error(code, &msg, None)
        })?;
        plan.updated_at = crate::core::time::now_epoch_z();
        if plan.state == PlanState::Done {
            validate_duty_coverage_if_applicable(Some(project_root), &plan)?;
        }
        save_plan(project_root, &plan)?;
        Ok(plan)
    })
}

/// Verify outcome-relevant evidence coverage against current candidate, target, and policy (#1982).
pub fn verify_plan_coverage(
    project_root: &Path,
    candidate_commit: Option<&str>,
    target_commit: Option<&str>,
    policy_revision: Option<&str>,
) -> Result<crate::core::professional_defaults::DutyCoverageReport, error::DecapodError> {
    let plan = load_plan(project_root)?.ok_or_else(|| {
        marker_error(
            "NEEDS_PLAN_APPROVAL",
            "Plan artifact is missing. Run `decapod govern plan init` first.",
            None,
        )
    })?;
    let (git_cand, git_targ) = current_candidate_and_target_commits(project_root);
    let cand = candidate_commit.map(str::to_string).unwrap_or(git_cand);
    let targ = target_commit.map(str::to_string).unwrap_or(git_targ);
    let pol = policy_revision.map(str::to_string).unwrap_or_else(|| {
        resolve_delivery_policy_from_repo(project_root, &plan.intent).policy_revision
    });
    let report = crate::core::professional_defaults::evaluate_duty_coverage(
        &plan.derived_duties,
        &cand,
        &targ,
        &pol,
    );
    Ok(report)
}

/// Advance or inspect standing delivery endpoint progression on the governed plan (#1983).
pub fn advance_plan_delivery(
    project_root: &Path,
    input: crate::core::professional_defaults::DeliveryProgressionInput,
) -> Result<crate::core::professional_defaults::DeliveryProgressionDecision, error::DecapodError> {
    crate::core::governance_document::with_lock(project_root, || {
        let mut plan = load_plan(project_root)?.ok_or_else(|| {
            marker_error(
                "NEEDS_PLAN_APPROVAL",
                "Plan artifact is missing. Run `decapod govern plan init` first.",
                None,
            )
        })?;
        let decision = crate::core::professional_defaults::advance_delivery_progression(&input);
        plan.delivery_endpoint = Some(input.contract);
        plan.delivery_phase = Some(decision.status);
        plan.updated_at = crate::core::time::now_epoch_z();
        save_plan(project_root, &plan)?;
        Ok(decision)
    })
}

/// Caller-provided inspection options for the canonical read-only outcome handoff (#1983).
#[derive(Debug, Clone, Default)]
pub struct PlanDeliveryHandoffOptions {
    pub task_id: Option<String>,
    pub phase_status: Option<crate::core::professional_defaults::DeliveryPhaseStatus>,
    pub pr_number: Option<u64>,
    pub pr_url: Option<String>,
    pub delivered_commit: Option<String>,
    pub operation_id: Option<String>,
    pub validated_candidate_commit: Option<String>,
    pub current_candidate_commit: Option<String>,
    pub validated_target_commit: Option<String>,
    pub current_target_commit: Option<String>,
    pub full_validation_passed: bool,
    pub authority_revoked: bool,
    pub budget_or_host_terminated: bool,
    pub missing_human_decision: Option<String>,
    pub human_decision_scope: Option<String>,
    pub resumes_after: Option<String>,
}

/// Build the read-only, evidence-backed canonical outcome handoff summary (#1983).
/// Reuses persisted plan duties, standing delivery policy, and optional
/// CompletionEvidenceRecord without mutating repository state or granting authority.
pub fn build_plan_delivery_handoff(
    project_root: &Path,
    options: PlanDeliveryHandoffOptions,
) -> Result<crate::core::professional_defaults::OutcomeHandoffSummary, error::DecapodError> {
    let plan = load_plan(project_root)?.ok_or_else(|| {
        marker_error(
            "NEEDS_PLAN_APPROVAL",
            "Plan artifact is missing. Run `decapod govern plan init` first.",
            None,
        )
    })?;
    let (git_cand, git_targ) = current_candidate_and_target_commits(project_root);
    let cur_cand = options.current_candidate_commit.unwrap_or(git_cand);
    let val_cand = options
        .validated_candidate_commit
        .unwrap_or_else(|| cur_cand.clone());
    let cur_targ = options.current_target_commit.unwrap_or(git_targ);
    let val_targ = options
        .validated_target_commit
        .unwrap_or_else(|| cur_targ.clone());

    let policy_input = resolve_delivery_policy_from_repo(
        project_root,
        plan.original_request.as_deref().unwrap_or(&plan.intent),
    );
    let duty_coverage = crate::core::professional_defaults::evaluate_duty_coverage(
        &plan.derived_duties,
        &cur_cand,
        &cur_targ,
        &policy_input.policy_revision,
    );
    let contract = crate::core::professional_defaults::resolve_delivery_endpoint(&policy_input);
    let phase_status = options
        .phase_status
        .or(plan.delivery_phase)
        .unwrap_or(crate::core::professional_defaults::DeliveryPhaseStatus::Planned);

    let effective_task_id = options.task_id.or_else(|| plan.todo_ids.first().cloned());
    let completion_evidence = effective_task_id.as_deref().and_then(|tid| {
        let path = crate::core::completion_evidence::default_record_path(project_root, tid).ok()?;
        let raw = std::fs::read_to_string(path).ok()?;
        let record: crate::core::completion_evidence::CompletionEvidenceRecord =
            serde_json::from_str(&raw).ok()?;
        if record.task_id == tid {
            Some(record)
        } else {
            None
        }
    });

    Ok(crate::core::professional_defaults::build_outcome_handoff(
        &crate::core::professional_defaults::OutcomeHandoffInput {
            original_request: plan
                .original_request
                .clone()
                .unwrap_or_else(|| plan.intent.clone()),
            contract,
            phase_status,
            duty_coverage,
            duties: plan.derived_duties.clone(),
            completion_evidence,
            validated_candidate_commit: val_cand,
            current_candidate_commit: cur_cand,
            validated_target_commit: val_targ,
            current_target_commit: cur_targ,
            full_validation_passed: options.full_validation_passed,
            authority_revoked: options.authority_revoked,
            budget_or_host_terminated: options.budget_or_host_terminated,
            pr_number: options.pr_number,
            pr_url: options.pr_url,
            delivered_commit: options.delivered_commit,
            operation_id: options.operation_id,
            missing_human_decision: options.missing_human_decision,
            human_decision_scope: options.human_decision_scope,
            resumes_after: options.resumes_after,
        },
    ))
}

/// Predeclare a versioned acceptance criterion with admissible falsifier and
/// explicit evidence producer on the governed plan (#2036).
pub fn declare_acceptance_criterion(
    project_root: &Path,
    input: DeclareAcceptanceCriterionInput,
) -> Result<GovernedPlan, error::DecapodError> {
    if input.criterion_id.trim().is_empty()
        || input.statement.trim().is_empty()
        || input.admissible_falsifier.trim().is_empty()
    {
        return Err(marker_error(
            "INVALID_ACCEPTANCE_CRITERION",
            "Predeclared acceptance criterion requires non-empty criterion_id, statement, and admissible_falsifier.",
            None,
        ));
    }
    crate::core::governance_document::with_lock(project_root, || {
        let mut plan = load_plan(project_root)?.ok_or_else(|| {
            marker_error(
                "NEEDS_PLAN_APPROVAL",
                "Plan artifact is missing. Run `decapod govern plan init` first.",
                None,
            )
        })?;
        if plan
            .acceptance_criteria
            .iter()
            .any(|c| c.criterion_id == input.criterion_id)
        {
            return Err(marker_error(
                "DUPLICATE_ACCEPTANCE_CRITERION",
                &format!(
                    "Acceptance criterion '{}' already exists; use revise_acceptance_criterion for discovery-driven updates.",
                    input.criterion_id
                ),
                None,
            ));
        }
        if let Some(outcome) = input
            .accepted_user_outcome
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            plan.accepted_user_outcome = Some(outcome);
        }
        if let Some(interp) = input
            .candidate_interpretation
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            plan.candidate_interpretation = Some(interp);
        }
        let mut linked_duty_ids = input.linked_duty_ids;
        linked_duty_ids.sort();
        linked_duty_ids.dedup();
        plan.acceptance_criteria.push(AcceptanceCriterion {
            criterion_id: input.criterion_id,
            version: 1,
            statement: input.statement,
            admissible_falsifier: input.admissible_falsifier,
            authority: input.authority,
            evidence_producer: input.evidence_producer,
            linked_duty_ids,
            declared_at_revision: input.declared_at_revision,
            current_proof_refs: Vec::new(),
            proven_version: None,
            revision_history: Vec::new(),
        });
        invalidate_plan_acceptance(&mut plan);
        plan.updated_at = crate::core::time::now_epoch_z();
        save_plan(project_root, &plan)?;
        Ok(plan)
    })
}

/// Record executed proof references for the exact current version of an acceptance
/// criterion (#2036). Rejects stale versions and any proof ref previously invalidated
/// by a criterion revision.
pub fn record_criterion_proof(
    project_root: &Path,
    input: CriterionProofRecordInput,
) -> Result<GovernedPlan, error::DecapodError> {
    if input.proof_refs.is_empty() || input.proof_refs.iter().any(|r| r.trim().is_empty()) {
        return Err(marker_error(
            "MISSING_CRITERION_PROOF",
            "Recording criterion proof requires at least one non-empty executed proof reference.",
            None,
        ));
    }
    crate::core::governance_document::with_lock(project_root, || {
        let mut plan = load_plan(project_root)?.ok_or_else(|| {
            marker_error(
                "NEEDS_PLAN_APPROVAL",
                "Plan artifact is missing. Run `decapod govern plan init` first.",
                None,
            )
        })?;
        let criterion = plan
            .acceptance_criteria
            .iter_mut()
            .find(|c| c.criterion_id == input.criterion_id)
            .ok_or_else(|| {
                marker_error(
                    "UNKNOWN_ACCEPTANCE_CRITERION",
                    &format!("Unknown acceptance criterion '{}'", input.criterion_id),
                    None,
                )
            })?;
        if input.criterion_version != criterion.version {
            return Err(marker_error(
                "STALE_CRITERION_VERSION",
                &format!(
                    "Proof targets criterion '{}' v{} but current version is v{}; execute fresh proof against v{}.",
                    criterion.criterion_id,
                    input.criterion_version,
                    criterion.version,
                    criterion.version
                ),
                None,
            ));
        }
        let invalidated: std::collections::BTreeSet<&str> = criterion
            .revision_history
            .iter()
            .flat_map(|rev| rev.invalidated_proof_refs.iter().map(String::as_str))
            .collect();
        if input
            .proof_refs
            .iter()
            .any(|r| invalidated.contains(r.as_str()))
        {
            return Err(marker_error(
                "STALE_POST_REVISION_PROOF",
                &format!(
                    "Proof reference for criterion '{}' was invalidated by an earlier revision and cannot satisfy v{}.",
                    criterion.criterion_id, criterion.version
                ),
                None,
            ));
        }
        let mut refs = input.proof_refs;
        refs.sort();
        refs.dedup();
        criterion.current_proof_refs = refs;
        criterion.proven_version = Some(criterion.version);
        if let Some(producer) = input.evidence_producer {
            criterion.evidence_producer = producer;
        }
        plan.updated_at = crate::core::time::now_epoch_z();
        save_plan(project_root, &plan)?;
        Ok(plan)
    })
}

/// Apply a versioned discovery-driven revision to an acceptance criterion (#2036).
/// Never silently rewrites criteria post-result: records explicit `authority` and
/// `impact`, rejects unauthorized agent-only rewrites of human/policy criteria,
/// increments `version`, and invalidates all prior proof references.
pub fn revise_acceptance_criterion(
    project_root: &Path,
    input: ReviseAcceptanceCriterionInput,
) -> Result<GovernedPlan, error::DecapodError> {
    if input.updated_statement.trim().is_empty()
        || input.updated_falsifier.trim().is_empty()
        || input.impact.trim().is_empty()
    {
        return Err(marker_error(
            "INVALID_CRITERION_REVISION",
            "Criterion revision requires non-empty updated_statement, updated_falsifier, and impact.",
            None,
        ));
    }
    crate::core::governance_document::with_lock(project_root, || {
        let mut plan = load_plan(project_root)?.ok_or_else(|| {
            marker_error(
                "NEEDS_PLAN_APPROVAL",
                "Plan artifact is missing. Run `decapod govern plan init` first.",
                None,
            )
        })?;
        let criterion = plan
            .acceptance_criteria
            .iter_mut()
            .find(|c| c.criterion_id == input.criterion_id)
            .ok_or_else(|| {
                marker_error(
                    "UNKNOWN_ACCEPTANCE_CRITERION",
                    &format!("Unknown acceptance criterion '{}'", input.criterion_id),
                    None,
                )
            })?;
        if criterion.authority.is_protected_external_authority()
            && !input.authority.is_protected_external_authority()
        {
            return Err(marker_error(
                "UNAUTHORIZED_CRITERION_REWRITE",
                &format!(
                    "Criterion '{}' has {:?} authority and cannot be rewritten under {:?} authority.",
                    criterion.criterion_id, criterion.authority, input.authority
                ),
                None,
            ));
        }
        let next_version = criterion.version.saturating_add(1);
        let invalidated_proof_refs = std::mem::take(&mut criterion.current_proof_refs);
        let revision = CriterionRevision {
            version: next_version,
            previous_statement: criterion.statement.clone(),
            updated_statement: input.updated_statement.clone(),
            previous_falsifier: criterion.admissible_falsifier.clone(),
            updated_falsifier: input.updated_falsifier.clone(),
            authority: input.authority.clone(),
            impact: input.impact,
            rationale: input.rationale,
            authorized_by: input.authorized_by,
            revised_at: crate::core::time::now_epoch_z(),
            invalidated_proof_refs,
        };
        criterion.version = next_version;
        criterion.statement = input.updated_statement;
        criterion.admissible_falsifier = input.updated_falsifier;
        criterion.authority = input.authority;
        if let Some(producer) = input.evidence_producer {
            criterion.evidence_producer = producer;
        }
        criterion.proven_version = None;
        criterion.revision_history.push(revision);
        invalidate_plan_acceptance(&mut plan);
        plan.updated_at = crate::core::time::now_epoch_z();
        save_plan(project_root, &plan)?;
        Ok(plan)
    })
}

/// Evaluate and record an evidence-backed local, structural, or advisory defect disposition
/// onto the active [`GovernedPlan`] (#2146).
///
/// Refuses unauthorized custody expansion, silent policy rewrites, cross-agent completion
/// declarations, unrelated-task moves, and unproven blocking claims without modifying the plan.
/// Structural boundary defects invalidate prior plan acceptance until reconciled at the
/// owning boundary and re-approved; local and advisory dispositions preserve existing acceptance.
pub fn record_plan_defect_disposition(
    project_root: &Path,
    req: &crate::core::obligation_ledger::BoundaryReconciliationRequest,
) -> Result<
    (
        GovernedPlan,
        crate::core::obligation_ledger::BoundaryReconciliationVerdict,
    ),
    error::DecapodError,
> {
    crate::core::governance_document::with_lock(project_root, || {
        let mut plan = load_plan(project_root)?.ok_or_else(|| {
            marker_error(
                "NEEDS_PLAN_APPROVAL",
                "Plan artifact is missing. Run `decapod govern plan init` first.",
                None,
            )
        })?;
        let verdict = crate::core::obligation_ledger::evaluate_defect_reconciliation(req);
        if !verdict.admitted {
            return Err(marker_error(
                "BOUNDARY_DEFECT_REJECTED",
                &verdict.detail,
                Some(json!({
                    "defect_id": req.defect.defect_id,
                    "rejection_codes": verdict.rejection_codes,
                })),
            ));
        }
        plan.defect_dispositions
            .retain(|existing| existing.defect_id != verdict.effective_disposition.defect_id);
        plan.defect_dispositions
            .push(verdict.effective_disposition.clone());
        plan.defect_dispositions
            .sort_by(|a, b| a.defect_id.cmp(&b.defect_id));
        if verdict.effective_disposition.is_open_structural() {
            invalidate_plan_acceptance(&mut plan);
        }
        plan.schema_version = PLAN_SCHEMA_VERSION.to_string();
        plan.updated_at = crate::core::time::now_epoch_z();
        save_plan(project_root, &plan)?;
        Ok((plan, verdict))
    })
}

// ============================================================================
// SESSION-NATIVE COLD-REPLACEMENT CONTINUATION RECOVERY (#1367)
// ============================================================================

pub const COLD_CONTINUATION_SCHEMA_VERSION: &str = "decapod.cold-continuation.v1";

/// Proof applicability observed during cold replacement (#1367, hardened by #2492).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ContinuationProofApplicability {
    CurrentProven {
        bound_commit: String,
    },
    StaleHeadMoved {
        bound_commit: String,
        current_head: String,
    },
    InvalidatedByOpenDefect {
        defect_ids: Vec<String>,
    },
    /// Dependent proof bindings at an unchanged commit failed current coverage,
    /// conflicted without authorized supersession, drifted materially, or were
    /// impacted by an open blocking defect (#2492).
    InvalidatedByDependencyBinding {
        bound_commit: String,
        invalidated_proof_ids: Vec<String>,
        dispositions: Vec<crate::core::obligation_ledger::DependencyDriftDisposition>,
        report_digest: String,
    },
    Unproven,
}

/// Session-native continuation disposition without mandatory intermediate human
/// approval ceremonies (#1367, #2294, #1949).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "disposition", rename_all = "snake_case")]
pub enum ContinuationDisposition {
    SessionRequired,
    ExternalAuthorityBlocked { blockers: Vec<String> },
    AutonomousRecoveryRequired { reasons: Vec<String> },
    EligibleForValidation,
}

/// Caller context for reconstructing cold-replacement continuation state from
/// canonical repository artifacts without requiring the originating chat (#1367).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ColdContinuationRequest {
    pub replacement_agent_id: String,
    pub active_session_valid: bool,
    pub current_head_commit: String,
    #[serde(default)]
    pub recorded_proof_commit: Option<String>,
    /// Genuine external authority blockers outside current repo/session scope.
    #[serde(default)]
    pub external_authority_blockers: Vec<String>,
    /// Optional predecessor handoff narrative; strictly isolated as non-authoritative.
    #[serde(default)]
    pub predecessor_narrative: Option<String>,
}

/// Reconstructed cold-replacement continuation snapshot strictly anchored to
/// canonical `.decapod/governance.json` artifacts (#1367).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ColdContinuationSnapshot {
    pub schema_version: String,
    pub replacement_agent_id: String,
    pub current_head_commit: String,
    /// Always `true`: valid sessions own in-scope recovery without mandatory human approval gates.
    pub no_mandatory_intermediate_human_approval: bool,
    /// Always `true`: predecessor narrative never establishes acceptance, custody, or proof.
    pub predecessor_narrative_is_non_authoritative: bool,
    /// Preserved immutable original user outcome request where recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_original_request: Option<String>,
    pub current_refined_intent: String,
    pub plan_state: PlanState,
    pub active_todo_ids: Vec<String>,
    pub accepted_criteria_count: usize,
    pub protected_external_criteria_ids: Vec<String>,
    pub unproven_criteria_ids: Vec<String>,
    pub unresolved_obligations: Vec<String>,
    pub proof_applicability: ContinuationProofApplicability,
    pub disposition: ContinuationDisposition,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub predecessor_narrative_unverified: Option<String>,
    pub continuation_digest: String,
}

/// Reconstruct exact canonical intent, pre-change acceptance criteria (#2043),
/// unresolved obligations, and proof applicability for a cold replacement agent (#1367).
///
/// Never treats `predecessor_narrative` as operative acceptance or proof, never lowers
/// criteria or manufactures synthetic approval for external authority failures, and
/// routes in-scope recovery autonomously under a valid session.
pub fn reconstruct_cold_continuation_snapshot(
    project_root: &Path,
    request: &ColdContinuationRequest,
) -> Result<ColdContinuationSnapshot, error::DecapodError> {
    reconstruct_cold_continuation_snapshot_with_dependencies(
        project_root,
        request,
        &std::collections::BTreeMap::new(),
        &[],
    )
}

/// Reconstruct cold-replacement continuation state while evaluating trajectory
/// `dependent_proofs` and open blocking defects against explicit current dependency
/// observations so unchanged `HEAD` with missing, conflicting, drifted, or
/// defect-impacted bindings never returns `CurrentProven` (#1367, #2492).
pub fn reconstruct_cold_continuation_snapshot_with_dependencies(
    project_root: &Path,
    request: &ColdContinuationRequest,
    obligation_dependencies: &std::collections::BTreeMap<String, Vec<String>>,
    current_dependency_revisions: &[crate::core::obligation_ledger::CurrentDependencyRevision],
) -> Result<ColdContinuationSnapshot, error::DecapodError> {
    if request.replacement_agent_id.trim().is_empty()
        || request.current_head_commit.trim().is_empty()
    {
        return Err(marker_error(
            "CONTINUATION_INVALID_REQUEST",
            "Cold continuation requires non-empty replacement_agent_id and current_head_commit.",
            None,
        ));
    }

    let plan = load_plan(project_root)?.ok_or_else(|| {
        marker_error(
            "CONTINUATION_PLAN_MISSING",
            "Canonical plan is missing in .decapod/governance.json; initialize or recover plan before continuation.",
            None,
        )
    })?;
    let trajectory = crate::core::trajectory::load_trajectory_cookie(project_root)?;

    let mut protected_external_criteria_ids: Vec<String> = plan
        .acceptance_criteria
        .iter()
        .filter(|c| c.authority.is_protected_external_authority())
        .map(|c| c.criterion_id.clone())
        .collect();
    protected_external_criteria_ids.sort();

    let mut unproven_criteria_ids: Vec<String> = plan
        .acceptance_criteria
        .iter()
        .filter(|c| c.proven_version != Some(c.version))
        .map(|c| c.criterion_id.clone())
        .collect();
    unproven_criteria_ids.sort();

    // Combine plan and trajectory defect dispositions without discarding distinct records (#2492).
    let mut combined_defects = plan.defect_dispositions.clone();
    if let Some(ref traj) = trajectory {
        combined_defects.extend(traj.defect_dispositions.iter().cloned());
    }

    let mut open_structural_defects: Vec<String> = combined_defects
        .iter()
        .filter(|d| d.is_open_structural())
        .map(|d| d.defect_id.clone())
        .collect();
    open_structural_defects.sort();
    open_structural_defects.dedup();

    let current_head = request.current_head_commit.trim().to_string();

    // Evaluate trajectory dependent proof bindings whenever present (#2492).
    let dependent_invalidation = trajectory
        .as_ref()
        .filter(|t| {
            !t.dependent_proofs.is_empty()
                || !t.conflicting_dependent_proof_ids().is_empty()
                || !t.conflicting_defect_disposition_ids().is_empty()
        })
        .map(|t| {
            crate::core::obligation_ledger::evaluate_dependent_proof_invalidation(
                &current_head,
                obligation_dependencies,
                current_dependency_revisions,
                &combined_defects,
                &t.dependent_proofs,
            )
        });

    let mut unresolved_obligations: Vec<String> = Vec::new();
    for cid in &unproven_criteria_ids {
        unresolved_obligations.push(format!("unproven_criterion:{cid}"));
    }
    for did in &open_structural_defects {
        unresolved_obligations.push(format!("open_structural_defect:{did}"));
    }
    if let Some(ref traj) = trajectory {
        for pid in traj.conflicting_dependent_proof_ids() {
            unresolved_obligations.push(format!("conflicting_dependent_proof:{pid}"));
        }
        for did in traj.conflicting_defect_disposition_ids() {
            unresolved_obligations.push(format!("conflicting_defect_disposition:{did}"));
        }
    }
    if let Some(ref dep_report) = dependent_invalidation
        && dep_report.readiness_blocked
    {
        for entry in &dep_report.invalidated_proofs {
            unresolved_obligations.push(format!(
                "invalidated_dependent_proof:{}:{}",
                entry.obligation_id, entry.proof_id
            ));
        }
    }
    for contradiction in &plan.unresolved_contradictions {
        let trimmed = contradiction.trim();
        if !trimmed.is_empty() {
            unresolved_obligations.push(format!("unresolved_contradiction:{trimmed}"));
        }
    }
    for phase in &plan.phases {
        if !phase.completed {
            unresolved_obligations.push(format!("incomplete_phase:{}", phase.id));
        }
    }
    unresolved_obligations.sort();
    unresolved_obligations.dedup();

    let proof_applicability = if !open_structural_defects.is_empty() {
        ContinuationProofApplicability::InvalidatedByOpenDefect {
            defect_ids: open_structural_defects.clone(),
        }
    } else if let Some(bound) = request
        .recorded_proof_commit
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if bound == current_head {
            if let Some(ref dep_report) = dependent_invalidation
                && dep_report.readiness_blocked
            {
                let mut invalidated_proof_ids: Vec<String> = dep_report
                    .invalidated_proofs
                    .iter()
                    .map(|e| e.proof_id.clone())
                    .collect();
                invalidated_proof_ids.sort();
                invalidated_proof_ids.dedup();
                let mut dispositions: Vec<
                    crate::core::obligation_ledger::DependencyDriftDisposition,
                > = dep_report
                    .invalidated_proofs
                    .iter()
                    .flat_map(|e| e.invalidating_dependencies.iter().map(|d| d.disposition))
                    .collect();
                dispositions.sort();
                dispositions.dedup();
                ContinuationProofApplicability::InvalidatedByDependencyBinding {
                    bound_commit: bound.to_string(),
                    invalidated_proof_ids,
                    dispositions,
                    report_digest: dep_report.report_digest.clone(),
                }
            } else if unproven_criteria_ids.is_empty() {
                ContinuationProofApplicability::CurrentProven {
                    bound_commit: bound.to_string(),
                }
            } else {
                ContinuationProofApplicability::Unproven
            }
        } else {
            ContinuationProofApplicability::StaleHeadMoved {
                bound_commit: bound.to_string(),
                current_head: current_head.clone(),
            }
        }
    } else {
        ContinuationProofApplicability::Unproven
    };

    let external_blockers: Vec<String> = request
        .external_authority_blockers
        .iter()
        .map(|b| b.trim().to_string())
        .filter(|b| !b.is_empty())
        .collect();

    let disposition = if !request.active_session_valid {
        ContinuationDisposition::SessionRequired
    } else if !external_blockers.is_empty() {
        ContinuationDisposition::ExternalAuthorityBlocked {
            blockers: external_blockers,
        }
    } else {
        let mut recovery_reasons: Vec<String> = Vec::new();
        if !unresolved_obligations.is_empty() {
            recovery_reasons.push(format!(
                "{} unresolved canonical obligation(s) require autonomous completion/re-verification",
                unresolved_obligations.len()
            ));
        }
        match &proof_applicability {
            ContinuationProofApplicability::StaleHeadMoved {
                bound_commit,
                current_head,
            } => {
                recovery_reasons.push(format!(
                    "Recorded proof bound to {bound_commit} is stale against current HEAD {current_head}; rerun independent validation"
                ));
            }
            ContinuationProofApplicability::InvalidatedByOpenDefect { defect_ids } => {
                recovery_reasons.push(format!(
                    "Open structural defect(s) {:?} invalidated prior acceptance",
                    defect_ids
                ));
            }
            ContinuationProofApplicability::InvalidatedByDependencyBinding {
                bound_commit,
                invalidated_proof_ids,
                dispositions,
                report_digest,
            } => {
                recovery_reasons.push(format!(
                    "Dependent proof binding(s) {:?} at unchanged commit {bound_commit} invalidated ({:?}, digest={report_digest}); establish current dependency coverage or re-verify in dependency order",
                    invalidated_proof_ids, dispositions
                ));
            }
            ContinuationProofApplicability::Unproven => {
                recovery_reasons.push(
                    "No current proof recorded for HEAD; run independent validation".to_string(),
                );
            }
            ContinuationProofApplicability::CurrentProven { .. } => {}
        }
        if recovery_reasons.is_empty() {
            ContinuationDisposition::EligibleForValidation
        } else {
            ContinuationDisposition::AutonomousRecoveryRequired {
                reasons: recovery_reasons,
            }
        }
    };

    let mut active_todo_ids = plan.todo_ids.clone();
    active_todo_ids.sort();
    active_todo_ids.dedup();

    let predecessor_narrative_unverified = request
        .predecessor_narrative
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let mut snap = ColdContinuationSnapshot {
        schema_version: COLD_CONTINUATION_SCHEMA_VERSION.to_string(),
        replacement_agent_id: request.replacement_agent_id.trim().to_string(),
        current_head_commit: current_head,
        no_mandatory_intermediate_human_approval: true,
        predecessor_narrative_is_non_authoritative: true,
        accepted_original_request: plan.original_request.clone(),
        current_refined_intent: plan.intent.clone(),
        plan_state: plan.state.clone(),
        active_todo_ids,
        accepted_criteria_count: plan.acceptance_criteria.len(),
        protected_external_criteria_ids,
        unproven_criteria_ids,
        unresolved_obligations,
        proof_applicability,
        disposition,
        predecessor_narrative_unverified,
        continuation_digest: String::new(),
    };

    let digest_input = serde_json::to_vec(&(
        &snap.schema_version,
        &snap.replacement_agent_id,
        &snap.current_head_commit,
        &snap.accepted_original_request,
        &snap.current_refined_intent,
        &snap.plan_state,
        &snap.active_todo_ids,
        &snap.protected_external_criteria_ids,
        &snap.unproven_criteria_ids,
        &snap.unresolved_obligations,
        &snap.proof_applicability,
        &snap.disposition,
    ))
    .unwrap_or_default();
    let mut hasher = Sha256::new();
    hasher.update(&digest_input);
    snap.continuation_digest = format!("sha256:{:x}", hasher.finalize());

    Ok(snap)
}

#[cfg(test)]
#[path = "../../tests/unit/plan_governance_tests.rs"]
mod tests;
