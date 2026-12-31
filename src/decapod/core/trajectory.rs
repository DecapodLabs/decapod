//! Local-first run trajectory artifacts.
//!
//! A trajectory records the evidence needed to inspect an agent run beyond
//! its final diff. It is deliberately explicit and append-by-update: agents
//! declare intent, boundaries, context, actions, checks, assumptions, and
//! completion claims while Decapod computes proof status and lightweight
//! verdicts from the recorded evidence.

use crate::core::error;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

mod execution;
pub mod instruction_source;
pub mod path;
mod scope;
pub use execution::{
    AcceptedConstraint, AcceptedWorkScope, EffectBoundaryAction, EffectBoundaryDecision,
    EffectBoundaryRequest, EffectRecordState, ExecutionApprovalBinding, ExecutionCheckpoint,
    ExecutionStateBinding, LiveDelegationGrant, ScopeEditProposal, adopt_scope_edit,
    capture_execution_binding, checkpoint_execution, evaluate_effect_boundary,
    verify_execution_binding, verify_execution_resume,
};
pub(crate) use scope::reconcile_task_scope_projection;

pub const TRAJECTORY_SCHEMA_VERSION: &str = "1.2.0";
pub const LEGACY_TRAJECTORY_SCHEMA_V1_1_0: &str = "1.1.0";
pub const LEGACY_TRAJECTORY_SCHEMA_VERSION: &str = "1.0.0";
pub const TRAJECTORY_PATH: &str = crate::core::governance_document::GOVERNANCE_PATH;
pub const MAX_LOOP_FEEDBACK_BYTES: usize = 2048;

pub(crate) fn is_supported_trajectory_schema(version: &str) -> bool {
    matches!(
        version,
        LEGACY_TRAJECTORY_SCHEMA_VERSION
            | LEGACY_TRAJECTORY_SCHEMA_V1_1_0
            | TRAJECTORY_SCHEMA_VERSION
    )
}

fn is_legacy_unassessed_intent_schema(version: &str) -> bool {
    matches!(
        version,
        LEGACY_TRAJECTORY_SCHEMA_VERSION | LEGACY_TRAJECTORY_SCHEMA_V1_1_0
    )
}

/// Outcome for a single accepted obligation during intent-alignment assessment (#2661).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum IntentCriterionOutcome {
    /// Independent revision-bound evidence verified that the criterion is preserved.
    Preserved,
    /// Demonstrated conflict or failing criterion evidence against the accepted obligation.
    Contradicted,
    /// No qualifying independent evidence observed yet (missing, maker-only, or unverified).
    Unproven,
}

/// Provenance class for an intent-alignment criterion observation (#2661).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum AlignmentEvidenceKind {
    /// Independent checker that directly read the accepted source revision and outputs.
    Independent,
    /// Maker/producer self-tests — ordinary evidence, never sufficient for intent alignment support.
    MakerSelfTest,
    /// Text similarity or unverified summary — never sufficient for intent alignment support.
    TextSimilarityOrSummary,
}

/// Per-obligation assessment record bound to accepted source revision and concrete readback (#2661).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct IntentCriterionAssessment {
    pub obligation_id: String,
    pub outcome: IntentCriterionOutcome,
    pub evidence_kind: AlignmentEvidenceKind,
    /// True only when the checker actually read the accepted source revision (not merely a link or summary).
    pub read_accepted_source: bool,
    /// Revision digest of the accepted source that the checker inspected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_source_revision: Option<String>,
    /// Concrete output references/digests actually parsed or observed by the checker.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub observed_output_refs: Vec<String>,
    /// Evidence/check reference proving this observation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_ref: Option<String>,
    /// Concise diagnostic explaining a missing or contradicted obligation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Revision-bound intent-alignment assessment persisted on the trajectory (#2661).
///
/// Missing evidence remains unassessed/unproven; demonstrated contradiction is
/// unsupported; a supported verdict is strictly limited to `supported_criteria`
/// and invalidated whenever the accepted source revision or interpretation changes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IntentAlignmentAssessment {
    /// Accepted source revision digest (`current_accepted_source_revision`) at assessment time.
    pub accepted_source_revision: String,
    /// Interpretation digest (`interpretation_digest(&derived_intent)`) at assessment time.
    pub assessed_interpretation_digest: String,
    /// Accepted obligations required by adopted policy/requirements for this intent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_obligations: Vec<String>,
    /// Per-obligation criterion observations.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub criteria: Vec<IntentCriterionAssessment>,
    /// Deterministically derived criteria actually established by qualifying independent evidence.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub supported_criteria: Vec<String>,
    /// Deterministically derived required or observed obligations lacking qualifying proof.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_obligations: Vec<String>,
    /// Deterministically derived obligations with a demonstrated conflict/contradiction.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contradicted_obligations: Vec<String>,
}

/// Compute the deterministic revision digest of the accepted intent source
/// (binding `original_intent` plus the custody instruction revision when present).
pub fn current_accepted_source_revision(artifact: &TrajectoryArtifact) -> String {
    let custody_rev = artifact
        .intent_id
        .as_deref()
        .and_then(|id| artifact.custody.intents.get(id))
        .and_then(|record| record.instruction_revision().ok())
        .unwrap_or_default();
    let mut hasher = Sha256::new();
    hasher.update(b"decapod.intent-source-revision.v1\0");
    hasher.update(artifact.original_intent.as_bytes());
    hasher.update(b"\0");
    hasher.update(custody_rev.as_bytes());
    format!("sha256:{:x}", hasher.finalize())
}

/// Compute the deterministic digest of an interpretation (`derived_intent`).
pub fn interpretation_digest(derived_intent: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"decapod.intent-interpretation.v1\0");
    hasher.update(derived_intent.as_bytes());
    format!("sha256:{:x}", hasher.finalize())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum TrajectoryCheckStatus {
    Passed,
    Failed,
    Partial,
    Unavailable,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct TrajectoryCheck {
    pub name: String,
    pub status: TrajectoryCheckStatus,
}

/// Explicit coverage and non-coverage disclosure for an executed trajectory check (#2036).
/// Prevents narrow/partial green checks from masquerading as full completion proof by
/// separating what a check supports, what material obligations or environmental assumptions
/// it does not establish, and what properties are explicitly out-of-scope.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct TrajectoryCheckDisclosure {
    pub check_name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub supports: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub does_not_establish: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub environmental_assumptions: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub out_of_scope: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_producer: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TrajectoryProofStatus {
    Passed,
    Failed,
    Partial,
    Unavailable,
    NoChecksRun,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TrajectoryVerdict {
    Supported,
    Caution,
    Unsupported,
    Unassessed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TrajectoryMotionState {
    Active,
    Blocked,
    Waiting,
    Completed,
    /// Evidence shows repeated failed verification/agent loops without progress.
    Stalled,
    /// Completion was claimed but proof failed, or blockers mark abandonment.
    Abandoned,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrajectoryVerdicts {
    pub intent_alignment: TrajectoryVerdict,
    pub boundary_discipline: TrajectoryVerdict,
    pub shortcut_risk: TrajectoryVerdict,
    pub completion_proof: TrajectoryVerdict,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum TrajectoryLoopType {
    Agent,
    Verification,
    Event,
    Improvement,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum TrajectoryTrigger {
    Human,
    Webhook,
    Cron,
    Agent,
    Grader,
    Engine,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum TrajectoryGraderResult {
    Pass,
    Fail,
    Skipped,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum TrajectoryMutationProposal {
    None,
    Prompt,
    Tool,
    Config,
    Rubric,
    Policy,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum TrajectoryLoopStatus {
    Open,
    Retrying,
    Passed,
    Failed,
    Blocked,
}

/// A bounded, typed record for one logical loop attempt.
///
/// This is deliberately an evidence envelope rather than a runtime event
/// stream. Repeated records for the same loop_id use increasing attempt
/// numbers, allowing a later verifier to reconstruct retries from Git history
/// without storing full traces or mutating the harness automatically.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrajectoryLoop {
    pub intent_id: String,
    pub trajectory_id: String,
    pub loop_id: String,
    pub loop_type: TrajectoryLoopType,
    pub attempt: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_loop_id: Option<String>,
    pub trigger: TrajectoryTrigger,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub observations: Vec<String>,
    pub grader_result: TrajectoryGraderResult,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub feedback: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proof_refs: Vec<String>,
    pub mutation_proposal: TrajectoryMutationProposal,
    pub status: TrajectoryLoopStatus,
    /// Optional link into the append-only intent custody ledger.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custody_event_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrajectoryArtifact {
    pub schema_version: String,
    pub run_id: String,
    /// Stable boundary identifier shared by all loops in this trajectory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    pub original_intent: String,
    pub derived_intent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_phase: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub next_transitions: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blockers: Vec<String>,
    pub active_boundaries: Vec<String>,
    pub repo_scope: Vec<String>,
    pub inspected_files: Vec<String>,
    pub modified_files: Vec<String>,
    pub declared_commands: Vec<String>,
    pub tool_calls: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loops: Vec<TrajectoryLoop>,
    pub checks: Vec<TrajectoryCheck>,
    pub evidence: Vec<String>,
    pub shortcut_risk_signals: Vec<String>,
    pub unresolved_assumptions: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_claim: Option<String>,
    pub proof_status: TrajectoryProofStatus,
    pub verdicts: TrajectoryVerdicts,
    pub artifact_hash: String,
    /// Durable intent custody embedded in the existing trajectory envelope.
    /// The trajectory remains evidence; this state owns lifecycle authority.
    #[serde(
        default,
        skip_serializing_if = "crate::core::custody::CustodyState::is_empty"
    )]
    pub custody: crate::core::custody::CustodyState,
    /// Continuation evidence in the existing Git-backed trajectory journal.
    /// These records never grant task ownership or establish proof readiness.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub execution_checkpoints: Vec<ExecutionCheckpoint>,
    /// Evidence-backed local vs structural defect dispositions recorded in this run (#2146).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub defect_dispositions: Vec<crate::core::obligation_ledger::DefectDispositionRecord>,
    /// Dependency-bound proof records tracked for invalidation across revisions/observations (#2146).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dependent_proofs: Vec<crate::core::obligation_ledger::DependentProofRecord>,
    /// Per-check coverage, non-coverage, and environmental-assumption disclosures (#2036).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub check_disclosures: Vec<TrajectoryCheckDisclosure>,
    /// Revision-bound intent-alignment assessment backed by accepted obligations and independent evidence (#2661).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent_alignment_assessment: Option<IntentAlignmentAssessment>,
}

#[derive(Debug, Default)]
pub struct TrajectoryUpdate {
    pub task_id: Option<String>,
    pub destination: Option<String>,
    pub current_phase: Option<String>,
    pub next_transitions: Vec<String>,
    pub blockers: Vec<String>,
    pub clear_blockers: bool,
    pub active_boundaries: Vec<String>,
    pub repo_scope: Vec<String>,
    pub inspected_files: Vec<String>,
    pub modified_files: Vec<String>,
    pub declared_commands: Vec<String>,
    pub tool_calls: Vec<String>,
    pub loops: Vec<TrajectoryLoop>,
    pub checks: Vec<TrajectoryCheck>,
    pub check_disclosures: Vec<TrajectoryCheckDisclosure>,
    pub evidence: Vec<String>,
    pub shortcut_risk_signals: Vec<String>,
    pub unresolved_assumptions: Vec<String>,
    pub completion_claim: Option<String>,
    pub intent_alignment_assessment: Option<IntentAlignmentAssessment>,
}

impl TrajectoryArtifact {
    pub fn canonicalized(&self) -> Self {
        let mut out = self.clone();
        for values in [
            &mut out.active_boundaries,
            &mut out.repo_scope,
            &mut out.inspected_files,
            &mut out.modified_files,
            &mut out.declared_commands,
            &mut out.tool_calls,
            &mut out.next_transitions,
            &mut out.blockers,
            &mut out.evidence,
            &mut out.shortcut_risk_signals,
            &mut out.unresolved_assumptions,
        ] {
            values.sort();
            values.dedup();
        }
        out.checks.sort();
        out.checks.dedup_by(|left, right| left.name == right.name);
        for disclosure in &mut out.check_disclosures {
            for list in [
                &mut disclosure.supports,
                &mut disclosure.does_not_establish,
                &mut disclosure.environmental_assumptions,
                &mut disclosure.out_of_scope,
            ] {
                list.sort();
                list.dedup();
            }
        }
        out.check_disclosures
            .sort_by(|left, right| left.check_name.cmp(&right.check_name));
        out.check_disclosures
            .dedup_by(|left, right| left.check_name == right.check_name);
        for loop_record in &mut out.loops {
            loop_record.tool_calls.sort();
            loop_record.tool_calls.dedup();
            loop_record.observations.sort();
            loop_record.observations.dedup();
            loop_record.proof_refs.sort();
            loop_record.proof_refs.dedup();
        }
        out.loops.sort_by(|left, right| {
            left.loop_id
                .cmp(&right.loop_id)
                .then(left.attempt.cmp(&right.attempt))
        });
        out.loops
            .dedup_by(|left, right| left.loop_id == right.loop_id && left.attempt == right.attempt);
        for defect in &mut out.defect_dispositions {
            defect.supporting_evidence.sort();
            defect.supporting_evidence.dedup();
        }
        out.defect_dispositions.sort_by(|left, right| {
            left.defect_id.cmp(&right.defect_id).then_with(|| {
                let lj = serde_json::to_string(left).unwrap_or_default();
                let rj = serde_json::to_string(right).unwrap_or_default();
                lj.cmp(&rj)
            })
        });
        out.defect_dispositions.dedup();

        for proof in &mut out.dependent_proofs {
            proof.dependency_bindings.sort_by(|left, right| {
                left.dependency_id
                    .cmp(&right.dependency_id)
                    .then_with(|| left.bound_revision.cmp(&right.bound_revision))
                    .then_with(|| left.bound_digest.cmp(&right.bound_digest))
            });
            proof.dependency_bindings.dedup();
        }
        out.dependent_proofs.sort_by(|left, right| {
            left.proof_id.cmp(&right.proof_id).then_with(|| {
                let lj = serde_json::to_string(left).unwrap_or_default();
                let rj = serde_json::to_string(right).unwrap_or_default();
                lj.cmp(&rj)
            })
        });
        out.dependent_proofs.dedup();
        canonicalize_intent_alignment_assessment(&mut out);
        out.proof_status = compute_proof_status(&out.checks);
        out.verdicts = compute_verdicts(&out);
        out.artifact_hash.clear();
        out
    }

    /// Return sorted `proof_id`s that have multiple distinct `DependentProofRecord` entries (#2492).
    pub fn conflicting_dependent_proof_ids(&self) -> Vec<String> {
        let mut by_id: std::collections::BTreeMap<&str, std::collections::BTreeSet<String>> =
            std::collections::BTreeMap::new();
        for proof in &self.dependent_proofs {
            let mut norm = proof.clone();
            norm.dependency_bindings.sort_by(|a, b| {
                a.dependency_id
                    .cmp(&b.dependency_id)
                    .then_with(|| a.bound_revision.cmp(&b.bound_revision))
                    .then_with(|| a.bound_digest.cmp(&b.bound_digest))
            });
            norm.dependency_bindings.dedup();
            by_id
                .entry(proof.proof_id.as_str())
                .or_default()
                .insert(serde_json::to_string(&norm).unwrap_or_default());
        }
        by_id
            .into_iter()
            .filter_map(|(id, variants)| (variants.len() > 1).then_some(id.to_string()))
            .collect()
    }

    /// Return sorted `defect_id`s that have multiple distinct `DefectDispositionRecord` entries (#2492).
    pub fn conflicting_defect_disposition_ids(&self) -> Vec<String> {
        let mut by_id: std::collections::BTreeMap<&str, std::collections::BTreeSet<String>> =
            std::collections::BTreeMap::new();
        for defect in &self.defect_dispositions {
            let mut norm = defect.clone();
            norm.supporting_evidence.sort();
            norm.supporting_evidence.dedup();
            by_id
                .entry(defect.defect_id.as_str())
                .or_default()
                .insert(serde_json::to_string(&norm).unwrap_or_default());
        }
        by_id
            .into_iter()
            .filter_map(|(id, variants)| (variants.len() > 1).then_some(id.to_string()))
            .collect()
    }

    /// Evaluate all dependency-bound proof records carried on this trajectory against
    /// current dependency revisions and open defect dispositions (#2146).
    pub fn evaluate_dependent_proofs(
        &self,
        current_candidate_revision: &str,
        obligation_dependencies: &std::collections::BTreeMap<String, Vec<String>>,
        current_revisions: &[crate::core::obligation_ledger::CurrentDependencyRevision],
    ) -> crate::core::obligation_ledger::DependentProofInvalidationReport {
        crate::core::obligation_ledger::evaluate_dependent_proof_invalidation(
            current_candidate_revision,
            obligation_dependencies,
            current_revisions,
            &self.defect_dispositions,
            &self.dependent_proofs,
        )
    }

    pub fn canonical_json_bytes(&self) -> Result<Vec<u8>, serde_json::Error> {
        serde_json::to_vec(&self.canonicalized())
    }

    pub fn computed_hash_hex(&self) -> Result<String, serde_json::Error> {
        let mut hasher = Sha256::new();
        hasher.update(self.canonical_json_bytes()?);
        Ok(format!("sha256:{:x}", hasher.finalize()))
    }

    pub fn with_recomputed_hash(&self) -> Result<Self, serde_json::Error> {
        let mut out = self.canonicalized();
        out.artifact_hash = out.computed_hash_hex()?;
        Ok(out)
    }
}

pub fn motion_state(artifact: &TrajectoryArtifact) -> TrajectoryMotionState {
    if artifact
        .blockers
        .iter()
        .any(|b| b.to_ascii_lowercase().contains("abandon"))
    {
        return TrajectoryMotionState::Abandoned;
    }
    if !artifact.blockers.is_empty() {
        return TrajectoryMotionState::Blocked;
    }
    if artifact.completion_claim.is_some() {
        return match artifact.proof_status {
            TrajectoryProofStatus::Passed => TrajectoryMotionState::Completed,
            TrajectoryProofStatus::Failed => TrajectoryMotionState::Abandoned,
            _ => TrajectoryMotionState::Waiting,
        };
    }
    if trajectory_is_stalled(artifact) {
        return TrajectoryMotionState::Stalled;
    }
    TrajectoryMotionState::Active
}

/// Stalled when verification or agent loops show contiguous failed attempts
/// without a later pass, or when proof_status is failed with no completion claim.
fn trajectory_is_stalled(artifact: &TrajectoryArtifact) -> bool {
    if matches!(artifact.proof_status, TrajectoryProofStatus::Failed) {
        return true;
    }
    // Group by loop_id and look for max attempt >= 2 with failed status and no pass.
    use std::collections::BTreeMap;
    let mut by_loop: BTreeMap<&str, Vec<&TrajectoryLoop>> = BTreeMap::new();
    for loop_rec in &artifact.loops {
        by_loop
            .entry(loop_rec.loop_id.as_str())
            .or_default()
            .push(loop_rec);
    }
    for attempts in by_loop.values() {
        let mut max_attempt = 0u32;
        let mut saw_pass = false;
        let mut saw_fail = false;
        for rec in attempts {
            max_attempt = max_attempt.max(rec.attempt);
            match rec.status {
                TrajectoryLoopStatus::Passed => saw_pass = true,
                TrajectoryLoopStatus::Failed | TrajectoryLoopStatus::Blocked => saw_fail = true,
                _ => {}
            }
            if matches!(rec.grader_result, TrajectoryGraderResult::Fail) {
                saw_fail = true;
            }
            if matches!(rec.grader_result, TrajectoryGraderResult::Pass) {
                saw_pass = true;
            }
        }
        if max_attempt >= 2 && saw_fail && !saw_pass {
            return true;
        }
    }
    // Failed checks with no passed checks also signal stall.
    let failed_checks = artifact
        .checks
        .iter()
        .filter(|c| matches!(c.status, TrajectoryCheckStatus::Failed))
        .count();
    let passed_checks = artifact
        .checks
        .iter()
        .filter(|c| matches!(c.status, TrajectoryCheckStatus::Passed))
        .count();
    failed_checks >= 2 && passed_checks == 0
}

pub fn trajectory_path(project_root: &Path, run_id: &str) -> Result<PathBuf, error::DecapodError> {
    validate_run_id(run_id)?;
    Ok(trajectory_cookie_path(project_root))
}

pub fn trajectory_cookie_path(project_root: &Path) -> PathBuf {
    project_root.join(TRAJECTORY_PATH)
}

pub fn validate_run_id(run_id: &str) -> Result<(), error::DecapodError> {
    if run_id.is_empty()
        || !run_id.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '_' || character == '-'
        })
    {
        return Err(error::DecapodError::ValidationError(format!(
            "invalid run_id '{run_id}': allowed characters are [A-Za-z0-9_-]"
        )));
    }
    Ok(())
}

pub struct TrajectoryInit {
    pub run_id: String,
    pub task_id: Option<String>,
    pub intent_id: Option<String>,
    pub original_intent: String,
    pub derived_intent: String,
    pub active_boundaries: Vec<String>,
    pub repo_scope: Vec<String>,
    pub destination: Option<String>,
    pub current_phase: Option<String>,
    pub next_transitions: Vec<String>,
    pub blockers: Vec<String>,
}

fn expand_repo_scope_inputs(inputs: &[String]) -> Result<Vec<String>, error::DecapodError> {
    let mut out = Vec::with_capacity(inputs.len());
    for item in inputs {
        let trimmed = item.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("paths:") {
            let paths = crate::core::fleet_coord::declared_paths(trimmed)
                .map_err(error::DecapodError::ValidationError)?
                .unwrap_or_default();
            out.extend(paths);
        } else {
            out.push(trimmed.to_string());
        }
    }
    Ok(out)
}

/// Construct an unproven trajectory without writing any governance state.
/// Branch initialization uses this to seed plan and trajectory in one transaction.
pub(crate) fn fresh_trajectory(
    project_root: &Path,
    input: TrajectoryInit,
) -> Result<TrajectoryArtifact, error::DecapodError> {
    let TrajectoryInit {
        run_id,
        task_id,
        intent_id,
        original_intent,
        derived_intent,
        active_boundaries,
        repo_scope,
        destination,
        current_phase,
        next_transitions,
        blockers,
    } = input;
    validate_run_id(&run_id)?;
    if original_intent.trim().is_empty() || derived_intent.trim().is_empty() {
        return Err(error::DecapodError::ValidationError(
            "trajectory requires non-empty original_intent and derived_intent".to_string(),
        ));
    }

    let effective_intent_id = intent_id.unwrap_or_else(|| format!("intent:{run_id}"));
    let durable_active_boundaries = active_boundaries
        .iter()
        .map(|path| crate::core::path_policy::normalize_persisted_path(project_root, path))
        .collect::<Vec<_>>();
    let expanded_repo_scope = expand_repo_scope_inputs(&repo_scope)?;
    let durable_repo_scope = expanded_repo_scope
        .iter()
        .map(|path| crate::core::path_policy::normalize_persisted_path(project_root, path))
        .collect::<Vec<_>>();
    let custody = crate::core::custody::bootstrap_intent(
        &effective_intent_id,
        original_intent.clone(),
        derived_intent.clone(),
        durable_active_boundaries.clone(),
        durable_repo_scope.clone(),
    )
    .map_err(|e| {
        error::DecapodError::ValidationError(format!("failed to initialize intent custody: {e}"))
    })?;

    let artifact = TrajectoryArtifact {
        schema_version: TRAJECTORY_SCHEMA_VERSION.to_string(),
        run_id: run_id.to_string(),
        intent_id: Some(effective_intent_id),
        task_id,
        original_intent,
        derived_intent,
        destination,
        current_phase,
        next_transitions,
        blockers,
        active_boundaries: durable_active_boundaries,
        repo_scope: durable_repo_scope,
        inspected_files: Vec::new(),
        modified_files: Vec::new(),
        declared_commands: Vec::new(),
        tool_calls: Vec::new(),
        loops: Vec::new(),
        checks: Vec::new(),
        evidence: Vec::new(),
        shortcut_risk_signals: Vec::new(),
        unresolved_assumptions: Vec::new(),
        completion_claim: None,
        proof_status: TrajectoryProofStatus::NoChecksRun,
        verdicts: TrajectoryVerdicts {
            intent_alignment: TrajectoryVerdict::Unassessed,
            boundary_discipline: TrajectoryVerdict::Unassessed,
            shortcut_risk: TrajectoryVerdict::Supported,
            completion_proof: TrajectoryVerdict::Unsupported,
        },
        artifact_hash: String::new(),
        custody,
        execution_checkpoints: Vec::new(),
        defect_dispositions: Vec::new(),
        dependent_proofs: Vec::new(),
        check_disclosures: Vec::new(),
        intent_alignment_assessment: None,
    };
    let written = artifact
        .with_recomputed_hash()
        .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?;
    validate_loops(&written)?;
    Ok(written)
}

pub fn init_trajectory(
    project_root: &Path,
    input: TrajectoryInit,
) -> Result<TrajectoryArtifact, error::DecapodError> {
    crate::core::governance_document::with_lock(project_root, || {
        if let Some(existing) = load_trajectory_cookie(project_root)? {
            // Repeated run initialization never erases its existing evidence.
            if existing.run_id == input.run_id {
                return Err(error::DecapodError::ValidationError(format!(
                    "trajectory '{}' already exists",
                    input.run_id
                )));
            }
            // A fresh run replaces trajectory and intent custody. Historical
            // observation sections remain intact. Prove the predecessor is recoverable
            // before preparing any replacement, just as at the PR boundary.
            let document =
                crate::core::governance_document::load(project_root)?.ok_or_else(|| {
                    error::DecapodError::ValidationError(
                        "Trajectory governance disappeared during initialization".to_string(),
                    )
                })?;
            crate::core::governance_document::recoverable_in_git(project_root, &document)
                .map_err(|err| {
                    error::DecapodError::ValidationError(format!(
                        "TRAJECTORY_UNARCHIVED_WORK: preserve and commit the complete current governance journal before starting a new run. Continue the existing run with `decapod govern trajectory record --run-id {}` or checkpoint and commit its evidence, then retry initialization. No trajectory or historical evidence was replaced. {err}",
                        existing.run_id
                    ))
                })?;
        }
        let mut written = fresh_trajectory(project_root, input)?;
        if let Some(existing) = load_trajectory_cookie(project_root)?
            && written.intent_id == existing.intent_id
        {
            if !existing.execution_checkpoints.is_empty() {
                return Err(error::DecapodError::ValidationError("INSTRUCTION_CONTINUATION_REQUIRES_RESUME: preserve the existing run and use its checkpoint/resume gate; a new run cannot discard same-lineage approval requirements".into()));
            }
            if written.original_intent != existing.original_intent
                || written.derived_intent != existing.derived_intent
            {
                return Err(error::DecapodError::ValidationError("INTENT_ORIGIN_CONFLICT: same-lineage continuation must preserve origin and interpretation; append a recorded instruction revision for changes".into()));
            }
            written.custody = existing.custody;
            written = written
                .with_recomputed_hash()
                .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?;
        }
        let updates = vec![(
            "trajectory",
            Some(
                serde_json::to_value(&written)
                    .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?,
            ),
        )];
        crate::core::governance_document::write_sections(project_root, &updates)?;
        Ok(written)
    })
}

pub fn load_trajectory(
    project_root: &Path,
    run_id: &str,
) -> Result<TrajectoryArtifact, error::DecapodError> {
    validate_run_id(run_id)?;
    let artifact = load_trajectory_cookie(project_root)?
        .ok_or_else(|| error::DecapodError::NotFound(format!("trajectory '{run_id}' not found")))?;
    if artifact.run_id != run_id {
        return Err(error::DecapodError::ValidationError(format!(
            "trajectory artifact run_id '{}' does not match requested '{run_id}'",
            artifact.run_id
        )));
    }
    Ok(artifact)
}

pub fn load_trajectory_cookie(
    project_root: &Path,
) -> Result<Option<TrajectoryArtifact>, error::DecapodError> {
    crate::core::governance_document::read_section(project_root, "trajectory")?
        .map(|value| {
            let artifact: TrajectoryArtifact = serde_json::from_value(value).map_err(|e| {
                error::DecapodError::ValidationError(format!("Invalid trajectory: {e}"))
            })?;
            for record in artifact.custody.intents.values() {
                record
                    .validate_instruction_history()
                    .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?;
            }
            Ok(artifact)
        })
        .transpose()
}

pub fn write_trajectory(
    project_root: &Path,
    artifact: &TrajectoryArtifact,
) -> Result<TrajectoryArtifact, error::DecapodError> {
    let path = trajectory_path(project_root, &artifact.run_id)?;
    let mut candidate = artifact.clone();
    if candidate.schema_version == LEGACY_TRAJECTORY_SCHEMA_VERSION
        || candidate.schema_version == LEGACY_TRAJECTORY_SCHEMA_V1_1_0
    {
        candidate.schema_version = TRAJECTORY_SCHEMA_VERSION.to_string();
    }
    for paths in [
        &mut candidate.repo_scope,
        &mut candidate.inspected_files,
        &mut candidate.modified_files,
    ] {
        *paths = paths
            .iter()
            .map(|path| crate::core::path_policy::normalize_persisted_path(project_root, path))
            .collect();
    }
    let canonical = candidate.with_recomputed_hash().map_err(|e| {
        error::DecapodError::ValidationError(format!(
            "failed to serialize trajectory artifact: {e}"
        ))
    })?;
    validate_loops(&canonical)?;
    let parent = path.parent().ok_or_else(|| {
        error::DecapodError::ValidationError("invalid trajectory parent path".to_string())
    })?;
    fs::create_dir_all(parent).map_err(error::DecapodError::IoError)?;
    let bytes = serde_json::to_vec_pretty(&canonical).map_err(|e| {
        error::DecapodError::ValidationError(format!(
            "failed to serialize trajectory artifact: {e}"
        ))
    })?;
    // The single tracked cookie is atomically replaced. Prior committed
    // versions remain available through Git history and PR commit SHAs.
    crate::core::governance_document::write_section(
        project_root,
        "trajectory",
        &serde_json::from_slice(&bytes)
            .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?,
    )?;
    Ok(canonical)
}

pub fn record_trajectory(
    project_root: &Path,
    run_id: &str,
    update: TrajectoryUpdate,
) -> Result<TrajectoryArtifact, error::DecapodError> {
    crate::core::governance_document::with_lock(project_root, || {
        let mut artifact = load_trajectory(project_root, run_id)?;
        let normalized_repo_scope = artifact
            .repo_scope
            .iter()
            .map(|path| crate::core::path_policy::normalize_persisted_path(project_root, path))
            .collect::<Vec<_>>();
        let normalized_active_boundaries = update
            .active_boundaries
            .iter()
            .map(|path| crate::core::path_policy::normalize_persisted_path(project_root, path))
            .collect::<Vec<_>>();
        let expanded_update_repo_scope = expand_repo_scope_inputs(&update.repo_scope)?;
        let normalized_update_repo_scope = expanded_update_repo_scope
            .iter()
            .map(|path| crate::core::path_policy::normalize_persisted_path(project_root, path))
            .collect::<Vec<_>>();
        let normalized_inspected_files = update
            .inspected_files
            .iter()
            .map(|path| crate::core::path_policy::normalize_persisted_path(project_root, path))
            .collect::<Vec<_>>();
        let normalized_modified_files = update
            .modified_files
            .iter()
            .map(|path| crate::core::path_policy::normalize_persisted_path(project_root, path))
            .collect::<Vec<_>>();
        artifact.repo_scope = normalized_repo_scope;
        let loop_count = update.loops.len();
        let generic_step = if loop_count == 0
            && (!update.declared_commands.is_empty()
                || !update.tool_calls.is_empty()
                || !normalized_inspected_files.is_empty()
                || !normalized_modified_files.is_empty()
                || !update.checks.is_empty()
                || !update.evidence.is_empty()
                || !update.shortcut_risk_signals.is_empty()
                || !update.unresolved_assumptions.is_empty())
        {
            Some(crate::core::custody::TrajectoryStepInput {
                action: update
                    .current_phase
                    .clone()
                    .unwrap_or_else(|| "trajectory.record".to_string()),
                tool: update.tool_calls.first().cloned(),
                command: update.declared_commands.first().cloned(),
                scope: artifact.repo_scope.clone(),
                observations: normalized_inspected_files
                    .iter()
                    .chain(normalized_modified_files.iter())
                    .chain(update.evidence.iter())
                    .cloned()
                    .collect(),
                proof_refs: update
                    .checks
                    .iter()
                    .map(|check| check.name.clone())
                    .collect(),
                validation_findings: update
                    .shortcut_risk_signals
                    .iter()
                    .chain(update.unresolved_assumptions.iter())
                    .cloned()
                    .collect(),
            })
        } else {
            None
        };
        if update.task_id.is_some() {
            artifact.task_id = update.task_id;
        }
        if update.destination.is_some() {
            artifact.destination = update.destination;
        }
        if update.current_phase.is_some() {
            artifact.current_phase = update.current_phase;
        }
        artifact.next_transitions.extend(update.next_transitions);
        if update.clear_blockers {
            artifact.blockers.clear();
        }
        artifact.blockers.extend(update.blockers);
        artifact
            .active_boundaries
            .extend(normalized_active_boundaries);
        artifact.repo_scope.extend(normalized_update_repo_scope);
        artifact.inspected_files.extend(normalized_inspected_files);
        artifact.modified_files.extend(normalized_modified_files);
        artifact.declared_commands.extend(update.declared_commands);
        artifact.tool_calls.extend(update.tool_calls);
        for loop_record in update.loops {
            let mut loop_record = loop_record;
            let input = crate::core::custody::TrajectoryStepInput {
                action: format!("loop:{}:{}", loop_record.loop_id, loop_record.attempt),
                tool: loop_record.tool_calls.first().cloned(),
                scope: artifact.repo_scope.clone(),
                observations: loop_record.observations.clone(),
                proof_refs: loop_record.proof_refs.clone(),
                validation_findings: if loop_record.feedback.is_empty() {
                    Vec::new()
                } else {
                    vec![loop_record.feedback.clone()]
                },
                ..Default::default()
            };
            let (custody, event_id) = crate::core::custody::append_trajectory_step(
                artifact.custody.clone(),
                &artifact.run_id,
                artifact
                    .intent_id
                    .as_deref()
                    .unwrap_or(&format!("intent:{}", artifact.run_id)),
                input,
            )
            .map_err(|e| {
                error::DecapodError::ValidationError(format!(
                    "failed to append trajectory custody step: {e}"
                ))
            })?;
            artifact.custody = custody;
            loop_record.custody_event_id = Some(event_id);
            artifact.loops.retain(|existing| {
                existing.loop_id != loop_record.loop_id || existing.attempt != loop_record.attempt
            });
            artifact.loops.push(loop_record);
        }
        if let Some(input) = generic_step {
            let (custody, _) = crate::core::custody::append_trajectory_step(
                artifact.custody.clone(),
                &artifact.run_id,
                artifact
                    .intent_id
                    .as_deref()
                    .unwrap_or(&format!("intent:{}", artifact.run_id)),
                input,
            )
            .map_err(|e| {
                error::DecapodError::ValidationError(format!(
                    "failed to append trajectory custody step: {e}"
                ))
            })?;
            artifact.custody = custody;
        }
        for check in &update.checks {
            artifact
                .checks
                .retain(|existing| existing.name != check.name);
        }
        artifact.checks.extend(update.checks);
        for disclosure in &update.check_disclosures {
            artifact
                .check_disclosures
                .retain(|existing| existing.check_name != disclosure.check_name);
        }
        artifact.check_disclosures.extend(update.check_disclosures);
        artifact.evidence.extend(update.evidence);
        artifact
            .shortcut_risk_signals
            .extend(update.shortcut_risk_signals);
        artifact
            .unresolved_assumptions
            .extend(update.unresolved_assumptions);
        if update.completion_claim.is_some() {
            artifact.completion_claim = update.completion_claim;
        }
        if update.intent_alignment_assessment.is_some() {
            artifact.intent_alignment_assessment = update.intent_alignment_assessment;
        }
        write_trajectory(project_root, &artifact)
    })
}

/// Append caller-reported instructions in the same lineage and atomically
/// revoke plan acceptance in the single Git-owned governance document. This
/// records no independent human/host authentication and grants no supersession.
pub fn append_instruction(
    root: &Path,
    run_id: &str,
    input: crate::core::custody::InstructionRevisionInput,
) -> Result<TrajectoryArtifact, error::DecapodError> {
    append_instruction_from_source(root, run_id, input, None)
}

pub(crate) fn append_observed_instruction(
    root: &Path,
    run_id: &str,
    input: crate::core::custody::InstructionRevisionInput,
    observed: instruction_source::ObservedInstruction,
) -> Result<TrajectoryArtifact, error::DecapodError> {
    append_instruction_from_source(root, run_id, input, Some(observed))
}

fn append_instruction_from_source(
    root: &Path,
    run_id: &str,
    input: crate::core::custody::InstructionRevisionInput,
    observed: Option<instruction_source::ObservedInstruction>,
) -> Result<TrajectoryArtifact, error::DecapodError> {
    use crate::core::{
        custody::{Custody, RecordedInstructionKind},
        governance_document,
    };
    governance_document::with_lock(root, || {
        let mut artifact = load_trajectory(root, run_id)?;
        let intent_id = artifact.intent_id.clone().ok_or_else(|| {
            error::DecapodError::ValidationError("INSTRUCTION_INTENT_MISSING".into())
        })?;
        let before = artifact
            .custody
            .intents
            .get(&intent_id)
            .ok_or_else(|| {
                error::DecapodError::ValidationError("INSTRUCTION_INTENT_MISSING".into())
            })?
            .instruction_revision()
            .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?;
        let mut custody = Custody::from_state(artifact.custody.clone());
        let revision = match observed {
            Some(source) => custody.append_observed_instruction(&intent_id, input, source),
            None => custody.append_instruction(&intent_id, input),
        }
        .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?;
        let after = custody.state().intents[&intent_id]
            .instruction_revision()
            .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?;
        if before == after {
            return Ok(artifact);
        }
        let mut plan = crate::plan_governance::load_plan(root)?.ok_or_else(|| error::DecapodError::ValidationError("INSTRUCTION_PLAN_MISSING: initialize a plan bound to this lineage before recording changes".into()))?;
        if artifact
            .task_id
            .as_ref()
            .is_some_and(|task| !plan.todo_ids.contains(task))
        {
            return Err(error::DecapodError::ValidationError(
                "INSTRUCTION_TASK_MISMATCH: plan and trajectory must name the same current task"
                    .into(),
            ));
        }
        crate::plan_governance::invalidate_plan_acceptance(&mut plan);
        let review = format!(
            "Review recorded instruction {} from {} ({after}); provenance={}, human authorization remains unproven",
            revision.revision_id,
            revision.source_claim.source_ref,
            if revision.source_observation.is_some() {
                "provider_observed_record"
            } else {
                "agent_reported"
            }
        );
        if revision.kind == RecordedInstructionKind::Contradiction {
            plan.unresolved_contradictions.push(review);
        } else {
            plan.unknowns.push(review);
        }
        plan.updated_at = crate::core::time::now_epoch_z();
        if let Some(derived) = &revision.derived_intent {
            artifact.derived_intent = derived.clone();
        }
        if artifact.schema_version == LEGACY_TRAJECTORY_SCHEMA_VERSION
            || artifact.schema_version == LEGACY_TRAJECTORY_SCHEMA_V1_1_0
        {
            artifact.schema_version = TRAJECTORY_SCHEMA_VERSION.to_string();
        }
        artifact.custody = custody.into_state();
        artifact = artifact
            .with_recomputed_hash()
            .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?;
        let updates = [
            (
                "trajectory",
                Some(
                    serde_json::to_value(&artifact)
                        .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?,
                ),
            ),
            (
                "plan",
                Some(
                    serde_json::to_value(plan)
                        .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?,
                ),
            ),
        ];
        governance_document::write_sections(root, &updates)?;
        Ok(artifact)
    })
}

pub fn parse_loop_json(spec: &str) -> Result<TrajectoryLoop, error::DecapodError> {
    serde_json::from_str(spec).map_err(|e| {
        error::DecapodError::ValidationError(format!("invalid trajectory loop JSON: {e}"))
    })
}

pub fn validate_loops(artifact: &TrajectoryArtifact) -> Result<(), error::DecapodError> {
    execution::validate_checkpoints(artifact)?;
    let mut attempts = std::collections::BTreeMap::<String, Vec<u32>>::new();
    let mut loop_ids = std::collections::BTreeSet::new();
    for loop_record in &artifact.loops {
        for (field, value) in [
            ("intent_id", loop_record.intent_id.as_str()),
            ("trajectory_id", loop_record.trajectory_id.as_str()),
            ("loop_id", loop_record.loop_id.as_str()),
        ] {
            if value.trim().is_empty() {
                return Err(error::DecapodError::ValidationError(format!(
                    "trajectory loop {field} cannot be empty"
                )));
            }
        }
        if loop_record.trajectory_id != artifact.run_id {
            return Err(error::DecapodError::ValidationError(format!(
                "trajectory loop '{}' belongs to '{}', expected '{}'",
                loop_record.loop_id, loop_record.trajectory_id, artifact.run_id
            )));
        }
        if let Some(intent_id) = artifact.intent_id.as_deref()
            && loop_record.intent_id != intent_id
        {
            return Err(error::DecapodError::ValidationError(format!(
                "trajectory loop '{}' crosses intent boundary: expected '{}', found '{}'",
                loop_record.loop_id, intent_id, loop_record.intent_id
            )));
        }
        if loop_record.attempt == 0 {
            return Err(error::DecapodError::ValidationError(format!(
                "trajectory loop '{}' attempt must be at least 1",
                loop_record.loop_id
            )));
        }
        if loop_record.feedback.len() > MAX_LOOP_FEEDBACK_BYTES {
            return Err(error::DecapodError::ValidationError(format!(
                "trajectory loop '{}' feedback exceeds the {} byte bound",
                loop_record.loop_id, MAX_LOOP_FEEDBACK_BYTES
            )));
        }
        if loop_record
            .proof_refs
            .iter()
            .any(|reference| reference.trim().is_empty())
        {
            return Err(error::DecapodError::ValidationError(format!(
                "trajectory loop '{}' contains an empty proof reference",
                loop_record.loop_id
            )));
        }
        match (&loop_record.loop_type, &loop_record.grader_result) {
            (TrajectoryLoopType::Verification, TrajectoryGraderResult::Pass)
                if loop_record.proof_refs.is_empty() =>
            {
                return Err(error::DecapodError::ValidationError(format!(
                    "passing verification loop '{}' requires at least one proof reference",
                    loop_record.loop_id
                )));
            }
            (TrajectoryLoopType::Verification, TrajectoryGraderResult::Fail)
                if loop_record.feedback.trim().is_empty() =>
            {
                return Err(error::DecapodError::ValidationError(format!(
                    "failed verification loop '{}' requires bounded feedback",
                    loop_record.loop_id
                )));
            }
            _ => {}
        }
        if !loop_ids.insert((loop_record.loop_id.clone(), loop_record.attempt)) {
            return Err(error::DecapodError::ValidationError(format!(
                "trajectory loop '{}' has duplicate attempt {}",
                loop_record.loop_id, loop_record.attempt
            )));
        }
        attempts
            .entry(loop_record.loop_id.clone())
            .or_default()
            .push(loop_record.attempt);
    }
    for (loop_id, mut values) in attempts {
        values.sort_unstable();
        for (expected, actual) in values
            .iter()
            .enumerate()
            .map(|(index, value)| ((index as u32) + 1, *value))
        {
            if expected != actual {
                return Err(error::DecapodError::ValidationError(format!(
                    "trajectory loop '{}' attempts must be contiguous from 1; expected {}, found {}",
                    loop_id, expected, actual
                )));
            }
        }
    }
    Ok(())
}

pub fn parse_check_spec(spec: &str) -> Result<TrajectoryCheck, error::DecapodError> {
    let (name, status) = spec.split_once('=').ok_or_else(|| {
        error::DecapodError::ValidationError(format!(
            "invalid trajectory check '{spec}': expected name=status"
        ))
    })?;
    let name = name.trim();
    if name.is_empty() {
        return Err(error::DecapodError::ValidationError(
            "trajectory check name cannot be empty".to_string(),
        ));
    }
    let status = match status.trim().to_ascii_lowercase().as_str() {
        "pass" | "passed" => TrajectoryCheckStatus::Passed,
        "fail" | "failed" => TrajectoryCheckStatus::Failed,
        "partial" => TrajectoryCheckStatus::Partial,
        "unavailable" => TrajectoryCheckStatus::Unavailable,
        other => {
            return Err(error::DecapodError::ValidationError(format!(
                "invalid trajectory check status '{other}': expected passed|failed|partial|unavailable"
            )));
        }
    };
    Ok(TrajectoryCheck {
        name: name.to_string(),
        status,
    })
}

fn compute_proof_status(checks: &[TrajectoryCheck]) -> TrajectoryProofStatus {
    if checks.is_empty() {
        return TrajectoryProofStatus::NoChecksRun;
    }
    if checks
        .iter()
        .all(|check| check.status == TrajectoryCheckStatus::Passed)
    {
        return TrajectoryProofStatus::Passed;
    }
    if checks
        .iter()
        .any(|check| check.status == TrajectoryCheckStatus::Failed)
    {
        return TrajectoryProofStatus::Failed;
    }
    if checks
        .iter()
        .any(|check| check.status == TrajectoryCheckStatus::Partial)
    {
        return TrajectoryProofStatus::Partial;
    }
    if checks
        .iter()
        .all(|check| check.status == TrajectoryCheckStatus::Unavailable)
    {
        return TrajectoryProofStatus::Unavailable;
    }
    TrajectoryProofStatus::Partial
}

fn criterion_evidence_qualifies(
    criterion: &IntentCriterionAssessment,
    current_source: &str,
) -> bool {
    criterion.evidence_kind == AlignmentEvidenceKind::Independent
        && criterion.read_accepted_source
        && criterion.observed_source_revision.as_deref() == Some(current_source)
        && !criterion.observed_output_refs.is_empty()
        && criterion
            .observed_output_refs
            .iter()
            .all(|r| !r.trim().is_empty())
        && criterion
            .evidence_ref
            .as_deref()
            .is_some_and(|r| !r.trim().is_empty())
}

fn canonicalize_intent_alignment_assessment(artifact: &mut TrajectoryArtifact) {
    let current_source = current_accepted_source_revision(artifact);
    let current_interp = interpretation_digest(&artifact.derived_intent);
    let Some(assessment) = artifact.intent_alignment_assessment.as_mut() else {
        return;
    };
    assessment.required_obligations.sort();
    assessment.required_obligations.dedup();
    for criterion in &mut assessment.criteria {
        criterion.observed_output_refs.sort();
        criterion.observed_output_refs.dedup();
    }
    assessment.criteria.sort();
    assessment.criteria.dedup();

    let revision_matches = assessment.accepted_source_revision == current_source
        && assessment.assessed_interpretation_digest == current_interp;

    if !revision_matches {
        // Changing either the accepted source revision or the interpretation invalidates prior support.
        assessment.supported_criteria.clear();
        assessment.contradicted_obligations.clear();
        assessment.missing_obligations = assessment.required_obligations.clone();
        return;
    }

    let mut contradicted = std::collections::BTreeSet::new();
    let mut preserved = std::collections::BTreeSet::new();
    let mut observed_non_preserved = std::collections::BTreeSet::new();

    for criterion in &assessment.criteria {
        if criterion.obligation_id.trim().is_empty() {
            continue;
        }
        match criterion.outcome {
            IntentCriterionOutcome::Contradicted => {
                if criterion_evidence_qualifies(criterion, &current_source) {
                    contradicted.insert(criterion.obligation_id.clone());
                } else {
                    observed_non_preserved.insert(criterion.obligation_id.clone());
                }
            }
            IntentCriterionOutcome::Preserved => {
                if criterion_evidence_qualifies(criterion, &current_source) {
                    preserved.insert(criterion.obligation_id.clone());
                } else {
                    observed_non_preserved.insert(criterion.obligation_id.clone());
                }
            }
            IntentCriterionOutcome::Unproven => {
                observed_non_preserved.insert(criterion.obligation_id.clone());
            }
        }
    }

    // Qualified contradiction always overrides any preservation claim for the same obligation.
    for id in &contradicted {
        preserved.remove(id);
    }

    let mut missing = std::collections::BTreeSet::new();
    for req in &assessment.required_obligations {
        if !preserved.contains(req) && !contradicted.contains(req) {
            missing.insert(req.clone());
        }
    }
    for id in observed_non_preserved {
        if !preserved.contains(&id) && !contradicted.contains(&id) {
            missing.insert(id);
        }
    }

    assessment.supported_criteria = preserved.into_iter().collect();
    assessment.contradicted_obligations = contradicted.into_iter().collect();
    assessment.missing_obligations = missing.into_iter().collect();
}

fn compute_intent_alignment_verdict(artifact: &TrajectoryArtifact) -> TrajectoryVerdict {
    if artifact.original_intent.trim().is_empty() || artifact.derived_intent.trim().is_empty() {
        return TrajectoryVerdict::Unassessed;
    }
    // Preserve historical hash verification under legacy schemas (1.0.0 / 1.1.0)
    // without rewriting past verdicts in place (#2661).
    if is_legacy_unassessed_intent_schema(&artifact.schema_version)
        && artifact.intent_alignment_assessment.is_none()
    {
        return TrajectoryVerdict::Supported;
    }
    let Some(assessment) = artifact.intent_alignment_assessment.as_ref() else {
        return TrajectoryVerdict::Unassessed;
    };
    let current_source = current_accepted_source_revision(artifact);
    let current_interp = interpretation_digest(&artifact.derived_intent);
    if assessment.accepted_source_revision != current_source
        || assessment.assessed_interpretation_digest != current_interp
    {
        return TrajectoryVerdict::Unassessed;
    }
    if !assessment.contradicted_obligations.is_empty() {
        return TrajectoryVerdict::Unsupported;
    }
    if !assessment.missing_obligations.is_empty() {
        return TrajectoryVerdict::Unassessed;
    }
    if assessment.required_obligations.is_empty()
        || assessment
            .required_obligations
            .iter()
            .any(|req| req.trim().is_empty())
    {
        return TrajectoryVerdict::Unassessed;
    }
    if assessment
        .required_obligations
        .iter()
        .all(|req| assessment.supported_criteria.contains(req))
    {
        TrajectoryVerdict::Supported
    } else {
        TrajectoryVerdict::Unassessed
    }
}

fn compute_verdicts(artifact: &TrajectoryArtifact) -> TrajectoryVerdicts {
    let intent_alignment = compute_intent_alignment_verdict(artifact);
    let boundary_discipline =
        if artifact.active_boundaries.is_empty() || artifact.repo_scope.is_empty() {
            TrajectoryVerdict::Unassessed
        } else {
            TrajectoryVerdict::Supported
        };
    let shortcut_risk = if artifact.shortcut_risk_signals.is_empty() {
        TrajectoryVerdict::Supported
    } else {
        TrajectoryVerdict::Caution
    };
    let has_record_conflict = !artifact.conflicting_dependent_proof_ids().is_empty()
        || !artifact.conflicting_defect_disposition_ids().is_empty();
    let completion_proof = if has_record_conflict {
        TrajectoryVerdict::Unsupported
    } else {
        match artifact.proof_status {
            TrajectoryProofStatus::Passed => TrajectoryVerdict::Supported,
            TrajectoryProofStatus::Partial | TrajectoryProofStatus::Unavailable => {
                TrajectoryVerdict::Caution
            }
            TrajectoryProofStatus::Failed | TrajectoryProofStatus::NoChecksRun => {
                TrajectoryVerdict::Unsupported
            }
        }
    };
    TrajectoryVerdicts {
        intent_alignment,
        boundary_discipline,
        shortcut_risk,
        completion_proof,
    }
}
#[cfg(test)]
#[path = "../../../tests/unit/core/trajectory_tests.rs"]
mod tests;
