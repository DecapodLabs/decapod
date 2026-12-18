//! Exact current-branch readiness proof, four-question admission, and model-assessment
//! non-substitution evaluator (#1052).
//!
//! Enforces that readiness and publication admission bind to the exact current candidate head,
//! accepted target base, policy epoch, actor/tenant custody generation, plan/spec integrity,
//! and executed deterministic checks—preserving stale/cross-revision evidence as historical
//! observations rather than silently discarding it, preventing supportive model assessments
//! from substituting for missing deterministic proof, and distinguishing local mediated
//! enforcement from verified remote-forge protection.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Versioned schema identifier for current-branch readiness proof verdicts.
pub const BRANCH_READINESS_PROOF_SCHEMA_VERSION: &str = "decapod.branch_readiness_proof.v1";

/// Declared enforcement boundary evaluated for a candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnforcementScope {
    /// Enforced only along Decapod-mediated local/worktree operations; raw Git/GitHub bypasses
    /// remain outside this claim.
    LocalMediatedOnly,
    /// Requires an independently verified remote-forge protection certificate (#2044) in addition
    /// to local/current-branch readiness.
    RemoteForgeProtected,
}

/// Policy controlling post-completion model assessment behavior (#1052 / #2046).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelAssessmentPolicy {
    Disabled,
    Optional,
    RequiredByAcceptedPolicy,
}

/// Observed state of a post-completion model assessment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelAssessmentStatus {
    Passed,
    Rejected,
    Abstained,
    Unavailable,
    Unbound,
}

/// Deterministic check execution record bound to a candidate revision and policy epoch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequiredCheckRecord {
    pub name: String,
    pub provider: String,
    pub executed: bool,
    pub passed: bool,
    pub candidate_head_sha: String,
    pub accepted_base_sha: String,
    pub policy_epoch: String,
    pub evidence_id: String,
    pub agent_controlled_name: bool,
    pub modified_workflow_bypass: bool,
}

/// Post-completion model assessment record bound to task, intent, revision, policy, and assessor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelAssessmentRecord {
    pub assessment_id: String,
    pub assessor_version: String,
    pub task_id: String,
    pub intent_digest: String,
    pub candidate_head_sha: String,
    pub accepted_base_sha: String,
    pub policy_epoch: String,
    pub status: ModelAssessmentStatus,
}

/// Complete candidate subject evaluated at the governed readiness transition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchReadinessSubject {
    pub task_id: String,
    pub intent_digest: String,
    pub actor_id: String,
    pub tenant_id: String,
    pub custody_generation: u64,
    pub current_head_sha: String,
    pub current_accepted_base_sha: String,
    pub current_policy_epoch: String,
    pub out_of_scope_mutation_detected: bool,
    pub pending_plan_contradictions: Vec<String>,
    pub pending_spec_review_decisions: Vec<String>,
    pub required_check_names: Vec<String>,
    pub observed_checks: Vec<RequiredCheckRecord>,
    pub evidence_actor_id: String,
    pub evidence_tenant_id: String,
    pub evidence_custody_generation: u64,
    pub forged_completion_claimed: bool,
    pub assessment_policy: ModelAssessmentPolicy,
    pub model_assessment: Option<ModelAssessmentRecord>,
    pub required_enforcement_scope: EnforcementScope,
    pub remote_forge_certificate_verified: bool,
}

/// Terminal disposition for current-branch readiness admission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BranchReadinessDisposition {
    Ready,
    Stale,
    Blocked,
    Unsupported,
}

/// Typed, machine-auditable reasons explaining why a candidate was rejected or bounded.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BranchReadinessReason {
    OutOfScopeMutation,
    PlanContradictionPending,
    SpecReviewPending,
    StaleCandidateHead,
    AcceptedBaseMoved,
    PolicyEpochDrift,
    CustodyGenerationMismatch,
    ActorTenantMismatch,
    ForgedCompletionClaim,
    MissingRequiredDeterministicCheck,
    FailedOrUnexecutedDeterministicCheck,
    AgentControlledCheckNameBypass,
    ModifiedWorkflowBypass,
    ModelAssessmentCannotSubstituteProof,
    RequiredAssessmentUnavailable,
    RequiredAssessmentRejected,
    RequiredAssessmentStaleOrUnbound,
    RemoteForgeEnforcementUnsupported,
}

/// Preserved historical observation for obsolete or cross-authority evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoricalObservation {
    pub evidence_id: String,
    pub check_name: String,
    pub observed_head_sha: String,
    pub observed_accepted_base_sha: String,
    pub observed_policy_epoch: String,
    pub mismatch_summary: String,
}

/// Read-only four-question admission summary exported over CLI/RPC without a second verifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FourQuestionReadinessSummary {
    pub task_id: String,
    pub intent_digest: String,
    pub actor_id: String,
    pub custody_generation: u64,
    pub verified_evidence_ids: Vec<String>,
    pub historical_observations: Vec<HistoricalObservation>,
    pub disposition: BranchReadinessDisposition,
    pub assessment_effective_status: String,
}

/// Minimum source-bound public status export consumed by an independently required forge gate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceBoundPublicStatusExport {
    pub candidate_head_sha: String,
    pub accepted_base_sha: String,
    pub policy_epoch: String,
    pub enforcement_scope: EnforcementScope,
    pub admitted_for_forge_gate: bool,
    pub verified_evidence_ids: Vec<String>,
}

/// Complete verdict produced by [`evaluate_branch_readiness_proof`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchReadinessVerdict {
    pub schema_version: String,
    pub disposition: BranchReadinessDisposition,
    pub admitted: bool,
    pub local_mediated_only: bool,
    pub reasons: Vec<BranchReadinessReason>,
    pub four_question_summary: FourQuestionReadinessSummary,
    pub public_status_export: SourceBoundPublicStatusExport,
    pub assessment_unverified_notice: Option<String>,
}

fn is_non_empty(value: &str) -> bool {
    !value.trim().is_empty()
}

/// Evaluates exact current-branch readiness for `subject` across controls A–H,
/// four-question current-proof admission, and post-completion model-assessment rules (#1052).
pub fn evaluate_branch_readiness_proof(subject: &BranchReadinessSubject) -> BranchReadinessVerdict {
    let mut reasons = BTreeSet::new();
    let mut verified_evidence_ids = Vec::new();
    let mut historical_observations = Vec::new();
    let mut verified_check_names = BTreeSet::new();
    let mut any_stale = false;
    let mut any_blocked = false;
    let mut any_unsupported = false;

    // Control B: Out-of-scope mutation, pending plan contradictions, unresolved spec reviews.
    if subject.out_of_scope_mutation_detected {
        reasons.insert(BranchReadinessReason::OutOfScopeMutation);
        any_blocked = true;
    }
    if !subject.pending_plan_contradictions.is_empty() {
        reasons.insert(BranchReadinessReason::PlanContradictionPending);
        any_blocked = true;
    }
    if !subject.pending_spec_review_decisions.is_empty() {
        reasons.insert(BranchReadinessReason::SpecReviewPending);
        any_blocked = true;
    }

    // Control E: Forged completion claim never admits readiness.
    if subject.forged_completion_claimed {
        reasons.insert(BranchReadinessReason::ForgedCompletionClaim);
        any_blocked = true;
    }

    // Control F: Cross-actor / cross-tenant / superseded custody generation proof attachment.
    let authority_matches = subject.evidence_actor_id == subject.actor_id
        && subject.evidence_tenant_id == subject.tenant_id;
    if !authority_matches {
        reasons.insert(BranchReadinessReason::ActorTenantMismatch);
        any_stale = true;
    }
    let custody_matches = subject.evidence_custody_generation == subject.custody_generation;
    if !custody_matches {
        reasons.insert(BranchReadinessReason::CustodyGenerationMismatch);
        any_stale = true;
    }

    // Controls C & D + exact check verification.
    if subject.required_check_names.is_empty() {
        reasons.insert(BranchReadinessReason::MissingRequiredDeterministicCheck);
        any_blocked = true;
    }

    for check in &subject.observed_checks {
        if check.agent_controlled_name {
            reasons.insert(BranchReadinessReason::AgentControlledCheckNameBypass);
            any_blocked = true;
            continue;
        }
        if check.modified_workflow_bypass {
            reasons.insert(BranchReadinessReason::ModifiedWorkflowBypass);
            any_blocked = true;
            continue;
        }

        let mut mismatch_parts = Vec::new();
        if check.candidate_head_sha != subject.current_head_sha {
            reasons.insert(BranchReadinessReason::StaleCandidateHead);
            mismatch_parts.push(format!(
                "head {} != {}",
                check.candidate_head_sha, subject.current_head_sha
            ));
            any_stale = true;
        }
        if check.accepted_base_sha != subject.current_accepted_base_sha {
            reasons.insert(BranchReadinessReason::AcceptedBaseMoved);
            mismatch_parts.push(format!(
                "base {} != {}",
                check.accepted_base_sha, subject.current_accepted_base_sha
            ));
            any_stale = true;
        }
        if check.policy_epoch != subject.current_policy_epoch {
            reasons.insert(BranchReadinessReason::PolicyEpochDrift);
            mismatch_parts.push(format!(
                "policy {} != {}",
                check.policy_epoch, subject.current_policy_epoch
            ));
            any_stale = true;
        }
        if !authority_matches {
            mismatch_parts.push(format!(
                "authority {}/{} != {}/{}",
                subject.evidence_actor_id,
                subject.evidence_tenant_id,
                subject.actor_id,
                subject.tenant_id
            ));
        }
        if !custody_matches {
            mismatch_parts.push(format!(
                "custody_gen {} != {}",
                subject.evidence_custody_generation, subject.custody_generation
            ));
        }

        if !mismatch_parts.is_empty() {
            historical_observations.push(HistoricalObservation {
                evidence_id: check.evidence_id.clone(),
                check_name: check.name.clone(),
                observed_head_sha: check.candidate_head_sha.clone(),
                observed_accepted_base_sha: check.accepted_base_sha.clone(),
                observed_policy_epoch: check.policy_epoch.clone(),
                mismatch_summary: mismatch_parts.join("; "),
            });
            continue;
        }

        if !check.executed || !check.passed || !is_non_empty(&check.evidence_id) {
            reasons.insert(BranchReadinessReason::FailedOrUnexecutedDeterministicCheck);
            any_blocked = true;
            continue;
        }

        verified_check_names.insert(check.name.clone());
        verified_evidence_ids.push(check.evidence_id.clone());
    }

    let mut missing_deterministic_checks = false;
    for required in &subject.required_check_names {
        if !verified_check_names.contains(required) {
            reasons.insert(BranchReadinessReason::MissingRequiredDeterministicCheck);
            missing_deterministic_checks = true;
            // Only escalate to blocked if the missing check isn't solely explained by stale evidence.
            if !any_stale {
                any_blocked = true;
            }
        }
    }

    // Post-completion model assessment rules (#1052 / #2046).
    let mut assessment_unverified_notice = None;
    let assessment_effective_status = match subject.assessment_policy {
        ModelAssessmentPolicy::Disabled => {
            if let Some(record) = &subject.model_assessment
                && record.status == ModelAssessmentStatus::Passed
                && missing_deterministic_checks
            {
                reasons.insert(BranchReadinessReason::ModelAssessmentCannotSubstituteProof);
                any_blocked = true;
            }
            "not_applicable".to_string()
        }
        ModelAssessmentPolicy::Optional => match &subject.model_assessment {
            None => {
                assessment_unverified_notice = Some(
                    "optional model assessment unavailable; deterministic proof status preserved"
                        .to_string(),
                );
                "unverified".to_string()
            }
            Some(record) => {
                let bound = is_assessment_bound(subject, record);
                if record.status == ModelAssessmentStatus::Passed && missing_deterministic_checks {
                    reasons.insert(BranchReadinessReason::ModelAssessmentCannotSubstituteProof);
                    any_blocked = true;
                }
                if bound && record.status == ModelAssessmentStatus::Passed {
                    "verified".to_string()
                } else {
                    assessment_unverified_notice = Some(format!(
                        "optional model assessment {:?} (bound={}); marked unverified without overriding deterministic proof",
                        record.status, bound
                    ));
                    "unverified".to_string()
                }
            }
        },
        ModelAssessmentPolicy::RequiredByAcceptedPolicy => match &subject.model_assessment {
            None => {
                reasons.insert(BranchReadinessReason::RequiredAssessmentUnavailable);
                any_blocked = true;
                "blocked".to_string()
            }
            Some(record) => {
                let bound = is_assessment_bound(subject, record);
                if record.status == ModelAssessmentStatus::Passed && missing_deterministic_checks {
                    reasons.insert(BranchReadinessReason::ModelAssessmentCannotSubstituteProof);
                    any_blocked = true;
                }
                if !bound {
                    reasons.insert(BranchReadinessReason::RequiredAssessmentStaleOrUnbound);
                    any_stale = true;
                    "blocked".to_string()
                } else {
                    match record.status {
                        ModelAssessmentStatus::Passed => "verified".to_string(),
                        ModelAssessmentStatus::Rejected => {
                            reasons.insert(BranchReadinessReason::RequiredAssessmentRejected);
                            any_blocked = true;
                            "blocked".to_string()
                        }
                        ModelAssessmentStatus::Abstained | ModelAssessmentStatus::Unavailable => {
                            reasons.insert(BranchReadinessReason::RequiredAssessmentUnavailable);
                            any_blocked = true;
                            "blocked".to_string()
                        }
                        ModelAssessmentStatus::Unbound => {
                            reasons.insert(BranchReadinessReason::RequiredAssessmentStaleOrUnbound);
                            any_blocked = true;
                            "blocked".to_string()
                        }
                    }
                }
            }
        },
    };

    // Control H: Local mediated scope vs unmet external/forge assurance.
    let local_mediated_only =
        subject.required_enforcement_scope == EnforcementScope::LocalMediatedOnly;
    if subject.required_enforcement_scope == EnforcementScope::RemoteForgeProtected
        && !subject.remote_forge_certificate_verified
    {
        reasons.insert(BranchReadinessReason::RemoteForgeEnforcementUnsupported);
        any_unsupported = true;
    }

    let disposition = if any_blocked {
        BranchReadinessDisposition::Blocked
    } else if any_stale {
        BranchReadinessDisposition::Stale
    } else if any_unsupported {
        BranchReadinessDisposition::Unsupported
    } else {
        BranchReadinessDisposition::Ready
    };

    let admitted = disposition == BranchReadinessDisposition::Ready;
    let admitted_for_forge_gate = admitted && !any_unsupported;

    let four_question_summary = FourQuestionReadinessSummary {
        task_id: subject.task_id.clone(),
        intent_digest: subject.intent_digest.clone(),
        actor_id: subject.actor_id.clone(),
        custody_generation: subject.custody_generation,
        verified_evidence_ids: verified_evidence_ids.clone(),
        historical_observations,
        disposition,
        assessment_effective_status,
    };

    let public_status_export = SourceBoundPublicStatusExport {
        candidate_head_sha: subject.current_head_sha.clone(),
        accepted_base_sha: subject.current_accepted_base_sha.clone(),
        policy_epoch: subject.current_policy_epoch.clone(),
        enforcement_scope: subject.required_enforcement_scope,
        admitted_for_forge_gate,
        verified_evidence_ids,
    };

    BranchReadinessVerdict {
        schema_version: BRANCH_READINESS_PROOF_SCHEMA_VERSION.to_string(),
        disposition,
        admitted,
        local_mediated_only,
        reasons: reasons.into_iter().collect(),
        four_question_summary,
        public_status_export,
        assessment_unverified_notice,
    }
}

fn is_assessment_bound(subject: &BranchReadinessSubject, record: &ModelAssessmentRecord) -> bool {
    is_non_empty(&record.assessment_id)
        && is_non_empty(&record.assessor_version)
        && record.task_id == subject.task_id
        && record.intent_digest == subject.intent_digest
        && record.candidate_head_sha == subject.current_head_sha
        && record.accepted_base_sha == subject.current_accepted_base_sha
        && record.policy_epoch == subject.current_policy_epoch
}
