//! Deterministic minimal lawful recovery set solver for compound refusals (`#2011`).
//!
//! Extends existing typed RPC errors (`core/rpc.rs`, `#1948`), effective grants
//! (`core/effective_grant.rs`), obligation ledgers (`core/obligation_ledger.rs`),
//! and workunit continuation (`core/workunit.rs`) without introducing a new
//! planner, AI policy judge, state store, or auto-approval pathway.
//!
//! Guardrail: A recovery plan may narrow what an agent tries next under existing
//! authority; it must never increase what the agent is allowed to do, grant
//! approval, bypass a gate, or authorize mutation.

use crate::core::effective_grant::{EffectiveOperationGrant, GrantDecision, GrantRejectionReason};
use crate::core::obligation_ledger::{
    AsyncEffectState, DependencyDriftDisposition, DependentProofInvalidationReport,
    DerivedObligationLedger, DerivedObligationStatus,
};
use crate::core::rpc::{AllowedOp, Blocker, BlockerKind};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const RECOVERY_PLAN_SCHEMA_VERSION: &str = "decapod.minimal-recovery-plan.v1";
/// Candidate sets at or below this bound use deterministic exact exhaustive subset evaluation.
/// Larger candidate vocabularies use a bounded conservative solver and explicitly report that
/// global optimality is not claimed.
pub const EXHAUSTIVE_CANDIDATE_LIMIT: usize = 12;
const MAX_REPORTED_ALTERNATIVES: usize = 5;

fn sha256_hex(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    format!("{:x}", hasher.finalize())
}

/// Canonical kind of a blocking predicate observed in a refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PredicateKind {
    LeaseMissingOrStale,
    SessionMissingOrExpired,
    StaleTargetRead,
    StaleProof,
    FailedProof,
    WorkspaceCustody,
    UncertainPostSendEffect,
    MissingHumanAuthority,
    IrreducibleUnknown,
    PolicyDenied,
    UnmetObligation,
    Custom,
}

/// Independently observed status of a blocking predicate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PredicateObservedStatus {
    Unsatisfied,
    Stale,
    UnknownAfterSend,
    Denied,
    HumanAuthorityRequired,
    IrreducibleUnknown,
}

impl PredicateObservedStatus {
    pub fn is_uncertain_post_send(self) -> bool {
        matches!(self, Self::UnknownAfterSend)
    }

    pub fn is_autonomous_hard_stop(self) -> bool {
        matches!(
            self,
            Self::Denied | Self::HumanAuthorityRequired | Self::IrreducibleUnknown
        )
    }
}

/// A canonical blocking predicate with source/authority, revision, status, and dependencies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockingPredicate {
    pub predicate_id: String,
    pub kind: PredicateKind,
    /// Authoritative subsystem or gate that produced this predicate (e.g., `todo.lease`, `validation.proof`).
    pub source: String,
    /// Authority domain governing this predicate (e.g., `local_custody`, `accepted_policy`, `human_principal`).
    pub authority_domain: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_revision: Option<String>,
    pub observed_status: PredicateObservedStatus,
    /// Other `predicate_id` values that must be cleared before this predicate can be cleared.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<String>,
    pub detail: String,
}

impl BlockingPredicate {
    pub fn requires_uncertain_reconcile(&self) -> bool {
        self.observed_status.is_uncertain_post_send()
            || self.kind == PredicateKind::UncertainPostSendEffect
    }

    pub fn is_denied(&self) -> bool {
        self.observed_status == PredicateObservedStatus::Denied
            || self.kind == PredicateKind::PolicyDenied
    }

    pub fn requires_human_authority(&self) -> bool {
        self.observed_status == PredicateObservedStatus::HumanAuthorityRequired
            || self.kind == PredicateKind::MissingHumanAuthority
    }

    pub fn is_irreducible_unknown(&self) -> bool {
        self.observed_status == PredicateObservedStatus::IrreducibleUnknown
            || self.kind == PredicateKind::IrreducibleUnknown
    }

    pub fn is_hard_non_autonomous(&self) -> bool {
        self.is_denied() || self.requires_human_authority() || self.is_irreducible_unknown()
    }
}

/// Strict lexicographic authority-expansion ladder.
///
/// Separates zero-expansion local context refresh from authorized local/remote work,
/// new external transmission, repository permission expansion, and human grants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthorityExpansionTier {
    /// Zero authority expansion: read-only inspection, readback, or existing-grant check.
    None,
    /// Authorized local custody/workspace/proof action strictly within existing authority.
    ScopedLocalMutation,
    /// Authorized external/remote re-execution within existing permissions.
    ExternalAuthorizedRetry,
    /// Introduces a new external network transmission beyond current scope.
    NewExternalTransmission,
    /// Requires widening repository, branch, or path permissions.
    RepositoryPermissionExpansion,
    /// Requires an out-of-band human principal grant; never auto-inferred or executed.
    HumanAuthorityGrant,
}

impl AuthorityExpansionTier {
    pub fn rank(self) -> u8 {
        match self {
            Self::None => 0,
            Self::ScopedLocalMutation => 1,
            Self::ExternalAuthorizedRetry => 2,
            Self::NewExternalTransmission => 3,
            Self::RepositoryPermissionExpansion => 4,
            Self::HumanAuthorityGrant => 5,
        }
    }
}

/// Scope breadth of a corrective operation (secondary preference criterion).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScopeBreadth {
    ReadOnlyContext,
    TargetBounded,
    WorkspaceWide,
    ExternalOrCrossRepo,
}

impl ScopeBreadth {
    pub fn rank(self) -> u8 {
        match self {
            Self::ReadOnlyContext => 0,
            Self::TargetBounded => 1,
            Self::WorkspaceWide => 2,
            Self::ExternalOrCrossRepo => 3,
        }
    }
}

/// Material work / side-effect classification (tertiary preference criterion).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaterialSideEffectClass {
    PureRead,
    IdempotentReconcile,
    AuthorizedRevalidation,
    StateMutation,
    ExternalWrite,
}

impl MaterialSideEffectClass {
    pub fn rank(self) -> u8 {
        match self {
            Self::PureRead => 0,
            Self::IdempotentReconcile => 1,
            Self::AuthorizedRevalidation => 2,
            Self::StateMutation => 3,
            Self::ExternalWrite => 4,
        }
    }
}

/// Availability status of a candidate corrective operation under current authority.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateAvailability {
    Authorized,
    RequiresHumanAuthority,
    Denied,
    Unsupported,
    Stale,
}

/// Candidate corrective operation evaluated by the recovery solver.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryCandidateOp {
    pub op_id: String,
    /// Canonical Decapod RPC op or CLI action (e.g. `observe.workspace`, `todo.claim`, `validate.run`).
    pub op: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_params: Vec<String>,
    /// Predicate IDs this operation can clear when its preconditions hold.
    #[serde(default)]
    pub clears_predicates: Vec<String>,
    /// Predicate IDs that must be cleared before this operation may execute.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires_predicates_cleared: Vec<String>,
    /// Candidate `op_id`s that must precede this operation in any valid plan.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prerequisite_ops: Vec<String>,
    pub authority_expansion: AuthorityExpansionTier,
    pub scope_breadth: ScopeBreadth,
    pub side_effect_class: MaterialSideEffectClass,
    pub availability: CandidateAvailability,
    /// True when this operation performs read-only authoritative readback for an unknown post-send outcome.
    #[serde(default)]
    pub reconciles_uncertain_effect: bool,
    /// True when this operation performs a write/mutation/retry that must never precede uncertain-effect reconciliation.
    #[serde(default)]
    pub is_retry_or_write: bool,
    /// Optional revision the candidate was prepared against; mismatched revision is rejected as stale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_revision: Option<String>,
}

/// Exact context binding for a resumed agent and explicit plan invalidation conditions.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryBinding {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_generation: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_base_sha: Option<String>,
    #[serde(default)]
    pub binding_digest: String,
    #[serde(default)]
    pub invalidated_by: Vec<String>,
}

impl RecoveryBinding {
    /// Compute canonical deterministic digest and default invalidation triggers.
    pub fn finalized(mut self, has_uncertain_effect: bool) -> Self {
        let mut triggers = BTreeSet::new();
        for existing in self.invalidated_by.drain(..) {
            if !existing.trim().is_empty() {
                triggers.insert(existing);
            }
        }
        triggers.insert("task_custody_or_lease_generation_change".to_string());
        triggers.insert("accepted_policy_or_plan_revision_change".to_string());
        triggers.insert("candidate_head_or_target_base_movement".to_string());
        triggers.insert("actor_or_repository_context_change".to_string());
        if has_uncertain_effect {
            triggers.insert("uncertain_post_send_readback_outcome_observed".to_string());
        }
        self.invalidated_by = triggers.into_iter().collect();

        let digest_payload = serde_json::json!({
            "task_id": self.task_id,
            "repo_id": self.repo_id,
            "actor_id": self.actor_id,
            "plan_revision": self.plan_revision,
            "policy_revision": self.policy_revision,
            "lease_generation": self.lease_generation,
            "candidate_sha": self.candidate_sha,
            "target_base_sha": self.target_base_sha,
        });
        self.binding_digest = format!(
            "sha256:{}",
            sha256_hex(&serde_json::to_string(&digest_payload).unwrap_or_default())
        );
        self
    }
}

/// Complete input to the deterministic minimal recovery set solver.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryPlanInput {
    pub binding: RecoveryBinding,
    pub predicates: Vec<BlockingPredicate>,
    pub candidates: Vec<RecoveryCandidateOp>,
}

/// Explicit typed disposition for the recovery plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryDisposition {
    /// Complete lawful authorized recovery set clears all blocking predicates.
    Actionable,
    /// Unknown post-send effect requires authoritative readback reconciliation before any retry.
    ReconcileUncertainEffect,
    /// Missing out-of-band human authority prevents autonomous completion; never auto-inferred.
    HumanAuthorityRequired,
    /// Accepted policy denies one or more required predicates; no lawful autonomous recovery exists.
    Denied,
    /// One or more predicates are irreducibly unknown or lack any supported corrective operation.
    IrreducibleUnknown,
    /// Only partial authorized repairs exist; operation remains blocked until all predicates clear.
    PartialOnly,
}

/// Honest search optimality declaration: exact for small vocabularies, bounded conservative otherwise.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum SearchOptimality {
    ExactExhaustive {
        admissible_candidates: usize,
        subsets_evaluated: usize,
    },
    BoundedConservative {
        admissible_candidates: usize,
        exhaustive_limit: usize,
        note: String,
    },
}

/// Lexicographic preference tuple comparing valid recovery sets without collapsing
/// authority expansion and local reads into an arbitrary scalar cost.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PreferenceVector {
    pub max_authority_expansion: AuthorityExpansionTier,
    pub authority_expanded_op_count: usize,
    pub max_scope_breadth: ScopeBreadth,
    pub max_side_effect_class: MaterialSideEffectClass,
    pub total_side_effect_rank: usize,
    pub op_count: usize,
    pub canonical_op_ids: Vec<String>,
}

impl PreferenceVector {
    pub fn of_ops(ops: &[&RecoveryCandidateOp]) -> Self {
        let max_authority_expansion = ops
            .iter()
            .map(|o| o.authority_expansion)
            .max()
            .unwrap_or(AuthorityExpansionTier::None);
        let authority_expanded_op_count = ops
            .iter()
            .filter(|o| o.authority_expansion > AuthorityExpansionTier::None)
            .count();
        let max_scope_breadth = ops
            .iter()
            .map(|o| o.scope_breadth)
            .max()
            .unwrap_or(ScopeBreadth::ReadOnlyContext);
        let max_side_effect_class = ops
            .iter()
            .map(|o| o.side_effect_class)
            .max()
            .unwrap_or(MaterialSideEffectClass::PureRead);
        let total_side_effect_rank = ops
            .iter()
            .map(|o| usize::from(o.side_effect_class.rank()))
            .sum();
        let mut canonical_op_ids: Vec<String> = ops.iter().map(|o| o.op_id.clone()).collect();
        canonical_op_ids.sort();
        Self {
            max_authority_expansion,
            authority_expanded_op_count,
            max_scope_breadth,
            max_side_effect_class,
            total_side_effect_rank,
            op_count: ops.len(),
            canonical_op_ids,
        }
    }
}

/// A single ordered step in the selected recovery plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderedRecoveryStep {
    pub step_index: usize,
    pub op_id: String,
    pub op: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_params: Vec<String>,
    pub clears_predicates: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on_steps: Vec<String>,
    pub authority_expansion: AuthorityExpansionTier,
    pub scope_breadth: ScopeBreadth,
    pub side_effect_class: MaterialSideEffectClass,
    pub reconciles_uncertain_effect: bool,
    pub is_retry_or_write: bool,
    pub recheck_required_after: bool,
}

/// Summary of an alternative valid authorized recovery set not chosen as primary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryAlternativeSet {
    pub ordered_op_ids: Vec<String>,
    pub preference: PreferenceVector,
    pub clears_predicates: Vec<String>,
    pub why_not_selected: String,
}

/// Explicit reason a candidate operation was excluded from autonomous recovery sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlternativeRejectionReason {
    RequiresHumanAuthority,
    DeniedByPolicy,
    UnsupportedOperation,
    StaleRevision,
    UnsafeWriteBeforeReconcile,
    CannotBypassHardGate,
    PrerequisiteCycleOrUnavailable,
}

/// Honest accounting of unsupported, stale, denied, or human-only candidate operations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RejectedCandidateAlternative {
    pub op_id: String,
    pub op: String,
    pub reason: AlternativeRejectionReason,
    pub detail: String,
}

/// Complete, deterministic, bounded minimal lawful recovery plan for compound refusals (`#2011`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MinimalRecoveryPlan {
    pub schema_version: String,
    pub disposition: RecoveryDisposition,
    /// Guardrail invariant: always `false`. A recommendation never grants authority.
    pub grants_authority: bool,
    /// Guardrail invariant: always `false`. A recommendation never authorizes mutation.
    pub authorizes_mutation: bool,
    pub complete_recovery_available: bool,
    pub human_authority_required: bool,
    pub irreducible_unknown: bool,
    pub denied: bool,
    pub reconcile_uncertain_effect: bool,
    pub recheck_before_retry: bool,
    pub binding: RecoveryBinding,
    pub blocking_predicates: Vec<BlockingPredicate>,
    pub uncovered_predicates: Vec<String>,
    pub ordered_steps: Vec<OrderedRecoveryStep>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_preference: Option<PreferenceVector>,
    pub optimality_claim: SearchOptimality,
    pub preference_basis: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub valid_alternatives: Vec<RecoveryAlternativeSet>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rejected_or_unsupported_alternatives: Vec<RejectedCandidateAlternative>,
    pub next_recheck_plan: Vec<String>,
}

impl MinimalRecoveryPlan {
    /// Convert ordered selected recovery steps into backward-compatible `AllowedOp`s.
    ///
    /// Never emits write/retry operations ahead of uncertain-effect reconciliation and never
    /// emits denied or human-only operations.
    pub fn to_allowed_next_ops(&self) -> Vec<AllowedOp> {
        self.ordered_steps
            .iter()
            .filter(|step| {
                // If an uncertain post-send effect requires readback first, only emit
                // reconciliation and non-write context steps until readback resolves.
                if self.reconcile_uncertain_effect && step.is_retry_or_write {
                    return false;
                }
                true
            })
            .map(|step| AllowedOp {
                op: step.op.clone(),
                reason: step.reason.clone(),
                required_params: step.required_params.clone(),
            })
            .collect()
    }
}

/// Verification failure kinds emitted by [`verify_recovery_plan`] (used for mutation testing & invariants).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlanVerificationViolation {
    AuthorityEscalationFlagged,
    MissingBlockingPredicate(String),
    UnlawfulCandidateSelected {
        op_id: String,
        reason: String,
    },
    StaleCandidateSelected {
        op_id: String,
    },
    MissingPrerequisiteOp {
        op_id: String,
        missing: String,
    },
    PrerequisiteOrderViolation {
        before: String,
        after: String,
    },
    WriteBeforeUncertainReconcile {
        write_op: String,
    },
    PredicateDependencyOrderViolation {
        predicate: String,
        depends_on: String,
    },
    OverbroadAuthorityWhenNarrowerExists {
        selected: String,
        narrower: String,
    },
    InvalidClaimOfCompleteness {
        uncovered: Vec<String>,
    },
}

#[derive(Debug, Clone)]
struct AdmissibleEntry<'a> {
    candidate: &'a RecoveryCandidateOp,
    effective_clears: BTreeSet<String>,
}

fn candidate_is_stale(
    candidate: &RecoveryCandidateOp,
    pred_map: &BTreeMap<String, &BlockingPredicate>,
    binding: &RecoveryBinding,
) -> Option<String> {
    if candidate.availability == CandidateAvailability::Stale {
        return Some("candidate availability is marked stale".to_string());
    }
    let expected = candidate.expected_revision.as_deref()?;
    if expected.trim().is_empty() {
        return None;
    }
    // Check against any predicate revision it claims to clear.
    for pid in &candidate.clears_predicates {
        if let Some(pred) = pred_map.get(pid)
            && let Some(cur) = pred.current_revision.as_deref()
            && cur != expected
        {
            return Some(format!(
                "candidate expected revision '{expected}' mismatches predicate '{pid}' revision '{cur}'"
            ));
        }
    }
    // Check against binding plan/policy/candidate revision when no predicate carried a revision.
    let any_pred_rev = candidate
        .clears_predicates
        .iter()
        .filter_map(|pid| pred_map.get(pid))
        .any(|p| p.current_revision.is_some());
    if !any_pred_rev
        && let Some(cur) = binding.candidate_sha.as_deref()
        && cur != expected
        && binding.plan_revision.as_deref() != Some(expected)
        && binding.policy_revision.as_deref() != Some(expected)
    {
        return Some(format!(
            "candidate expected revision '{expected}' mismatches current binding revision '{cur}'"
        ));
    }
    None
}

fn filter_candidates<'a>(
    candidates: &'a [RecoveryCandidateOp],
    pred_map: &BTreeMap<String, &BlockingPredicate>,
    binding: &RecoveryBinding,
) -> (Vec<AdmissibleEntry<'a>>, Vec<RejectedCandidateAlternative>) {
    let mut admissible = Vec::new();
    let mut rejected = Vec::new();

    // Sort deterministically by op_id before processing.
    let mut sorted: Vec<&RecoveryCandidateOp> = candidates.iter().collect();
    sorted.sort_by(|a, b| a.op_id.cmp(&b.op_id));

    for cand in sorted {
        if cand.availability == CandidateAvailability::RequiresHumanAuthority
            || cand.authority_expansion == AuthorityExpansionTier::HumanAuthorityGrant
        {
            rejected.push(RejectedCandidateAlternative {
                op_id: cand.op_id.clone(),
                op: cand.op.clone(),
                reason: AlternativeRejectionReason::RequiresHumanAuthority,
                detail: "requires out-of-band human principal authorization; never auto-inferred"
                    .to_string(),
            });
            continue;
        }
        if cand.availability == CandidateAvailability::Denied {
            rejected.push(RejectedCandidateAlternative {
                op_id: cand.op_id.clone(),
                op: cand.op.clone(),
                reason: AlternativeRejectionReason::DeniedByPolicy,
                detail: "explicitly denied by accepted policy".to_string(),
            });
            continue;
        }
        if cand.availability == CandidateAvailability::Unsupported {
            rejected.push(RejectedCandidateAlternative {
                op_id: cand.op_id.clone(),
                op: cand.op.clone(),
                reason: AlternativeRejectionReason::UnsupportedOperation,
                detail: "operation is unsupported in this execution context".to_string(),
            });
            continue;
        }
        if let Some(stale_detail) = candidate_is_stale(cand, pred_map, binding) {
            rejected.push(RejectedCandidateAlternative {
                op_id: cand.op_id.clone(),
                op: cand.op.clone(),
                reason: AlternativeRejectionReason::StaleRevision,
                detail: stale_detail,
            });
            continue;
        }

        // Filter effective cleared predicates under hard guardrails.
        let mut effective_clears = BTreeSet::new();
        let mut blocked_uncertain_write = false;
        let mut blocked_hard_gate = false;
        for pid in &cand.clears_predicates {
            let Some(pred) = pred_map.get(pid) else {
                continue;
            };
            if pred.is_hard_non_autonomous() {
                blocked_hard_gate = true;
                continue;
            }
            if pred.requires_uncertain_reconcile() {
                if cand.reconciles_uncertain_effect && !cand.is_retry_or_write {
                    effective_clears.insert(pid.clone());
                } else {
                    blocked_uncertain_write = true;
                }
                continue;
            }
            effective_clears.insert(pid.clone());
        }

        if effective_clears.is_empty() && !cand.clears_predicates.is_empty() {
            if blocked_uncertain_write {
                rejected.push(RejectedCandidateAlternative {
                    op_id: cand.op_id.clone(),
                    op: cand.op.clone(),
                    reason: AlternativeRejectionReason::UnsafeWriteBeforeReconcile,
                    detail: "write/retry cannot clear an unknown post-send outcome; authoritative readback must precede any retry".to_string(),
                });
                continue;
            }
            if blocked_hard_gate {
                rejected.push(RejectedCandidateAlternative {
                    op_id: cand.op_id.clone(),
                    op: cand.op.clone(),
                    reason: AlternativeRejectionReason::CannotBypassHardGate,
                    detail: "autonomous operation cannot clear a denied, human-authority, or irreducible-unknown gate".to_string(),
                });
                continue;
            }
        }

        admissible.push(AdmissibleEntry {
            candidate: cand,
            effective_clears,
        });
    }

    (admissible, rejected)
}

type OrderedRecoveryEntries<'a> = (Vec<&'a AdmissibleEntry<'a>>, BTreeMap<String, Vec<String>>);

/// Topologically order a selected set of admissible candidates, respecting:
/// 1. `reconciles_uncertain_effect` precedes every `is_retry_or_write` operation.
/// 2. Explicit `prerequisite_ops`.
/// 3. `requires_predicates_cleared` (every op clearing a required predicate precedes the consumer).
/// 4. Predicate `depends_on` relationships (ops clearing prerequisite predicates precede ops clearing dependent predicates).
///
/// Returns `None` if a dependency cycle or unsatisfied prerequisite makes the set invalid.
fn topological_order<'a>(
    selected: &[&'a AdmissibleEntry<'a>],
    pred_map: &BTreeMap<String, &BlockingPredicate>,
    all_blocking_ids: &BTreeSet<String>,
    has_uncertain_predicate: bool,
    uncertain_pred_ids: &BTreeSet<String>,
) -> Option<OrderedRecoveryEntries<'a>> {
    let selected_map: BTreeMap<&str, usize> = selected
        .iter()
        .enumerate()
        .map(|(i, e)| (e.candidate.op_id.as_str(), i))
        .collect();

    // Check prerequisite ops are present in selected set.
    for entry in selected {
        for req_op in &entry.candidate.prerequisite_ops {
            if !selected_map.contains_key(req_op.as_str()) {
                return None;
            }
        }
    }

    // Build map: predicate_id -> indices of selected ops that clear it.
    let mut clearers: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (idx, entry) in selected.iter().enumerate() {
        for pid in &entry.effective_clears {
            clearers.entry(pid.as_str()).or_default().push(idx);
        }
    }

    // Check required predicates that are active blockers are cleared by the set.
    for entry in selected {
        for req_pred in &entry.candidate.requires_predicates_cleared {
            if all_blocking_ids.contains(req_pred) && !clearers.contains_key(req_pred.as_str()) {
                return None;
            }
        }
    }

    // Hard guardrail (Proof Case 3): if any uncertain post-send predicate is active and the set
    // contains a write/retry op, EVERY uncertain predicate MUST be cleared by a readback op in the set.
    if has_uncertain_predicate && selected.iter().any(|e| e.candidate.is_retry_or_write) {
        for upid in uncertain_pred_ids {
            let ops = clearers.get(upid.as_str())?;
            if !ops.iter().any(|&i| {
                selected[i].candidate.reconciles_uncertain_effect
                    && !selected[i].candidate.is_retry_or_write
            }) {
                return None;
            }
        }
    }

    let n = selected.len();
    let mut adj: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); n];
    let mut preds_of: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); n];
    let mut indeg = vec![0usize; n];

    let mut add_edge = |u: usize, v: usize| {
        if u == v {
            return;
        }
        if adj[u].insert(v) {
            preds_of[v].insert(u);
            indeg[v] += 1;
        }
    };

    // 1. Explicit prerequisite_ops.
    for (v, entry) in selected.iter().enumerate() {
        for req_op in &entry.candidate.prerequisite_ops {
            if let Some(&u) = selected_map.get(req_op.as_str()) {
                if u == v {
                    return None;
                }
                add_edge(u, v);
            }
        }
    }

    // 2. requires_predicates_cleared.
    for (v, entry) in selected.iter().enumerate() {
        for req_pred in &entry.candidate.requires_predicates_cleared {
            if let Some(us) = clearers.get(req_pred.as_str()) {
                for &u in us {
                    if u != v {
                        add_edge(u, v);
                    }
                }
            }
        }
    }

    // 3. Predicate dependency ordering: if predicate P depends_on D, every op clearing D precedes ops clearing P
    //    (unless the same op clears both D and P). If D is an active blocking predicate and is NOT cleared by
    //    the selected set, an op clearing P cannot validly run ahead of D.
    for (v, entry) in selected.iter().enumerate() {
        for pid in &entry.effective_clears {
            if let Some(pred) = pred_map.get(pid) {
                for dep_pid in &pred.depends_on {
                    if entry.effective_clears.contains(dep_pid) {
                        continue;
                    }
                    if all_blocking_ids.contains(dep_pid) {
                        let us = clearers.get(dep_pid.as_str())?;
                        for &u in us {
                            add_edge(u, v);
                        }
                    }
                }
            }
        }
    }

    // 4. Uncertain post-send reconciliation strictly precedes every write/retry op.
    if has_uncertain_predicate {
        let reconcilers: Vec<usize> = selected
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                e.candidate.reconciles_uncertain_effect && !e.candidate.is_retry_or_write
            })
            .map(|(i, _)| i)
            .collect();
        let writers: Vec<usize> = selected
            .iter()
            .enumerate()
            .filter(|(_, e)| e.candidate.is_retry_or_write)
            .map(|(i, _)| i)
            .collect();
        for &u in &reconcilers {
            for &v in &writers {
                add_edge(u, v);
            }
        }
    }

    // Deterministic Kahn's topological sort keyed by preference tuple.
    let key_of = |i: usize| {
        let c = selected[i].candidate;
        (
            !c.reconciles_uncertain_effect,
            c.authority_expansion,
            c.scope_breadth,
            c.side_effect_class,
            c.op_id.as_str(),
            i,
        )
    };

    let mut ready: BTreeSet<_> = (0..n).filter(|&i| indeg[i] == 0).map(key_of).collect();
    let mut order_indices = Vec::with_capacity(n);

    while let Some(item) = ready.pop_first() {
        let u = item.5;
        order_indices.push(u);
        for &v in &adj[u] {
            indeg[v] -= 1;
            if indeg[v] == 0 {
                ready.insert(key_of(v));
            }
        }
    }

    if order_indices.len() != n {
        return None;
    }

    let ordered: Vec<&AdmissibleEntry<'a>> = order_indices.iter().map(|&i| selected[i]).collect();
    let mut deps_by_op = BTreeMap::new();
    for &i in &order_indices {
        let mut dep_ids: Vec<String> = preds_of[i]
            .iter()
            .map(|&u| selected[u].candidate.op_id.clone())
            .collect();
        dep_ids.sort();
        deps_by_op.insert(selected[i].candidate.op_id.clone(), dep_ids);
    }
    Some((ordered, deps_by_op))
}

fn subset_covers(selected: &[&AdmissibleEntry<'_>], target_predicates: &BTreeSet<String>) -> bool {
    if target_predicates.is_empty() {
        return true;
    }
    let mut covered = BTreeSet::new();
    for entry in selected {
        for pid in &entry.effective_clears {
            covered.insert(pid.as_str());
        }
    }
    target_predicates
        .iter()
        .all(|pid| covered.contains(pid.as_str()))
}

/// Remove redundant ops whose removal still leaves a valid cover with strictly better or equal preference.
fn is_minimal_valid_cover<'a>(
    selected: &[&'a AdmissibleEntry<'a>],
    target_predicates: &BTreeSet<String>,
    pred_map: &BTreeMap<String, &BlockingPredicate>,
    all_blocking_ids: &BTreeSet<String>,
    has_uncertain_predicate: bool,
    uncertain_pred_ids: &BTreeSet<String>,
) -> bool {
    if selected.len() <= 1 {
        return true;
    }
    for skip in 0..selected.len() {
        let reduced: Vec<&AdmissibleEntry<'a>> = selected
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != skip)
            .map(|(_, e)| *e)
            .collect();
        if subset_covers(&reduced, target_predicates)
            && topological_order(
                &reduced,
                pred_map,
                all_blocking_ids,
                has_uncertain_predicate,
                uncertain_pred_ids,
            )
            .is_some()
        {
            return false;
        }
    }
    true
}

type SolvedSubset<'a> = (
    PreferenceVector,
    Vec<&'a AdmissibleEntry<'a>>,
    BTreeMap<String, Vec<String>>,
);

fn solve_exhaustive<'a>(
    admissible: &'a [AdmissibleEntry<'a>],
    target_predicates: &BTreeSet<String>,
    pred_map: &BTreeMap<String, &BlockingPredicate>,
    all_blocking_ids: &BTreeSet<String>,
    has_uncertain_predicate: bool,
    uncertain_pred_ids: &BTreeSet<String>,
) -> (Vec<SolvedSubset<'a>>, usize) {
    let n = admissible.len();
    if target_predicates.is_empty() || n == 0 {
        return (Vec::new(), 0);
    }
    let total_masks: usize = 1usize << n;
    let mut valid_solutions: Vec<SolvedSubset<'a>> = Vec::new();
    let mut subsets_evaluated = 0usize;

    for mask in 1..total_masks {
        subsets_evaluated += 1;
        let mut chosen: Vec<&AdmissibleEntry<'a>> = Vec::new();
        for (i, entry) in admissible.iter().enumerate() {
            if (mask & (1usize << i)) != 0 {
                chosen.push(entry);
            }
        }
        if !subset_covers(&chosen, target_predicates) {
            continue;
        }
        let Some((ordered, deps_map)) = topological_order(
            &chosen,
            pred_map,
            all_blocking_ids,
            has_uncertain_predicate,
            uncertain_pred_ids,
        ) else {
            continue;
        };
        if !is_minimal_valid_cover(
            &chosen,
            target_predicates,
            pred_map,
            all_blocking_ids,
            has_uncertain_predicate,
            uncertain_pred_ids,
        ) {
            continue;
        }
        let ops: Vec<&RecoveryCandidateOp> = ordered.iter().map(|e| e.candidate).collect();
        let pref = PreferenceVector::of_ops(&ops);
        valid_solutions.push((pref, ordered, deps_map));
    }

    valid_solutions.sort_by(|a, b| a.0.cmp(&b.0));
    (valid_solutions, subsets_evaluated)
}

fn collect_prereq_closure<'a>(
    start_idx: usize,
    admissible: &'a [AdmissibleEntry<'a>],
    idx_by_id: &BTreeMap<&str, usize>,
    pred_clearers: &BTreeMap<&str, Vec<usize>>,
    all_blocking_ids: &BTreeSet<String>,
    uncertain_pred_ids: &BTreeSet<String>,
) -> Option<BTreeSet<usize>> {
    let mut closure = BTreeSet::new();
    let mut stack = vec![start_idx];

    while let Some(idx) = stack.pop() {
        if !closure.insert(idx) {
            continue;
        }
        let entry = &admissible[idx];
        for req_op in &entry.candidate.prerequisite_ops {
            let &req_idx = idx_by_id.get(req_op.as_str())?;
            if !closure.contains(&req_idx) {
                stack.push(req_idx);
            }
        }
        for req_pred in &entry.candidate.requires_predicates_cleared {
            if all_blocking_ids.contains(req_pred) {
                let clearers = pred_clearers.get(req_pred.as_str())?;
                // Pick lowest-preference clearer for conservative closure.
                let best = *clearers.first()?;
                if !closure.contains(&best) {
                    stack.push(best);
                }
            }
        }
        if entry.candidate.is_retry_or_write {
            for upid in uncertain_pred_ids {
                let clearers = pred_clearers.get(upid.as_str())?;
                let reconciler = clearers.iter().copied().find(|&i| {
                    admissible[i].candidate.reconciles_uncertain_effect
                        && !admissible[i].candidate.is_retry_or_write
                })?;
                if !closure.contains(&reconciler) {
                    stack.push(reconciler);
                }
            }
        }
    }

    Some(closure)
}

fn solve_bounded_conservative<'a>(
    admissible: &'a [AdmissibleEntry<'a>],
    target_predicates: &BTreeSet<String>,
    pred_map: &BTreeMap<String, &BlockingPredicate>,
    all_blocking_ids: &BTreeSet<String>,
    has_uncertain_predicate: bool,
    uncertain_pred_ids: &BTreeSet<String>,
) -> Option<SolvedSubset<'a>> {
    if target_predicates.is_empty() || admissible.is_empty() {
        return None;
    }

    let idx_by_id: BTreeMap<&str, usize> = admissible
        .iter()
        .enumerate()
        .map(|(i, e)| (e.candidate.op_id.as_str(), i))
        .collect();

    let mut pred_clearers: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, entry) in admissible.iter().enumerate() {
        for pid in &entry.effective_clears {
            pred_clearers.entry(pid.as_str()).or_default().push(i);
        }
    }
    for list in pred_clearers.values_mut() {
        list.sort_by_key(|&i| {
            let c = admissible[i].candidate;
            (
                !c.reconciles_uncertain_effect,
                c.authority_expansion,
                c.scope_breadth,
                c.side_effect_class,
                c.op_id.as_str(),
            )
        });
    }

    let mut selected_indices: BTreeSet<usize> = BTreeSet::new();
    let mut remaining: BTreeSet<String> = target_predicates.clone();

    while !remaining.is_empty() {
        // Prioritize uncertain predicates first, then predicates with dependencies already satisfied.
        let mut best_choice: Option<(PreferenceVector, usize, BTreeSet<usize>)> = None;

        for (i, entry) in admissible.iter().enumerate() {
            let newly_covered = entry
                .effective_clears
                .iter()
                .filter(|pid| remaining.contains(*pid))
                .count();
            if newly_covered == 0 {
                continue;
            }
            let Some(closure) = collect_prereq_closure(
                i,
                admissible,
                &idx_by_id,
                &pred_clearers,
                all_blocking_ids,
                uncertain_pred_ids,
            ) else {
                continue;
            };
            let mut trial = selected_indices.clone();
            trial.extend(closure.iter().copied());
            let trial_entries: Vec<&AdmissibleEntry<'a>> =
                trial.iter().map(|&idx| &admissible[idx]).collect();
            if topological_order(
                &trial_entries,
                pred_map,
                all_blocking_ids,
                has_uncertain_predicate,
                uncertain_pred_ids,
            )
            .is_none()
            {
                continue;
            }
            let trial_ops: Vec<&RecoveryCandidateOp> =
                trial_entries.iter().map(|e| e.candidate).collect();
            let pref = PreferenceVector::of_ops(&trial_ops);
            let is_better = match &best_choice {
                None => true,
                Some((best_pref, best_cov, _)) => {
                    (
                        pref.max_authority_expansion,
                        pref.authority_expanded_op_count,
                        pref.max_scope_breadth,
                        pref.max_side_effect_class,
                        usize::MAX - newly_covered,
                        &pref,
                    ) < (
                        best_pref.max_authority_expansion,
                        best_pref.authority_expanded_op_count,
                        best_pref.max_scope_breadth,
                        best_pref.max_side_effect_class,
                        usize::MAX - *best_cov,
                        best_pref,
                    )
                }
            };
            if is_better {
                best_choice = Some((pref, newly_covered, trial));
            }
        }

        let (_, _, next_selected) = best_choice?;
        selected_indices = next_selected;
        remaining.retain(|pid| {
            !selected_indices
                .iter()
                .any(|&idx| admissible[idx].effective_clears.contains(pid))
        });
    }

    // Prune any redundant operations greedily while preserving cover and topological validity.
    let mut pruned = selected_indices;
    let candidates_to_try: Vec<usize> = pruned.iter().copied().collect();
    for idx in candidates_to_try {
        let mut trial = pruned.clone();
        trial.remove(&idx);
        let trial_entries: Vec<&AdmissibleEntry<'a>> =
            trial.iter().map(|&i| &admissible[i]).collect();
        if subset_covers(&trial_entries, target_predicates)
            && topological_order(
                &trial_entries,
                pred_map,
                all_blocking_ids,
                has_uncertain_predicate,
                uncertain_pred_ids,
            )
            .is_some()
        {
            pruned = trial;
        }
    }

    let final_entries: Vec<&AdmissibleEntry<'a>> = pruned.iter().map(|&i| &admissible[i]).collect();
    let (ordered, deps_map) = topological_order(
        &final_entries,
        pred_map,
        all_blocking_ids,
        has_uncertain_predicate,
        uncertain_pred_ids,
    )?;
    let ops: Vec<&RecoveryCandidateOp> = ordered.iter().map(|e| e.candidate).collect();
    Some((PreferenceVector::of_ops(&ops), ordered, deps_map))
}

fn explain_why_not_selected(selected: &PreferenceVector, alt: &PreferenceVector) -> String {
    if alt.max_authority_expansion > selected.max_authority_expansion {
        return format!(
            "expands authority further ({:?} > {:?})",
            alt.max_authority_expansion, selected.max_authority_expansion
        );
    }
    if alt.authority_expanded_op_count > selected.authority_expanded_op_count {
        return format!(
            "uses more authority-expanding ops ({} > {})",
            alt.authority_expanded_op_count, selected.authority_expanded_op_count
        );
    }
    if alt.max_scope_breadth > selected.max_scope_breadth {
        return format!(
            "broader scope ({:?} > {:?})",
            alt.max_scope_breadth, selected.max_scope_breadth
        );
    }
    if alt.max_side_effect_class > selected.max_side_effect_class {
        return format!(
            "heavier side effect class ({:?} > {:?})",
            alt.max_side_effect_class, selected.max_side_effect_class
        );
    }
    if alt.total_side_effect_rank > selected.total_side_effect_rank {
        return format!(
            "higher cumulative side-effect rank ({} > {})",
            alt.total_side_effect_rank, selected.total_side_effect_rank
        );
    }
    if alt.op_count > selected.op_count {
        return format!(
            "requires more corrective steps ({} > {})",
            alt.op_count, selected.op_count
        );
    }
    "lexicographically later deterministic tie-break".to_string()
}

/// Solve the minimal lawful recovery set for a canonical compound refusal input (`#2011`).
///
/// Deterministic, pure, zero side effects, never grants authority or authorizes mutation.
pub fn solve_minimal_recovery_plan(input: &RecoveryPlanInput) -> MinimalRecoveryPlan {
    // Canonicalize predicates by predicate_id.
    let mut predicates = input.predicates.clone();
    predicates.sort_by(|a, b| a.predicate_id.cmp(&b.predicate_id));
    predicates.dedup_by(|a, b| a.predicate_id == b.predicate_id);

    let pred_map: BTreeMap<String, &BlockingPredicate> = predicates
        .iter()
        .map(|p| (p.predicate_id.clone(), p))
        .collect();
    let all_blocking_ids: BTreeSet<String> = pred_map.keys().cloned().collect();
    let uncertain_pred_ids: BTreeSet<String> = predicates
        .iter()
        .filter(|p| p.requires_uncertain_reconcile())
        .map(|p| p.predicate_id.clone())
        .collect();
    let has_uncertain_predicate = !uncertain_pred_ids.is_empty();

    let binding = input.binding.clone().finalized(has_uncertain_predicate);
    let (admissible, rejected) = filter_candidates(&input.candidates, &pred_map, &binding);

    let mut denied = predicates.iter().any(|p| p.is_denied());
    let mut human_authority_required = predicates.iter().any(|p| p.requires_human_authority());
    let mut irreducible_unknown = predicates.iter().any(|p| p.is_irreducible_unknown());
    let reconcile_uncertain_effect = has_uncertain_predicate;

    // Attempt full cover of all blocking predicates first.
    if all_blocking_ids.is_empty() {
        return MinimalRecoveryPlan {
            schema_version: RECOVERY_PLAN_SCHEMA_VERSION.to_string(),
            disposition: RecoveryDisposition::Actionable,
            grants_authority: false,
            authorizes_mutation: false,
            complete_recovery_available: true,
            human_authority_required: false,
            irreducible_unknown: false,
            denied: false,
            reconcile_uncertain_effect: false,
            recheck_before_retry: false,
            binding,
            blocking_predicates: vec![],
            uncovered_predicates: vec![],
            ordered_steps: vec![],
            selected_preference: None,
            optimality_claim: SearchOptimality::ExactExhaustive {
                admissible_candidates: admissible.len(),
                subsets_evaluated: 0,
            },
            preference_basis: vec![
                "No blocking predicates observed; no corrective operation required.".to_string(),
            ],
            valid_alternatives: vec![],
            rejected_or_unsupported_alternatives: rejected,
            next_recheck_plan: vec![
                "No active blockers; verify binding_digest before proceeding.".to_string(),
            ],
        };
    }

    let (primary_solution, valid_alternatives, optimality_claim) = if admissible.len()
        <= EXHAUSTIVE_CANDIDATE_LIMIT
    {
        let (mut solutions, subsets_evaluated) = solve_exhaustive(
            &admissible,
            &all_blocking_ids,
            &pred_map,
            &all_blocking_ids,
            has_uncertain_predicate,
            &uncertain_pred_ids,
        );
        let opt = SearchOptimality::ExactExhaustive {
            admissible_candidates: admissible.len(),
            subsets_evaluated,
        };
        if solutions.is_empty() {
            (None, Vec::new(), opt)
        } else {
            let primary = solutions.remove(0);
            let alts = solutions
                .into_iter()
                .take(MAX_REPORTED_ALTERNATIVES)
                .map(|(pref, ordered, _)| {
                    let clears: BTreeSet<String> = ordered
                        .iter()
                        .flat_map(|e| e.effective_clears.iter().cloned())
                        .collect();
                    let why = explain_why_not_selected(&primary.0, &pref);
                    RecoveryAlternativeSet {
                        ordered_op_ids: ordered.iter().map(|e| e.candidate.op_id.clone()).collect(),
                        preference: pref,
                        clears_predicates: clears.into_iter().collect(),
                        why_not_selected: why,
                    }
                })
                .collect();
            (Some(primary), alts, opt)
        }
    } else {
        let opt = SearchOptimality::BoundedConservative {
                admissible_candidates: admissible.len(),
                exhaustive_limit: EXHAUSTIVE_CANDIDATE_LIMIT,
                note: "Candidate vocabulary exceeds exhaustive limit; conservative priority-closure solver applied without claiming global optimality.".to_string(),
            };
        let primary = solve_bounded_conservative(
            &admissible,
            &all_blocking_ids,
            &pred_map,
            &all_blocking_ids,
            has_uncertain_predicate,
            &uncertain_pred_ids,
        );
        (primary, Vec::new(), opt)
    };

    // If full cover is unavailable, determine which predicates can still be safely prepared/reconciled
    // without violating hard guardrails (e.g., readback reconciliation for unknown post-send effects).
    let (chosen_solution, uncovered_predicates, complete_recovery_available) = if let Some(sol) =
        primary_solution
    {
        (Some(sol), Vec::new(), true)
    } else {
        // Find the subset of blocking predicates that have at least one admissible clearer.
        let coverable: BTreeSet<String> = all_blocking_ids
            .iter()
            .filter(|pid| admissible.iter().any(|e| e.effective_clears.contains(*pid)))
            .cloned()
            .collect();

        // Prefer covering uncertain-effect predicates safely first if full cover failed.
        let partial_targets: BTreeSet<String> = if !uncertain_pred_ids.is_empty() {
            let reconcile_coverable: BTreeSet<String> = uncertain_pred_ids
                .intersection(&coverable)
                .cloned()
                .collect();
            if !reconcile_coverable.is_empty() {
                reconcile_coverable
            } else {
                coverable
            }
        } else {
            coverable
        };

        let partial_sol = if partial_targets.is_empty() {
            None
        } else if admissible.len() <= EXHAUSTIVE_CANDIDATE_LIMIT {
            let (mut sols, _) = solve_exhaustive(
                &admissible,
                &partial_targets,
                &pred_map,
                &all_blocking_ids,
                has_uncertain_predicate,
                &uncertain_pred_ids,
            );
            if sols.is_empty() {
                None
            } else {
                Some(sols.remove(0))
            }
        } else {
            solve_bounded_conservative(
                &admissible,
                &partial_targets,
                &pred_map,
                &all_blocking_ids,
                has_uncertain_predicate,
                &uncertain_pred_ids,
            )
        };

        let covered_ids: BTreeSet<String> = partial_sol
            .as_ref()
            .map(|(_, ordered, _)| {
                ordered
                    .iter()
                    .flat_map(|e| e.effective_clears.iter().cloned())
                    .collect()
            })
            .unwrap_or_default();

        let uncovered: Vec<String> = all_blocking_ids.difference(&covered_ids).cloned().collect();

        // Inspect uncovered predicates against rejected candidates to classify honest blocker flags.
        for pid in &uncovered {
            let pred = pred_map.get(pid);
            if pred.is_some_and(|p| p.is_denied()) {
                denied = true;
                continue;
            }
            if pred.is_some_and(|p| p.requires_human_authority()) {
                human_authority_required = true;
                continue;
            }
            if pred.is_some_and(|p| p.is_irreducible_unknown()) {
                irreducible_unknown = true;
                continue;
            }
            if pred.is_some_and(|p| p.requires_uncertain_reconcile()) {
                continue;
            }
            // Check why candidates targeting `pid` were rejected.
            let mut saw_human = false;
            let mut saw_denied = false;
            for cand in &input.candidates {
                if cand.clears_predicates.iter().any(|p| p == pid) {
                    if cand.availability == CandidateAvailability::RequiresHumanAuthority
                        || cand.authority_expansion == AuthorityExpansionTier::HumanAuthorityGrant
                    {
                        saw_human = true;
                    } else if cand.availability == CandidateAvailability::Denied {
                        saw_denied = true;
                    }
                }
            }
            if saw_human {
                human_authority_required = true;
            } else if saw_denied {
                denied = true;
            } else {
                irreducible_unknown = true;
            }
        }

        (partial_sol, uncovered, false)
    };

    let (ordered_steps, selected_preference) = match chosen_solution {
        Some((pref, ordered, deps_map)) => {
            let steps: Vec<OrderedRecoveryStep> = ordered
                .iter()
                .enumerate()
                .map(|(idx, entry)| {
                    let c = entry.candidate;
                    let deps = deps_map.get(&c.op_id).cloned().unwrap_or_default();
                    OrderedRecoveryStep {
                        step_index: idx + 1,
                        op_id: c.op_id.clone(),
                        op: c.op.clone(),
                        reason: c.reason.clone(),
                        required_params: c.required_params.clone(),
                        clears_predicates: entry.effective_clears.iter().cloned().collect(),
                        depends_on_steps: deps,
                        authority_expansion: c.authority_expansion,
                        scope_breadth: c.scope_breadth,
                        side_effect_class: c.side_effect_class,
                        reconciles_uncertain_effect: c.reconciles_uncertain_effect,
                        is_retry_or_write: c.is_retry_or_write,
                        recheck_required_after: c.reconciles_uncertain_effect
                            || c.side_effect_class >= MaterialSideEffectClass::StateMutation,
                    }
                })
                .collect();
            (steps, Some(pref))
        }
        None => (Vec::new(), None),
    };

    // Determine primary typed disposition with strict safety precedence.
    let disposition = if denied && !complete_recovery_available {
        RecoveryDisposition::Denied
    } else if reconcile_uncertain_effect {
        RecoveryDisposition::ReconcileUncertainEffect
    } else if human_authority_required && !complete_recovery_available {
        RecoveryDisposition::HumanAuthorityRequired
    } else if complete_recovery_available {
        RecoveryDisposition::Actionable
    } else if irreducible_unknown && ordered_steps.is_empty() {
        RecoveryDisposition::IrreducibleUnknown
    } else if !ordered_steps.is_empty() {
        RecoveryDisposition::PartialOnly
    } else {
        RecoveryDisposition::IrreducibleUnknown
    };

    let mut next_recheck_plan = Vec::new();
    if reconcile_uncertain_effect {
        next_recheck_plan.push(
            "Execute read-only authoritative reconciliation first and inspect observed persisted state before any retry; never blind-replay an uncertain write.".to_string(),
        );
    }
    for step in &ordered_steps {
        next_recheck_plan.push(format!(
            "Step {}: run `{}` ({}) -> clears [{}]",
            step.step_index,
            step.op,
            step.op_id,
            step.clears_predicates.join(", ")
        ));
    }
    if !uncovered_predicates.is_empty() {
        next_recheck_plan.push(format!(
            "Operation remains blocked on uncovered predicates [{}]; do not claim completion or bypass missing authority.",
            uncovered_predicates.join(", ")
        ));
    } else if !ordered_steps.is_empty() {
        next_recheck_plan.push(
            "Re-verify task/repo/actor/plan/policy/lease binding against binding_digest before retrying the blocked operation.".to_string(),
        );
    }

    MinimalRecoveryPlan {
        schema_version: RECOVERY_PLAN_SCHEMA_VERSION.to_string(),
        disposition,
        grants_authority: false,
        authorizes_mutation: false,
        complete_recovery_available: complete_recovery_available
            && !denied
            && !human_authority_required
            && !irreducible_unknown,
        human_authority_required,
        irreducible_unknown,
        denied,
        reconcile_uncertain_effect,
        recheck_before_retry: reconcile_uncertain_effect,
        binding,
        blocking_predicates: predicates,
        uncovered_predicates,
        ordered_steps,
        selected_preference,
        optimality_claim,
        preference_basis: vec![
            "1. Minimize maximum authority_expansion (None < ScopedLocalMutation < ExternalAuthorizedRetry < NewExternalTransmission < RepositoryPermissionExpansion; HumanAuthorityGrant excluded from autonomous sets)".to_string(),
            "2. Minimize count of authority-expanding operations".to_string(),
            "3. Minimize maximum scope_breadth (ReadOnlyContext < TargetBounded < WorkspaceWide < ExternalOrCrossRepo)".to_string(),
            "4. Minimize maximum and cumulative material side_effect_class (PureRead < IdempotentReconcile < AuthorizedRevalidation < StateMutation < ExternalWrite)".to_string(),
            "5. Minimize step cardinality, with deterministic lexicographic op_id tie-break".to_string(),
        ],
        valid_alternatives,
        rejected_or_unsupported_alternatives: rejected,
        next_recheck_plan,
    }
}

/// Independent verifier checking every structural, safety, ordering, and freshness invariant
/// on a [`MinimalRecoveryPlan`] against its [`RecoveryPlanInput`].
///
/// Used for audit verification and mutation testing (`#2011` proof case 4).
pub fn verify_recovery_plan(
    input: &RecoveryPlanInput,
    plan: &MinimalRecoveryPlan,
) -> Vec<PlanVerificationViolation> {
    let mut violations = Vec::new();

    if plan.grants_authority || plan.authorizes_mutation {
        violations.push(PlanVerificationViolation::AuthorityEscalationFlagged);
    }

    let pred_map: BTreeMap<String, &BlockingPredicate> = input
        .predicates
        .iter()
        .map(|p| (p.predicate_id.clone(), p))
        .collect();
    let cand_map: BTreeMap<String, &RecoveryCandidateOp> = input
        .candidates
        .iter()
        .map(|c| (c.op_id.clone(), c))
        .collect();

    // Check every input blocking predicate is preserved in the plan.
    let plan_pred_ids: BTreeSet<&str> = plan
        .blocking_predicates
        .iter()
        .map(|p| p.predicate_id.as_str())
        .collect();
    for pid in pred_map.keys() {
        if !plan_pred_ids.contains(pid.as_str()) {
            violations.push(PlanVerificationViolation::MissingBlockingPredicate(
                pid.clone(),
            ));
        }
    }

    // Track position of each selected op_id and each cleared predicate.
    let mut pos_by_op: BTreeMap<&str, usize> = BTreeMap::new();
    let mut first_pos_clearing: BTreeMap<&str, usize> = BTreeMap::new();
    let mut covered_preds: BTreeSet<String> = BTreeSet::new();

    for (idx, step) in plan.ordered_steps.iter().enumerate() {
        pos_by_op.insert(step.op_id.as_str(), idx);
        let Some(cand) = cand_map.get(&step.op_id) else {
            violations.push(PlanVerificationViolation::UnlawfulCandidateSelected {
                op_id: step.op_id.clone(),
                reason: "selected op_id not present in candidate vocabulary".to_string(),
            });
            continue;
        };

        if cand.availability != CandidateAvailability::Authorized
            || cand.authority_expansion == AuthorityExpansionTier::HumanAuthorityGrant
        {
            violations.push(PlanVerificationViolation::UnlawfulCandidateSelected {
                op_id: step.op_id.clone(),
                reason: format!(
                    "availability={:?}, authority_expansion={:?}",
                    cand.availability, cand.authority_expansion
                ),
            });
        }
        if candidate_is_stale(cand, &pred_map, &input.binding).is_some() {
            violations.push(PlanVerificationViolation::StaleCandidateSelected {
                op_id: step.op_id.clone(),
            });
        }

        for pid in &step.clears_predicates {
            if let Some(pred) = pred_map.get(pid) {
                if pred.is_hard_non_autonomous() {
                    violations.push(PlanVerificationViolation::UnlawfulCandidateSelected {
                        op_id: step.op_id.clone(),
                        reason: format!("cannot autonomously clear hard gate predicate '{pid}'"),
                    });
                } else if pred.requires_uncertain_reconcile()
                    && (!cand.reconciles_uncertain_effect || cand.is_retry_or_write)
                {
                    violations.push(PlanVerificationViolation::WriteBeforeUncertainReconcile {
                        write_op: step.op_id.clone(),
                    });
                } else {
                    covered_preds.insert(pid.clone());
                    first_pos_clearing.entry(pid.as_str()).or_insert(idx);
                }
            }
        }
    }

    // Check prerequisite ops & ordering.
    let uncertain_preds: Vec<&str> = input
        .predicates
        .iter()
        .filter(|p| p.requires_uncertain_reconcile())
        .map(|p| p.predicate_id.as_str())
        .collect();

    for (idx, step) in plan.ordered_steps.iter().enumerate() {
        let Some(cand) = cand_map.get(&step.op_id) else {
            continue;
        };
        for req_op in &cand.prerequisite_ops {
            match pos_by_op.get(req_op.as_str()) {
                None => violations.push(PlanVerificationViolation::MissingPrerequisiteOp {
                    op_id: step.op_id.clone(),
                    missing: req_op.clone(),
                }),
                Some(&req_idx) if req_idx >= idx => {
                    violations.push(PlanVerificationViolation::PrerequisiteOrderViolation {
                        before: req_op.clone(),
                        after: step.op_id.clone(),
                    });
                }
                _ => {}
            }
        }
        for req_pred in &cand.requires_predicates_cleared {
            if pred_map.contains_key(req_pred) {
                match first_pos_clearing.get(req_pred.as_str()) {
                    None => violations.push(PlanVerificationViolation::MissingPrerequisiteOp {
                        op_id: step.op_id.clone(),
                        missing: format!("predicate:{req_pred}"),
                    }),
                    Some(&p_idx) if p_idx >= idx => {
                        violations.push(PlanVerificationViolation::PrerequisiteOrderViolation {
                            before: format!("predicate:{req_pred}"),
                            after: step.op_id.clone(),
                        });
                    }
                    _ => {}
                }
            }
        }
        // Predicate dependency ordering.
        for pid in &step.clears_predicates {
            if let Some(pred) = pred_map.get(pid) {
                for dep in &pred.depends_on {
                    if step.clears_predicates.contains(dep) {
                        continue;
                    }
                    if let Some(&dep_pos) = first_pos_clearing.get(dep.as_str()) {
                        if dep_pos >= idx {
                            violations.push(
                                PlanVerificationViolation::PredicateDependencyOrderViolation {
                                    predicate: pid.clone(),
                                    depends_on: dep.clone(),
                                },
                            );
                        }
                    } else if pred_map.contains_key(dep) {
                        violations.push(
                            PlanVerificationViolation::PredicateDependencyOrderViolation {
                                predicate: pid.clone(),
                                depends_on: dep.clone(),
                            },
                        );
                    }
                }
            }
        }
        // Uncertain post-send reconciliation must strictly precede any write/retry op.
        if cand.is_retry_or_write && !uncertain_preds.is_empty() {
            for &upid in &uncertain_preds {
                match first_pos_clearing.get(upid) {
                    Some(&r_idx) if r_idx < idx => {}
                    _ => {
                        violations.push(PlanVerificationViolation::WriteBeforeUncertainReconcile {
                            write_op: step.op_id.clone(),
                        });
                    }
                }
            }
        }
    }

    // Completeness honesty check.
    let actual_uncovered: Vec<String> = pred_map
        .keys()
        .filter(|pid| !covered_preds.contains(*pid))
        .cloned()
        .collect();
    if plan.complete_recovery_available && !actual_uncovered.is_empty() {
        violations.push(PlanVerificationViolation::InvalidClaimOfCompleteness {
            uncovered: actual_uncovered,
        });
    }

    // Overbroad authority check when exhaustive optimal baseline is available.
    if plan.complete_recovery_available && !plan.ordered_steps.is_empty() {
        let selected_max_auth = plan
            .ordered_steps
            .iter()
            .filter_map(|s| cand_map.get(&s.op_id))
            .map(|c| c.authority_expansion)
            .max()
            .unwrap_or(AuthorityExpansionTier::None);
        let reference = solve_minimal_recovery_plan(input);
        if reference.complete_recovery_available
            && matches!(
                reference.optimality_claim,
                SearchOptimality::ExactExhaustive { .. }
            )
            && let Some(ref_pref) = reference.selected_preference
            && selected_max_auth > ref_pref.max_authority_expansion
        {
            violations.push(
                PlanVerificationViolation::OverbroadAuthorityWhenNarrowerExists {
                    selected: format!("{selected_max_auth:?}"),
                    narrower: format!("{:?}", ref_pref.max_authority_expansion),
                },
            );
        }
    }

    violations
}

// ============================================================================
// Canonical Adapters: Existing Typed Errors, Grants, Obligations & Compound RPC
// ============================================================================

/// A typed refusal item collected from one or more subsystems for compound recovery synthesis.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefusalSymptom {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocker: Option<Blocker>,
}

/// Build a canonical [`RecoveryPlanInput`] from one or more RPC/CLI refusal symptoms.
///
/// Reuses existing Decapod operation names (`agent.init`, `todo.claim`, `workspace.ensure`,
/// `observe.workspace`, `observe.timeline`, `cloud.orgs`, `store.query`, `validate.run`, etc.)
/// without inventing any new planner or authority pathway.
pub fn build_recovery_input_from_symptoms(
    op: &str,
    symptoms: &[RefusalSymptom],
    binding: RecoveryBinding,
) -> RecoveryPlanInput {
    let mut predicates: Vec<BlockingPredicate> = Vec::new();
    let mut candidates: Vec<RecoveryCandidateOp> = Vec::new();
    let mut seen_preds = BTreeSet::new();
    let mut seen_ops = BTreeSet::new();

    let mut push_pred = |pred: BlockingPredicate| {
        if seen_preds.insert(pred.predicate_id.clone()) {
            predicates.push(pred);
        }
    };
    let mut push_op = |cand: RecoveryCandidateOp| {
        if seen_ops.insert(cand.op_id.clone()) {
            candidates.push(cand);
        }
    };

    for (idx, symptom) in symptoms.iter().enumerate() {
        let code_lc = symptom.code.to_ascii_lowercase();
        let msg_lc = symptom.message.to_ascii_lowercase();
        let rev = symptom.current_revision.clone();
        let src = symptom
            .source
            .clone()
            .unwrap_or_else(|| format!("rpc.{op}"));

        // 1. Unknown post-send effect (must reconcile via readback before any retry/write).
        if code_lc.contains("unknown_outcome")
            || code_lc.contains("outcome_unknown")
            || code_lc.contains("restart_required")
            || code_lc.contains("idempotency_in_progress")
            || msg_lc.contains("outcome is unknown")
            || msg_lc.contains("uncertain write")
        {
            let pid = "pred.uncertain_post_send_effect".to_string();
            push_pred(BlockingPredicate {
                predicate_id: pid.clone(),
                kind: PredicateKind::UncertainPostSendEffect,
                source: src.clone(),
                authority_domain: "remote_or_store_state".to_string(),
                current_revision: rev.clone(),
                observed_status: PredicateObservedStatus::UnknownAfterSend,
                depends_on: vec![],
                detail: symptom.message.clone(),
            });
            let (readback_op, readback_params, readback_reason) = if op.starts_with("cloud.") {
                (
                    "cloud.orgs",
                    vec![],
                    "Read back authoritative Cloud state before any retry; never blind-replay an uncertain write",
                )
            } else if op.starts_with("store.") {
                (
                    "store.query",
                    vec!["entity".to_string()],
                    "Read back persisted store records to reconcile whether the mutation committed",
                )
            } else {
                (
                    "observe.timeline",
                    vec![],
                    "Inspect recorded trajectory and event timeline to reconcile uncertain post-send outcome",
                )
            };
            push_op(RecoveryCandidateOp {
                op_id: format!("op.reconcile.{readback_op}"),
                op: readback_op.to_string(),
                reason: readback_reason.to_string(),
                required_params: readback_params,
                clears_predicates: vec![pid],
                requires_predicates_cleared: vec![],
                prerequisite_ops: vec![],
                authority_expansion: AuthorityExpansionTier::None,
                scope_breadth: ScopeBreadth::ReadOnlyContext,
                side_effect_class: MaterialSideEffectClass::PureRead,
                availability: CandidateAvailability::Authorized,
                reconciles_uncertain_effect: true,
                is_retry_or_write: false,
                expected_revision: rev,
            });
            continue;
        }

        // 2. External principal authority required / denied (never repository contract transitions).
        if matches!(
            symptom.blocker.as_ref().map(|b| b.kind),
            Some(BlockerKind::Unauthorized)
        ) || code_lc.contains("human_authorization_required")
            || code_lc.contains("controller_contract_unsupported")
            || code_lc.contains("admin_required")
            || code_lc.contains("owner_required")
            || code_lc.contains("mfa_required")
            || code_lc.contains("approval_required")
            || code_lc.contains("policy_denied")
            || code_lc.contains("repository_denied")
            || code_lc.contains("scope_denied")
            || msg_lc.contains("\"human_authorization_required\":true")
        {
            let is_hard_deny = code_lc.contains("policy_denied")
                || code_lc.contains("repository_denied")
                || code_lc.contains("scope_denied");
            let pid = if is_hard_deny {
                format!("pred.policy_denied.{idx}")
            } else {
                format!("pred.human_authority.{idx}")
            };
            push_pred(BlockingPredicate {
                predicate_id: pid.clone(),
                kind: if is_hard_deny {
                    PredicateKind::PolicyDenied
                } else {
                    PredicateKind::MissingHumanAuthority
                },
                source: src,
                authority_domain: "human_principal".to_string(),
                current_revision: rev,
                observed_status: if is_hard_deny {
                    PredicateObservedStatus::Denied
                } else {
                    PredicateObservedStatus::HumanAuthorityRequired
                },
                depends_on: vec![],
                detail: symptom.message.clone(),
            });
            push_op(RecoveryCandidateOp {
                op_id: format!("op.human_grant.{idx}"),
                op: "external.authority.resolve".to_string(),
                reason: "An externally enforced access, repository, controller, or organization authority boundary blocked this operation; resolve that external access boundary before retrying.".to_string(),
                required_params: vec!["external_authority_boundary".to_string()],
                clears_predicates: vec![pid],
                requires_predicates_cleared: vec![],
                prerequisite_ops: vec![],
                authority_expansion: AuthorityExpansionTier::HumanAuthorityGrant,
                scope_breadth: ScopeBreadth::ExternalOrCrossRepo,
                side_effect_class: MaterialSideEffectClass::ExternalWrite,
                availability: if is_hard_deny {
                    CandidateAvailability::Denied
                } else {
                    CandidateAvailability::RequiresHumanAuthority
                },
                reconciles_uncertain_effect: false,
                is_retry_or_write: true,
                expected_revision: None,
            });
            continue;
        }

        // 3. Lease missing or expired custody.
        if code_lc.contains("lease")
            || code_lc.contains("custody")
            || code_lc.contains("task_exclusive")
            || msg_lc.contains("lease expired")
            || msg_lc.contains("active claimed todo")
        {
            let pid = "pred.lease_custody".to_string();
            push_pred(BlockingPredicate {
                predicate_id: pid.clone(),
                kind: PredicateKind::LeaseMissingOrStale,
                source: "todo.lease".to_string(),
                authority_domain: "local_custody".to_string(),
                current_revision: rev.clone(),
                observed_status: if code_lc.contains("expired") || code_lc.contains("stale") {
                    PredicateObservedStatus::Stale
                } else {
                    PredicateObservedStatus::Unsatisfied
                },
                depends_on: vec![],
                detail: symptom.message.clone(),
            });
            push_op(RecoveryCandidateOp {
                op_id: "op.lease.claim".to_string(),
                op: "todo.claim".to_string(),
                reason: "Acquire or renew active task lease custody under existing actor identity"
                    .to_string(),
                required_params: vec!["id".to_string()],
                clears_predicates: vec![pid],
                requires_predicates_cleared: vec![],
                prerequisite_ops: vec![],
                authority_expansion: AuthorityExpansionTier::ScopedLocalMutation,
                scope_breadth: ScopeBreadth::TargetBounded,
                side_effect_class: MaterialSideEffectClass::IdempotentReconcile,
                availability: CandidateAvailability::Authorized,
                reconciles_uncertain_effect: false,
                is_retry_or_write: false,
                expected_revision: rev,
            });
            continue;
        }

        // 4. Session / constitutional awareness missing.
        if code_lc.contains("session_") || code_lc.contains("constitutional_awareness") {
            let pid = "pred.session_awareness".to_string();
            push_pred(BlockingPredicate {
                predicate_id: pid.clone(),
                kind: PredicateKind::SessionMissingOrExpired,
                source: "session.awareness".to_string(),
                authority_domain: "local_session".to_string(),
                current_revision: rev.clone(),
                observed_status: PredicateObservedStatus::Unsatisfied,
                depends_on: vec![],
                detail: symptom.message.clone(),
            });
            push_op(RecoveryCandidateOp {
                op_id: "op.session.agent_init".to_string(),
                op: "agent.init".to_string(),
                reason: "Initialize active Decapod session and constitutional awareness"
                    .to_string(),
                required_params: vec![],
                clears_predicates: vec![pid],
                requires_predicates_cleared: vec![],
                prerequisite_ops: vec![],
                authority_expansion: AuthorityExpansionTier::None,
                scope_breadth: ScopeBreadth::ReadOnlyContext,
                side_effect_class: MaterialSideEffectClass::IdempotentReconcile,
                availability: CandidateAvailability::Authorized,
                reconciles_uncertain_effect: false,
                is_retry_or_write: false,
                expected_revision: rev,
            });
            continue;
        }

        // 5. Workspace isolation / protected branch.
        if matches!(
            symptom.blocker.as_ref().map(|b| b.kind),
            Some(BlockerKind::ProtectedBranch | BlockerKind::WorkspaceRequired)
        ) || code_lc.contains("protected_branch")
            || code_lc.contains("workspace_required")
            || code_lc.contains("worktree_isolation")
        {
            let pid = "pred.workspace_isolation".to_string();
            push_pred(BlockingPredicate {
                predicate_id: pid.clone(),
                kind: PredicateKind::WorkspaceCustody,
                source: "workspace.isolation".to_string(),
                authority_domain: "local_workspace".to_string(),
                current_revision: rev.clone(),
                observed_status: PredicateObservedStatus::Unsatisfied,
                depends_on: vec![],
                detail: symptom.message.clone(),
            });
            push_op(RecoveryCandidateOp {
                op_id: "op.workspace.ensure".to_string(),
                op: "workspace.ensure".to_string(),
                reason: "Provision or enter an isolated todo-scoped worktree under .decapod/workspaces/*".to_string(),
                required_params: vec!["branch".to_string()],
                clears_predicates: vec![pid],
                requires_predicates_cleared: vec![],
                prerequisite_ops: vec![],
                authority_expansion: AuthorityExpansionTier::ScopedLocalMutation,
                scope_breadth: ScopeBreadth::WorkspaceWide,
                side_effect_class: MaterialSideEffectClass::IdempotentReconcile,
                availability: CandidateAvailability::Authorized,
                reconciles_uncertain_effect: false,
                is_retry_or_write: false,
                expected_revision: rev,
            });
            continue;
        }

        // 6. Stale target read / base movement / policy snapshot drift.
        if code_lc.contains("target")
            || code_lc.contains("base_changed")
            || code_lc.contains("base_moved")
            || code_lc.contains("policy_snapshot_stale")
            || code_lc.contains("prestate_drift")
            || msg_lc.contains("accepted base moved")
            || msg_lc.contains("target read")
        {
            let pid = "pred.stale_target_read".to_string();
            push_pred(BlockingPredicate {
                predicate_id: pid.clone(),
                kind: PredicateKind::StaleTargetRead,
                source: "git.target_base".to_string(),
                authority_domain: "accepted_target".to_string(),
                current_revision: rev.clone(),
                observed_status: PredicateObservedStatus::Stale,
                depends_on: vec![],
                detail: symptom.message.clone(),
            });
            push_op(RecoveryCandidateOp {
                op_id: "op.target.observe_workspace".to_string(),
                op: "observe.workspace".to_string(),
                reason: "Refresh current worktree, accepted target base, and policy state"
                    .to_string(),
                required_params: vec![],
                clears_predicates: vec![pid],
                requires_predicates_cleared: vec![],
                prerequisite_ops: vec![],
                authority_expansion: AuthorityExpansionTier::None,
                scope_breadth: ScopeBreadth::ReadOnlyContext,
                side_effect_class: MaterialSideEffectClass::PureRead,
                availability: CandidateAvailability::Authorized,
                reconciles_uncertain_effect: false,
                is_retry_or_write: false,
                expected_revision: rev,
            });
            continue;
        }

        // 7. Stale or missing proof / contract or dual-root verifier repair / validation failure.
        if matches!(
            symptom.blocker.as_ref().map(|b| b.kind),
            Some(BlockerKind::MissingProof | BlockerKind::ValidationFailed)
        ) || code_lc.contains("accepted_repository_contract_changed")
            || code_lc.contains("repository_contract_weakened")
            || code_lc.contains("accepted_base_verifier_failed")
            || code_lc.contains("stale")
            || code_lc.contains("proof")
            || code_lc.contains("validation_failed")
            || code_lc.contains("publication_not_ready")
        {
            let is_contract_repair = code_lc.contains("accepted_repository_contract_changed")
                || code_lc.contains("repository_contract_weakened")
                || code_lc.contains("accepted_base_verifier_failed");
            let pid = if is_contract_repair {
                "pred.repository_contract".to_string()
            } else {
                "pred.proof_current".to_string()
            };
            push_pred(BlockingPredicate {
                predicate_id: pid.clone(),
                kind: if code_lc.contains("stale") {
                    PredicateKind::StaleProof
                } else {
                    PredicateKind::FailedProof
                },
                source: if is_contract_repair {
                    "decapod.policy.transition".to_string()
                } else {
                    "validation.proof".to_string()
                },
                authority_domain: "validation_runtime".to_string(),
                current_revision: rev.clone(),
                observed_status: if code_lc.contains("stale") {
                    PredicateObservedStatus::Stale
                } else {
                    PredicateObservedStatus::Unsatisfied
                },
                depends_on: vec![],
                detail: symptom.message.clone(),
            });
            push_op(RecoveryCandidateOp {
                op_id: if is_contract_repair {
                    "op.contract.repair_and_validate".to_string()
                } else {
                    "op.proof.validate_run".to_string()
                },
                op: "validate.run".to_string(),
                reason: if is_contract_repair {
                    "Reconcile reviewed_sources_digest / reviewed_commands_digest, restore any weakened accepted checks, executions, coverage, targets, or immutable boundaries, or repair candidate code failing the dual-root accepted-base verifier, then rerun validation".to_string()
                } else {
                    "Run full validation against the exact current candidate commit and accepted target".to_string()
                },
                required_params: vec![],
                clears_predicates: vec![pid],
                requires_predicates_cleared: vec![],
                prerequisite_ops: vec![],
                authority_expansion: AuthorityExpansionTier::None,
                scope_breadth: ScopeBreadth::TargetBounded,
                side_effect_class: MaterialSideEffectClass::AuthorizedRevalidation,
                availability: CandidateAvailability::Authorized,
                reconciles_uncertain_effect: false,
                is_retry_or_write: false,
                expected_revision: rev,
            });
            continue;
        }

        // 8. Fallback: unsupported or unknown predicate (never fabricate a recovery op).
        let pid = format!("pred.unknown.{idx}");
        push_pred(BlockingPredicate {
            predicate_id: pid,
            kind: PredicateKind::IrreducibleUnknown,
            source: src,
            authority_domain: "unknown".to_string(),
            current_revision: rev,
            observed_status: PredicateObservedStatus::IrreducibleUnknown,
            depends_on: vec![],
            detail: symptom.message.clone(),
        });
    }

    // Wire cross-predicate dependencies cleanly for compound refusals:
    // - workspace.ensure depends on lease custody if both are blocking.
    // - validate.run depends on session, lease custody, workspace isolation, and fresh target read if present.
    let has_session = seen_preds.contains("pred.session_awareness");
    let has_lease = seen_preds.contains("pred.lease_custody");
    let has_ws = seen_preds.contains("pred.workspace_isolation");
    let has_target = seen_preds.contains("pred.stale_target_read");

    for pred in &mut predicates {
        if pred.predicate_id == "pred.workspace_isolation" && has_lease {
            pred.depends_on.push("pred.lease_custody".to_string());
        }
        if pred.predicate_id == "pred.proof_current" {
            if has_session {
                pred.depends_on.push("pred.session_awareness".to_string());
            }
            if has_lease {
                pred.depends_on.push("pred.lease_custody".to_string());
            }
            if has_ws {
                pred.depends_on.push("pred.workspace_isolation".to_string());
            }
            if has_target {
                pred.depends_on.push("pred.stale_target_read".to_string());
            }
        }
    }
    for cand in &mut candidates {
        if cand.op_id == "op.workspace.ensure" && has_lease {
            cand.requires_predicates_cleared
                .push("pred.lease_custody".to_string());
        }
        if cand.op_id == "op.proof.validate_run" {
            if has_session {
                cand.requires_predicates_cleared
                    .push("pred.session_awareness".to_string());
            }
            if has_lease {
                cand.requires_predicates_cleared
                    .push("pred.lease_custody".to_string());
            }
            if has_ws {
                cand.requires_predicates_cleared
                    .push("pred.workspace_isolation".to_string());
            }
            if has_target {
                cand.requires_predicates_cleared
                    .push("pred.stale_target_read".to_string());
            }
        }
    }

    RecoveryPlanInput {
        binding,
        predicates,
        candidates,
    }
}

/// Derive a [`MinimalRecoveryPlan`] from a denied/stale/unproven [`EffectiveOperationGrant`].
pub fn derive_recovery_plan_from_grant(
    grant: &EffectiveOperationGrant,
    binding: RecoveryBinding,
) -> MinimalRecoveryPlan {
    if grant.decision == GrantDecision::Allowed {
        return solve_minimal_recovery_plan(&RecoveryPlanInput {
            binding,
            predicates: vec![],
            candidates: vec![],
        });
    }

    let symptoms: Vec<RefusalSymptom> = grant
        .reasons
        .iter()
        .map(|reason| {
            let code = match reason {
                GrantRejectionReason::LeaseExpired { .. } => "lease_expired",
                GrantRejectionReason::LeaseMissingOrUnspecified { .. } => "lease_missing",
                GrantRejectionReason::CustodyNotHeld { .. } => "custody_not_held",
                GrantRejectionReason::PrestateDrift { .. } => "prestate_drift",
                GrantRejectionReason::PolicyRevisionMismatch { .. } => "policy_snapshot_stale",
                GrantRejectionReason::ApprovalRequired { .. }
                | GrantRejectionReason::ProtectedPathApprovalRequired { .. } => {
                    "human_authorization_required"
                }
                GrantRejectionReason::PathExplicitlyDenied { .. }
                | GrantRejectionReason::PathNotAllowed { .. }
                | GrantRejectionReason::OperationDenied { .. }
                | GrantRejectionReason::OperationNotPermitted { .. }
                | GrantRejectionReason::CloudScopeDenied { .. }
                | GrantRejectionReason::TrustLevelInsufficient { .. } => "policy_denied",
                _ => "validation_failed",
            };
            RefusalSymptom {
                code: code.to_string(),
                message: reason.summary(),
                source: Some("effective_grant".to_string()),
                current_revision: binding.policy_revision.clone(),
                blocker: None,
            }
        })
        .collect();

    let input = build_recovery_input_from_symptoms(&grant.operation, &symptoms, binding);
    solve_minimal_recovery_plan(&input)
}

/// Derive a [`MinimalRecoveryPlan`] from an unready [`DerivedObligationLedger`].
pub fn derive_recovery_plan_from_obligation_ledger(
    ledger: &DerivedObligationLedger,
    binding: RecoveryBinding,
) -> MinimalRecoveryPlan {
    let symptoms: Vec<RefusalSymptom> = ledger
        .items
        .iter()
        .filter(|o| o.status != DerivedObligationStatus::Satisfied)
        .map(|o| {
            let code = if matches!(
                o.async_state,
                Some(AsyncEffectState::Indeterminate | AsyncEffectState::Pending)
            ) || o.status == DerivedObligationStatus::IndeterminateAsync
            {
                "unknown_outcome"
            } else {
                match o.status {
                    DerivedObligationStatus::HumanRequired => "human_authorization_required",
                    DerivedObligationStatus::Stale => "policy_snapshot_stale",
                    DerivedObligationStatus::Unsatisfied => "validation_failed",
                    DerivedObligationStatus::Unavailable => "irreducible_unknown",
                    DerivedObligationStatus::PendingAsync => "unknown_outcome",
                    DerivedObligationStatus::IndeterminateAsync => "unknown_outcome",
                    DerivedObligationStatus::Satisfied => "ok",
                }
            };
            RefusalSymptom {
                code: code.to_string(),
                message: format!(
                    "obligation '{}' ({:?}) unsatisfied: next_admissible_action={}",
                    o.obligation_id, o.status, o.next_admissible_action
                ),
                source: Some(format!("obligation.{}", o.obligation_id)),
                current_revision: Some(o.accepted_revision.clone()),
                blocker: None,
            }
        })
        .collect();

    let input = build_recovery_input_from_symptoms("obligation.verify", &symptoms, binding);
    solve_minimal_recovery_plan(&input)
}

/// Smallest actionable discrepancy + canonical source reference extracted from a
/// dependent-proof invalidation report to drive bounded self-correction (#2492, #2494).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoundedDiscrepancyReturn {
    pub proof_id: String,
    pub obligation_id: String,
    pub disposition: DependencyDriftDisposition,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dependency_id: Option<String>,
    pub summary: String,
    pub source_ref: String,
    pub report_digest: String,
    pub recommended_op: String,
}

/// Extract the rank-0 smallest actionable discrepancy and solve the minimal lawful
/// recovery plan for a [`DependentProofInvalidationReport`] (#2492, #2494).
///
/// Strictly preserves recovery-plan guardrails: never grants authority or authorizes mutation.
pub fn derive_bounded_discrepancy_recovery(
    report: &DependentProofInvalidationReport,
    binding: RecoveryBinding,
) -> (Option<BoundedDiscrepancyReturn>, MinimalRecoveryPlan) {
    if report.invalidated_proofs.is_empty() {
        let plan = solve_minimal_recovery_plan(&RecoveryPlanInput {
            binding,
            predicates: vec![],
            candidates: vec![],
        });
        return (None, plan);
    }

    let symptoms: Vec<RefusalSymptom> = report
        .invalidated_proofs
        .iter()
        .map(|inv| {
            let primary_disp = inv
                .invalidating_dependencies
                .iter()
                .map(|d| d.disposition)
                .min()
                .unwrap_or(DependencyDriftDisposition::MaterialDependencyDrift);
            let code = match primary_disp {
                DependencyDriftDisposition::MissingDependencyCoverage => "stale_target_read",
                DependencyDriftDisposition::ConflictingDependencyRevision => "irreducible_unknown",
                DependencyDriftDisposition::OpenBlockingDefect
                | DependencyDriftDisposition::MaterialDependencyDrift => "validation_failed",
            };
            let dep_summary: Vec<String> = inv
                .invalidating_dependencies
                .iter()
                .map(|d| format!("{}({:?})", d.dependency_id, d.disposition))
                .collect();
            RefusalSymptom {
                code: code.to_string(),
                message: format!(
                    "proof '{}' for obligation '{}' withheld current credit: {}",
                    inv.proof_id,
                    inv.obligation_id,
                    dep_summary.join(", ")
                ),
                source: Some(format!("obligation:{}", inv.obligation_id)),
                current_revision: Some(report.current_candidate_revision.clone()),
                blocker: None,
            }
        })
        .collect();

    let input = build_recovery_input_from_symptoms("proof.revalidate", &symptoms, binding);
    let plan = solve_minimal_recovery_plan(&input);

    let first_inv = report
        .rerun_order
        .first()
        .and_then(|obl_id| {
            report
                .invalidated_proofs
                .iter()
                .find(|inv| &inv.obligation_id == obl_id)
        })
        .unwrap_or(&report.invalidated_proofs[0]);

    let first_drift = first_inv.invalidating_dependencies.first();
    let disposition = first_drift
        .map(|d| d.disposition)
        .unwrap_or(DependencyDriftDisposition::MaterialDependencyDrift);
    let dependency_id = first_drift.map(|d| d.dependency_id.clone());
    let source_ref = if !first_inv
        .preserved_historical_evidence_ref
        .trim()
        .is_empty()
    {
        first_inv.preserved_historical_evidence_ref.clone()
    } else if let Some(ref dep_id) = dependency_id {
        dep_id.clone()
    } else {
        format!(
            "obligation:{}:proof:{}",
            first_inv.obligation_id, first_inv.proof_id
        )
    };
    let recommended_op = plan
        .ordered_steps
        .first()
        .map(|s| s.op.clone())
        .unwrap_or_else(|| "observe.supervisory".to_string());

    let discrepancy = BoundedDiscrepancyReturn {
        proof_id: first_inv.proof_id.clone(),
        obligation_id: first_inv.obligation_id.clone(),
        disposition,
        dependency_id,
        summary: format!(
            "Rank-{} discrepancy on proof '{}' (obligation '{}'): {:?}",
            first_inv.rerun_order_rank, first_inv.proof_id, first_inv.obligation_id, disposition
        ),
        source_ref,
        report_digest: report.report_digest.clone(),
        recommended_op,
    };

    (Some(discrepancy), plan)
}
