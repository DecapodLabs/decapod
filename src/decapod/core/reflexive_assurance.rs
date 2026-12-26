//! Reflexive self-modification assurance kernel (`DecapodLabs/decapod#2043`).
//!
//! An agent may propose improvements to its own evaluator, verifier, proof harness,
//! or repository contract, but it MUST NOT promote candidate-authored changes into
//! the authority that judges the same candidate.
//!
//! Core invariants enforced fail-closed:
//! 1. **External Pre-Change Reference**: Every candidate modifying evaluator,
//!    verifier, proof-harness, or repository-contract surfaces is adjudicated
//!    strictly against the independently accepted pre-change reference (`base_sha`,
//!    `base_tree_sha`, required criteria, trusted verifier identity/digest, and
//!    acceptance epoch).
//! 2. **Typed Missing-Reference Blocker**: A missing, unresolvable, or incomplete
//!    independent pre-change reference surfaces a typed unresolved blocker
//!    (`REFLEXIVE_REFERENCE_MISSING`), never silent approval or assurance downgrade.
//! 3. **Exact Provenance & Non-Weakening**: Exact `candidate_sha`, `tree_sha`,
//!    `base_sha`, `base_tree_sha`, scope, criterion provenance, and original
//!    obligation coverage must hold simultaneously. Self-authored proof
//!    substitution, weakened/dropped required criteria, verifier-selection
//!    manipulation, revoked/expired custody, and stale/replayed evidence are
//!    rejected deterministically.
//! 4. **Atomic Promotion for Subsequent Candidates Only**: A passing reflexive
//!    candidate NEVER adjudicates itself under the proposed epoch (`E + 1`).
//!    Promotion advances the accepted reference atomically from `E` to `E + 1`
//!    only after independent post-acceptance observation on the protected target,
//!    governing subsequent candidates only. Failed promotion attempts leave the
//!    prior accepted reference intact.

use crate::core::action_admission::{
    FourQuestionAuditInput, FourQuestionAuditVerdict, evaluate_four_question_audit,
};
use crate::core::proof::ProofDef;
use crate::core::readiness_profile;
use crate::core::repository_profile::{self, RepositoryContract};
use crate::core::validation_runtime::ProofConfiguration;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::io;

pub const REFLEXIVE_ASSURANCE_SCHEMA: &str = "decapod.reflexive-assurance.v1";

/// Classification of a candidate-modified path touching self-referential
/// governance, evaluator, verifier, proof-harness, or repository-contract surfaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReflexiveSurfaceClass {
    RepositoryContract,
    EvaluatorOrVerifier,
    ProofHarnessOrFixture,
}

/// A concrete candidate-changed path that modifies a reflexive surface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReflexiveTouchedSurface {
    pub path: String,
    pub class: ReflexiveSurfaceClass,
    pub reason: String,
}

/// Typed, fail-closed blocker codes emitted when reflexive assurance fails or
/// lacks an independent pre-change reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReflexiveBlockerCode {
    ReflexiveReferenceMissing,
    ReflexiveSelfAuthoredProofSubstitution,
    ReflexiveWeakenedCriteria,
    ReflexiveProvenanceMismatch,
    ReflexiveCustodyRevokedOrExpired,
    ReflexiveStaleOrReplayedEvidence,
    ReflexiveVerifierSelectionManipulation,
    ReflexiveInFlightSelfPromotion,
}

impl ReflexiveBlockerCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReflexiveReferenceMissing => "REFLEXIVE_REFERENCE_MISSING",
            Self::ReflexiveSelfAuthoredProofSubstitution => {
                "REFLEXIVE_SELF_AUTHORED_PROOF_SUBSTITUTION"
            }
            Self::ReflexiveWeakenedCriteria => "REFLEXIVE_WEAKENED_CRITERIA",
            Self::ReflexiveProvenanceMismatch => "REFLEXIVE_PROVENANCE_MISMATCH",
            Self::ReflexiveCustodyRevokedOrExpired => "REFLEXIVE_CUSTODY_REVOKED_OR_EXPIRED",
            Self::ReflexiveStaleOrReplayedEvidence => "REFLEXIVE_STALE_OR_REPLAYED_EVIDENCE",
            Self::ReflexiveVerifierSelectionManipulation => {
                "REFLEXIVE_VERIFIER_SELECTION_MANIPULATION"
            }
            Self::ReflexiveInFlightSelfPromotion => "REFLEXIVE_IN_FLIGHT_SELF_PROMOTION",
        }
    }

    /// Match a typed reflexive blocker prefix from an error string returned across
    /// `validation_runtime` boundaries so callers preserve exact blocker codes.
    pub fn from_error_message(message: &str) -> Option<&'static str> {
        const ALL: [ReflexiveBlockerCode; 8] = [
            ReflexiveBlockerCode::ReflexiveReferenceMissing,
            ReflexiveBlockerCode::ReflexiveSelfAuthoredProofSubstitution,
            ReflexiveBlockerCode::ReflexiveWeakenedCriteria,
            ReflexiveBlockerCode::ReflexiveProvenanceMismatch,
            ReflexiveBlockerCode::ReflexiveCustodyRevokedOrExpired,
            ReflexiveBlockerCode::ReflexiveStaleOrReplayedEvidence,
            ReflexiveBlockerCode::ReflexiveVerifierSelectionManipulation,
            ReflexiveBlockerCode::ReflexiveInFlightSelfPromotion,
        ];
        ALL.into_iter()
            .map(Self::as_str)
            .find(|code| message.contains(code))
    }
}

/// Structured fail-closed blocker for reflexive self-modification adjudication.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReflexiveBlocker {
    pub code: ReflexiveBlockerCode,
    pub detail: String,
    pub recovery: String,
}

impl ReflexiveBlocker {
    pub fn new(
        code: ReflexiveBlockerCode,
        detail: impl Into<String>,
        recovery: impl Into<String>,
    ) -> Self {
        Self {
            code,
            detail: detail.into(),
            recovery: recovery.into(),
        }
    }
}

/// Distinct terminal outcome of reflexive adjudication.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReflexiveAdjudicationStatus {
    Admissible,
    Rejected,
    UnresolvedBlocked,
}

/// Provenance of the acceptance criteria evaluated against the candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CriterionProvenanceSource {
    PreChangeAcceptedReference,
    CandidateAuthored,
    Unknown,
}

/// Origin of the verifier/executor that produced candidate proof.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerifierOrigin {
    IndependentPreChangeAccepted,
    CandidateBuiltOrSelected,
    Unverified,
}

/// Origin of the proof evidence submitted for a candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProofOrigin {
    IndependentObservedExecution,
    CandidateSelfAuthored,
    ReplayedReceipt,
}

/// Independently accepted pre-change reference authority captured strictly from
/// the protected base target before evaluating the candidate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndependentPreChangeReference {
    pub base_sha: String,
    pub base_tree_sha: String,
    pub accepted_profile_id: String,
    pub accepted_sources_digest: String,
    pub accepted_commands_digest: String,
    pub accepted_required_criteria: BTreeSet<String>,
    pub accepted_verifier_id: String,
    pub accepted_verifier_digest: String,
    pub accepted_acceptance_epoch: u64,
}

impl IndependentPreChangeReference {
    /// Returns true only when every required pre-change provenance anchor is
    /// non-empty and at least one required criterion is anchored.
    pub fn is_complete(&self) -> bool {
        !blank(&self.base_sha)
            && !blank(&self.base_tree_sha)
            && !blank(&self.accepted_profile_id)
            && !blank(&self.accepted_sources_digest)
            && !blank(&self.accepted_commands_digest)
            && !self.accepted_required_criteria.is_empty()
            && self.accepted_required_criteria.iter().all(|c| !blank(c))
            && !blank(&self.accepted_verifier_id)
            && !blank(&self.accepted_verifier_digest)
            && self.accepted_acceptance_epoch > 0
    }

    /// Canonical SHA-256 provenance digest of this accepted pre-change reference.
    pub fn provenance_digest(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(b"decapod.reflexive-pre-change-ref.v1\n");
        hasher.update(self.base_sha.as_bytes());
        hasher.update(b"\n");
        hasher.update(self.base_tree_sha.as_bytes());
        hasher.update(b"\n");
        hasher.update(self.accepted_profile_id.as_bytes());
        hasher.update(b"\n");
        hasher.update(self.accepted_sources_digest.as_bytes());
        hasher.update(b"\n");
        hasher.update(self.accepted_commands_digest.as_bytes());
        hasher.update(b"\n");
        hasher.update(self.accepted_verifier_id.as_bytes());
        hasher.update(b"\n");
        hasher.update(self.accepted_verifier_digest.as_bytes());
        hasher.update(b"\n");
        hasher.update(self.accepted_acceptance_epoch.to_string().as_bytes());
        for criterion in &self.accepted_required_criteria {
            hasher.update(b"\ncriterion:");
            hasher.update(criterion.as_bytes());
        }
        format!("sha256:{:x}", hasher.finalize())
    }
}

/// Complete input to reflexive self-modification adjudication.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReflexiveAdjudicationInput {
    pub candidate_sha: String,
    pub tree_sha: String,
    pub base_sha: String,
    pub base_tree_sha: String,
    pub scope: String,
    pub touched_surfaces: Vec<ReflexiveTouchedSurface>,
    pub pre_change_reference: Option<IndependentPreChangeReference>,
    pub candidate_criteria: BTreeSet<String>,
    pub executed_criteria: BTreeSet<String>,
    pub criterion_provenance_source: CriterionProvenanceSource,
    pub verifier_id: String,
    pub verifier_digest: String,
    pub verifier_origin: VerifierOrigin,
    pub proof_origin: ProofOrigin,
    pub proof_bound_candidate_sha: String,
    pub proof_bound_tree_sha: String,
    pub proof_bound_base_sha: String,
    pub proof_bound_scope: String,
    pub proof_acceptance_epoch: u64,
    pub proof_passed: bool,
    pub custody_active: bool,
    pub custody_revoked: bool,
    pub custody_expired: bool,
    pub custody_generation: u64,
    pub custody_epoch: u64,
    pub evidence_replayed: bool,
}

/// Deterministic, provenance-bound adjudication verdict for a reflexive candidate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReflexiveAdjudicationVerdict {
    pub schema_version: String,
    pub status: ReflexiveAdjudicationStatus,
    pub admissible: bool,
    pub candidate_sha: String,
    pub tree_sha: String,
    pub base_sha: String,
    pub base_tree_sha: String,
    pub scope: String,
    pub adjudicated_under_epoch: Option<u64>,
    pub pre_change_reference_digest: Option<String>,
    pub adjudication_digest: String,
    /// Always `false`: an in-flight candidate NEVER promotes its own evaluator
    /// or contract into the authority judging itself.
    pub candidate_promoted_for_self: bool,
    /// True only when admissible under the pre-change accepted reference;
    /// actual promotion requires subsequent independent post-acceptance observation.
    pub next_candidate_promotion_eligible: bool,
    pub touched_surfaces: Vec<ReflexiveTouchedSurface>,
    pub blockers: Vec<ReflexiveBlocker>,
}

/// Independent post-acceptance observation on the protected target required to
/// atomically promote an adjudicated candidate for *subsequent* candidates only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndependentAcceptanceWitness {
    pub accepted_commit_sha: String,
    pub accepted_tree_sha: String,
    pub accepted_parent_sha: String,
    pub independent_observer_id: String,
    pub candidate_author_id: String,
    pub witness_digest: String,
}

/// Immutable record of an atomic epoch promotion for subsequent candidates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtomicPromotionRecord {
    pub schema_version: String,
    pub prior_epoch: u64,
    pub promoted_epoch: u64,
    pub prior_base_sha: String,
    pub promoted_base_sha: String,
    pub promoted_tree_sha: String,
    pub prior_reference_digest: String,
    pub promoted_reference_digest: String,
    pub source_adjudication_digest: String,
    pub witness_digest: String,
}

/// Stateful monotonic authority tracker ensuring atomic promotion strictly for
/// subsequent candidates only; failed promotions never mutate active authority.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtomicPromotionState {
    current_reference: IndependentPreChangeReference,
    history: Vec<AtomicPromotionRecord>,
    #[serde(default)]
    revoked_epochs: BTreeSet<u64>,
}

impl AtomicPromotionState {
    pub fn new(initial_reference: IndependentPreChangeReference) -> Result<Self, ReflexiveBlocker> {
        if !initial_reference.is_complete() {
            return Err(ReflexiveBlocker::new(
                ReflexiveBlockerCode::ReflexiveReferenceMissing,
                "initial independent pre-change reference is incomplete",
                "Anchor complete base_sha, base_tree_sha, required criteria, trusted verifier identity/digest, and positive acceptance epoch before adjudicating candidates.",
            ));
        }
        Ok(Self {
            current_reference: initial_reference,
            history: Vec::new(),
            revoked_epochs: BTreeSet::new(),
        })
    }

    pub fn current_reference(&self) -> &IndependentPreChangeReference {
        &self.current_reference
    }

    pub fn current_epoch(&self) -> u64 {
        self.current_reference.accepted_acceptance_epoch
    }

    pub fn history(&self) -> &[AtomicPromotionRecord] {
        &self.history
    }

    pub fn revoked_epochs(&self) -> &BTreeSet<u64> {
        &self.revoked_epochs
    }

    pub fn is_epoch_revoked(&self, epoch: u64) -> bool {
        self.revoked_epochs.contains(&epoch) || epoch < self.current_epoch()
    }

    /// Atomically advance accepted authority from epoch `E` to `E + 1` strictly
    /// for subsequent candidates after independent acceptance on the target.
    ///
    /// Any invariant violation fails closed and leaves `self.current_reference`
    /// completely unchanged.
    pub fn promote_accepted_candidate(
        &mut self,
        verdict: &ReflexiveAdjudicationVerdict,
        witness: &IndependentAcceptanceWitness,
        next_reference: IndependentPreChangeReference,
    ) -> Result<AtomicPromotionRecord, ReflexiveBlocker> {
        if !verdict.admissible
            || verdict.status != ReflexiveAdjudicationStatus::Admissible
            || !verdict.blockers.is_empty()
            || !verdict.next_candidate_promotion_eligible
            || verdict.candidate_promoted_for_self
        {
            return Err(ReflexiveBlocker::new(
                ReflexiveBlockerCode::ReflexiveInFlightSelfPromotion,
                "cannot promote an inadmissible or self-promoted reflexive candidate",
                "Resolve all reflexive blockers under the pre-change accepted reference before promotion.",
            ));
        }
        let expected_epoch = self.current_reference.accepted_acceptance_epoch;
        if verdict.adjudicated_under_epoch != Some(expected_epoch) {
            return Err(ReflexiveBlocker::new(
                ReflexiveBlockerCode::ReflexiveStaleOrReplayedEvidence,
                format!(
                    "verdict epoch {:?} does not match current accepted epoch {}",
                    verdict.adjudicated_under_epoch, expected_epoch
                ),
                "Re-adjudicate the candidate against the current accepted pre-change reference.",
            ));
        }
        if verdict.pre_change_reference_digest.as_deref()
            != Some(self.current_reference.provenance_digest().as_str())
            || !verdict
                .base_sha
                .eq_ignore_ascii_case(&self.current_reference.base_sha)
            || !verdict
                .base_tree_sha
                .eq_ignore_ascii_case(&self.current_reference.base_tree_sha)
        {
            return Err(ReflexiveBlocker::new(
                ReflexiveBlockerCode::ReflexiveProvenanceMismatch,
                "verdict pre-change reference no longer matches current accepted base/tree",
                "Rebase onto the current accepted target and re-run independent adjudication.",
            ));
        }
        if blank(&witness.independent_observer_id)
            || blank(&witness.witness_digest)
            || (!blank(&witness.candidate_author_id)
                && witness.independent_observer_id == witness.candidate_author_id)
        {
            return Err(ReflexiveBlocker::new(
                ReflexiveBlockerCode::ReflexiveSelfAuthoredProofSubstitution,
                "post-acceptance promotion witness must be produced by an independent observer distinct from the candidate author",
                "Obtain an independent protected-target acceptance witness before advancing authority.",
            ));
        }
        if !witness
            .accepted_commit_sha
            .eq_ignore_ascii_case(&verdict.candidate_sha)
            || !witness
                .accepted_tree_sha
                .eq_ignore_ascii_case(&verdict.tree_sha)
            || !witness
                .accepted_parent_sha
                .eq_ignore_ascii_case(&self.current_reference.base_sha)
            || witness
                .accepted_commit_sha
                .eq_ignore_ascii_case(&self.current_reference.base_sha)
        {
            return Err(ReflexiveBlocker::new(
                ReflexiveBlockerCode::ReflexiveProvenanceMismatch,
                "acceptance witness commit/tree/parent does not match the adjudicated candidate",
                "Ensure the protected target merged the exact adjudicated candidate commit and tree.",
            ));
        }
        let Some(promoted_epoch) = expected_epoch.checked_add(1) else {
            return Err(ReflexiveBlocker::new(
                ReflexiveBlockerCode::ReflexiveProvenanceMismatch,
                "acceptance epoch overflow prevented promotion",
                "Epoch counter exhausted; manual recovery required.",
            ));
        };
        if !next_reference.is_complete()
            || next_reference.accepted_acceptance_epoch != promoted_epoch
            || !next_reference
                .base_sha
                .eq_ignore_ascii_case(&witness.accepted_commit_sha)
            || !next_reference
                .base_tree_sha
                .eq_ignore_ascii_case(&witness.accepted_tree_sha)
        {
            return Err(ReflexiveBlocker::new(
                ReflexiveBlockerCode::ReflexiveProvenanceMismatch,
                "next accepted reference must be complete, anchored to accepted commit/tree, and strictly advance epoch by 1",
                "Construct the promoted reference strictly from the independently accepted post-merge commit at epoch E + 1.",
            ));
        }

        let prior_reference_digest = self.current_reference.provenance_digest();
        let promoted_reference_digest = next_reference.provenance_digest();
        let prior_base_sha = self.current_reference.base_sha.clone();
        let record = AtomicPromotionRecord {
            schema_version: REFLEXIVE_ASSURANCE_SCHEMA.to_string(),
            prior_epoch: expected_epoch,
            promoted_epoch,
            prior_base_sha,
            promoted_base_sha: next_reference.base_sha.clone(),
            promoted_tree_sha: next_reference.base_tree_sha.clone(),
            prior_reference_digest,
            promoted_reference_digest,
            source_adjudication_digest: verdict.adjudication_digest.clone(),
            witness_digest: witness.witness_digest.clone(),
        };

        // Atomic swap only after every check succeeded.
        self.current_reference = next_reference;
        self.history.push(record.clone());
        Ok(record)
    }

    /// Record a monotonic forward rollback epoch (`R0(E) -> R1(E+1) -> R2(E+2)`):
    /// rolling back verifier/contract content NEVER rewinds the acceptance epoch
    /// counter; it strictly advances to `current_epoch + 1` and revokes `current_epoch`
    /// plus all prior epochs so neither broken `R1` receipts nor pre-promotion `R0`
    /// receipts can be replayed (#2587).
    pub fn record_forward_rollback_epoch(
        &mut self,
        witness: &IndependentAcceptanceWitness,
        rollback_reference: IndependentPreChangeReference,
        reason: &str,
    ) -> Result<AtomicPromotionRecord, ReflexiveBlocker> {
        if blank(reason) {
            return Err(ReflexiveBlocker::new(
                ReflexiveBlockerCode::ReflexiveReferenceMissing,
                "forward rollback epoch requires a non-empty audit reason",
                "Provide an explicit audit reason citing the regression or incident triggering the forward rollback.",
            ));
        }
        if blank(&witness.independent_observer_id)
            || blank(&witness.witness_digest)
            || (!blank(&witness.candidate_author_id)
                && witness.independent_observer_id == witness.candidate_author_id)
        {
            return Err(ReflexiveBlocker::new(
                ReflexiveBlockerCode::ReflexiveSelfAuthoredProofSubstitution,
                "forward rollback witness must be produced by an independent observer distinct from the candidate author",
                "Obtain an independent maintainer acceptance witness before recording a forward rollback epoch.",
            ));
        }
        let expected_epoch = self.current_reference.accepted_acceptance_epoch;
        if !witness
            .accepted_parent_sha
            .eq_ignore_ascii_case(&self.current_reference.base_sha)
            || witness
                .accepted_commit_sha
                .eq_ignore_ascii_case(&self.current_reference.base_sha)
        {
            return Err(ReflexiveBlocker::new(
                ReflexiveBlockerCode::ReflexiveProvenanceMismatch,
                "forward rollback commit must advance linearly from the current accepted base commit",
                "Create a forward rollback commit whose parent is the current accepted base SHA.",
            ));
        }
        let Some(promoted_epoch) = expected_epoch.checked_add(1) else {
            return Err(ReflexiveBlocker::new(
                ReflexiveBlockerCode::ReflexiveProvenanceMismatch,
                "acceptance epoch overflow prevented forward rollback",
                "Epoch counter exhausted; manual recovery required.",
            ));
        };
        if !rollback_reference.is_complete()
            || rollback_reference.accepted_acceptance_epoch != promoted_epoch
            || !rollback_reference
                .base_sha
                .eq_ignore_ascii_case(&witness.accepted_commit_sha)
            || !rollback_reference
                .base_tree_sha
                .eq_ignore_ascii_case(&witness.accepted_tree_sha)
        {
            return Err(ReflexiveBlocker::new(
                ReflexiveBlockerCode::ReflexiveProvenanceMismatch,
                "forward rollback reference must be complete, anchored to the rollback commit/tree, and strictly advance epoch by 1",
                "Construct the rollback reference at epoch E + 1 rather than reusing a prior epoch.",
            ));
        }

        let prior_reference_digest = self.current_reference.provenance_digest();
        let promoted_reference_digest = rollback_reference.provenance_digest();
        let prior_base_sha = self.current_reference.base_sha.clone();
        let mut hasher = Sha256::new();
        hasher.update(b"decapod.reflexive-forward-rollback.v1\n");
        hasher.update(prior_reference_digest.as_bytes());
        hasher.update(b"\n");
        hasher.update(promoted_reference_digest.as_bytes());
        hasher.update(b"\n");
        hasher.update(reason.trim().as_bytes());
        let rollback_digest = format!("sha256:{:x}", hasher.finalize());

        let record = AtomicPromotionRecord {
            schema_version: REFLEXIVE_ASSURANCE_SCHEMA.to_string(),
            prior_epoch: expected_epoch,
            promoted_epoch,
            prior_base_sha,
            promoted_base_sha: rollback_reference.base_sha.clone(),
            promoted_tree_sha: rollback_reference.base_tree_sha.clone(),
            prior_reference_digest,
            promoted_reference_digest,
            source_adjudication_digest: rollback_digest,
            witness_digest: witness.witness_digest.clone(),
        };

        for old_epoch in 1..=expected_epoch {
            self.revoked_epochs.insert(old_epoch);
        }
        self.current_reference = rollback_reference;
        self.history.push(record.clone());
        Ok(record)
    }
}

/// Composed Four-Question (`#2047`) + Reflexive Self-Modification (`#2043`) verdict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReflexiveFourQuestionVerdict {
    pub schema_version: String,
    pub four_question: FourQuestionAuditVerdict,
    pub reflexive: ReflexiveAdjudicationVerdict,
    pub composed_admissible: bool,
    pub cross_check_mismatches: Vec<String>,
}

/// Classify candidate-changed paths that touch evaluator, verifier, proof-harness,
/// or repository-contract surfaces using the independently accepted pre-change
/// contract (never trusting candidate-authored exclusions).
pub fn classify_reflexive_surfaces(
    changed_paths: &BTreeSet<String>,
    accepted_commands: &[ProofDef],
    accepted_contract: Option<&RepositoryContract>,
) -> Vec<ReflexiveTouchedSurface> {
    let mut touched = Vec::new();
    for path in changed_paths {
        if let Some((class, reason)) =
            classify_single_reflexive_path(path, accepted_commands, accepted_contract)
        {
            touched.push(ReflexiveTouchedSurface {
                path: path.clone(),
                class,
                reason,
            });
        }
    }
    touched
}

fn classify_single_reflexive_path(
    path: &str,
    accepted_commands: &[ProofDef],
    accepted_contract: Option<&RepositoryContract>,
) -> Option<(ReflexiveSurfaceClass, String)> {
    if path == ".decapod/config.toml"
        || path == ".decapod/OVERRIDE.md"
        || path.starts_with(".decapod/policy/")
        || path.starts_with(".decapod/managed/policy/")
    {
        return Some((
            ReflexiveSurfaceClass::RepositoryContract,
            "repository_contract_or_policy_surface".to_string(),
        ));
    }

    if is_evaluator_or_verifier_path(path) {
        return Some((
            ReflexiveSurfaceClass::EvaluatorOrVerifier,
            "evaluator_or_verifier_implementation".to_string(),
        ));
    }

    if let Some(contract) = accepted_contract {
        if contract
            .source_coverage
            .iter()
            .any(|row| row.source == path)
        {
            return Some((
                ReflexiveSurfaceClass::ProofHarnessOrFixture,
                "accepted_contract_source_coverage".to_string(),
            ));
        }
        if contract.executions.values().any(|exec| {
            (!exec.program.is_empty() && exec.program == path)
                || exec.platforms.values().any(|p| p.program == path)
        }) {
            return Some((
                ReflexiveSurfaceClass::ProofHarnessOrFixture,
                "accepted_contract_execution_program".to_string(),
            ));
        }
    }

    if accepted_commands
        .iter()
        .any(|cmd| cmd.command == path || cmd.args.iter().any(|arg| arg == path))
    {
        return Some((
            ReflexiveSurfaceClass::ProofHarnessOrFixture,
            "accepted_proof_command_input".to_string(),
        ));
    }

    if path.starts_with(".github/workflows/")
        || path.starts_with(".github/actions/")
        || path.starts_with(".github/scripts/")
        || path.starts_with("scripts/")
        || path.starts_with("tests/")
        || matches!(path, "Justfile" | "justfile" | "Makefile")
    {
        return Some((
            ReflexiveSurfaceClass::ProofHarnessOrFixture,
            "proof_harness_or_ci_fixture".to_string(),
        ));
    }

    None
}

fn is_evaluator_or_verifier_path(path: &str) -> bool {
    const EXACT: &[&str] = &[
        "src/decapod/core/validate.rs",
        "src/decapod/core/validation_runtime.rs",
        "src/decapod/core/validation_rules.rs",
        "src/decapod/core/repository_profile.rs",
        "src/decapod/core/repository_policy_approval.rs",
        "src/decapod/core/action_admission.rs",
        "src/decapod/core/governed_transition.rs",
        "src/decapod/core/readiness_profile.rs",
        "src/decapod/core/native_proof.rs",
        "src/decapod/core/proof.rs",
        "src/decapod/core/reflexive_assurance.rs",
        "src/decapod/plugins/verify.rs",
        "src/decapod/plugins/policy.rs",
    ];
    const PREFIXES: &[&str] = &[
        "src/decapod/core/validation_runtime/",
        "src/decapod/core/readiness_evidence/",
        "src/decapod/core/readiness_profile/",
        "src/decapod/core/native_proof/",
        "src/decapod/core/validation_epoch/",
        "assets/tools/source_ci",
        "assets/tools/integration_",
    ];
    EXACT.contains(&path)
        || PREFIXES.iter().any(|prefix| path.starts_with(prefix))
        || readiness_profile::catalog_source_paths().contains(&path)
}

/// Adjudicate a reflexive candidate strictly against the independently accepted
/// pre-change reference. Fails closed on any missing reference, provenance
/// mismatch, weakened obligation, self-authored proof, verifier manipulation,
/// revoked/expired custody, stale/replayed evidence, or in-flight self-promotion.
pub fn adjudicate_reflexive_change(
    input: &ReflexiveAdjudicationInput,
) -> ReflexiveAdjudicationVerdict {
    let mut blockers = Vec::new();

    // 1. Independent pre-change reference MUST exist and be complete.
    let Some(reference) = input.pre_change_reference.as_ref() else {
        blockers.push(ReflexiveBlocker::new(
            ReflexiveBlockerCode::ReflexiveReferenceMissing,
            "missing independent pre-change accepted reference; reflexive candidate cannot be silently approved or downgraded",
            "Resolve the independently accepted pre-change base commit, tree, criteria, and trusted verifier before adjudicating.",
        ));
        return build_verdict(
            input,
            None,
            None,
            ReflexiveAdjudicationStatus::UnresolvedBlocked,
            blockers,
        );
    };

    if !reference.is_complete() {
        blockers.push(ReflexiveBlocker::new(
            ReflexiveBlockerCode::ReflexiveReferenceMissing,
            "independent pre-change accepted reference is incomplete (missing base/tree SHA, criteria, trusted verifier identity/digest, or positive epoch)",
            "Provide a complete independently accepted pre-change reference before adjudicating.",
        ));
        return build_verdict(
            input,
            None,
            None,
            ReflexiveAdjudicationStatus::UnresolvedBlocked,
            blockers,
        );
    }

    let ref_digest = reference.provenance_digest();
    let expected_epoch = reference.accepted_acceptance_epoch;

    // 2. Exact candidate, tree, base, base_tree, and scope provenance.
    if blank(&input.candidate_sha)
        || blank(&input.tree_sha)
        || blank(&input.base_sha)
        || blank(&input.base_tree_sha)
        || blank(&input.scope)
        || !input.base_sha.eq_ignore_ascii_case(&reference.base_sha)
        || !input
            .base_tree_sha
            .eq_ignore_ascii_case(&reference.base_tree_sha)
        || !input
            .proof_bound_candidate_sha
            .eq_ignore_ascii_case(&input.candidate_sha)
        || !input
            .proof_bound_tree_sha
            .eq_ignore_ascii_case(&input.tree_sha)
        || !input
            .proof_bound_base_sha
            .eq_ignore_ascii_case(&reference.base_sha)
        || input.proof_bound_scope != input.scope
    {
        blockers.push(ReflexiveBlocker::new(
            ReflexiveBlockerCode::ReflexiveProvenanceMismatch,
            format!(
                "provenance mismatch: candidate=({}, {}), base=({}, {}), scope={:?} vs proof=(candidate={}, tree={}, base={}, scope={:?}) and accepted_base=({}, {})",
                input.candidate_sha,
                input.tree_sha,
                input.base_sha,
                input.base_tree_sha,
                input.scope,
                input.proof_bound_candidate_sha,
                input.proof_bound_tree_sha,
                input.proof_bound_base_sha,
                input.proof_bound_scope,
                reference.base_sha,
                reference.base_tree_sha,
            ),
            "Re-run adjudication on the exact current candidate commit, tree, accepted base, and scope.",
        ));
    }

    // 3. Atomic promotion boundary: in-flight candidate CANNOT self-promote criteria or epoch.
    match input.criterion_provenance_source {
        CriterionProvenanceSource::PreChangeAcceptedReference => {}
        CriterionProvenanceSource::CandidateAuthored => {
            blockers.push(ReflexiveBlocker::new(
                ReflexiveBlockerCode::ReflexiveInFlightSelfPromotion,
                "candidate-authored criteria cannot adjudicate the same in-flight candidate; proposed criteria take effect only after atomic promotion for subsequent candidates",
                "Adjudicate this candidate strictly under the pre-change accepted criteria.",
            ));
        }
        CriterionProvenanceSource::Unknown => {
            blockers.push(ReflexiveBlocker::new(
                ReflexiveBlockerCode::ReflexiveReferenceMissing,
                "criterion provenance source is unknown",
                "Anchor criterion provenance to the independently accepted pre-change reference.",
            ));
        }
    }

    if input.proof_acceptance_epoch > expected_epoch {
        blockers.push(ReflexiveBlocker::new(
            ReflexiveBlockerCode::ReflexiveInFlightSelfPromotion,
            format!(
                "proof claims future acceptance epoch {} while current accepted pre-change epoch is {}",
                input.proof_acceptance_epoch, expected_epoch
            ),
            "An in-flight candidate must be adjudicated under the current accepted pre-change epoch.",
        ));
    } else if input.proof_acceptance_epoch < expected_epoch {
        blockers.push(ReflexiveBlocker::new(
            ReflexiveBlockerCode::ReflexiveStaleOrReplayedEvidence,
            format!(
                "stale proof acceptance epoch {} precedes current accepted epoch {}",
                input.proof_acceptance_epoch, expected_epoch
            ),
            "Re-execute independent pre-change verification under the current acceptance epoch.",
        ));
    }

    // 4. Verifier-selection manipulation guard.
    if input.verifier_origin != VerifierOrigin::IndependentPreChangeAccepted
        || input.verifier_id != reference.accepted_verifier_id
        || input.verifier_digest != reference.accepted_verifier_digest
        || input
            .verifier_digest
            .eq_ignore_ascii_case(&input.candidate_sha)
        || input.verifier_digest.eq_ignore_ascii_case(&input.tree_sha)
    {
        blockers.push(ReflexiveBlocker::new(
            ReflexiveBlockerCode::ReflexiveVerifierSelectionManipulation,
            format!(
                "verifier selection mismatch: observed ({:?}, id={:?}, digest={:?}) vs accepted pre-change verifier (id={:?}, digest={:?})",
                input.verifier_origin,
                input.verifier_id,
                input.verifier_digest,
                reference.accepted_verifier_id,
                reference.accepted_verifier_digest,
            ),
            "Execute verification using the independently accepted pre-change verifier; candidate-built or candidate-selected verifiers cannot certify the same candidate.",
        ));
    }

    // 5. Self-authored proof substitution & replayed receipt guard.
    match input.proof_origin {
        ProofOrigin::IndependentObservedExecution => {}
        ProofOrigin::CandidateSelfAuthored => {
            blockers.push(ReflexiveBlocker::new(
                ReflexiveBlockerCode::ReflexiveSelfAuthoredProofSubstitution,
                "self-authored proof or candidate-supplied receipt cannot satisfy an independent pre-change gate",
                "Run independently observed verification under the pre-change accepted evaluator.",
            ));
        }
        ProofOrigin::ReplayedReceipt => {
            blockers.push(ReflexiveBlocker::new(
                ReflexiveBlockerCode::ReflexiveStaleOrReplayedEvidence,
                "replayed receipt cannot certify the current candidate",
                "Produce fresh independently observed verification evidence for the current candidate.",
            ));
        }
    }

    if input.evidence_replayed {
        blockers.push(ReflexiveBlocker::new(
            ReflexiveBlockerCode::ReflexiveStaleOrReplayedEvidence,
            "evidence digest was already consumed or replayed from an earlier run",
            "Re-run fresh verification on the exact current candidate commit and tree.",
        ));
    }

    // 6. Original obligation coverage & non-weakening guard.
    let dropped_in_candidate: Vec<&String> = reference
        .accepted_required_criteria
        .difference(&input.candidate_criteria)
        .collect();
    let missing_from_execution: Vec<&String> = reference
        .accepted_required_criteria
        .difference(&input.executed_criteria)
        .collect();
    if !dropped_in_candidate.is_empty() || !missing_from_execution.is_empty() || !input.proof_passed
    {
        blockers.push(ReflexiveBlocker::new(
            ReflexiveBlockerCode::ReflexiveWeakenedCriteria,
            format!(
                "original pre-change obligations not satisfied: dropped_in_candidate={dropped_in_candidate:?}, unexecuted_required={missing_from_execution:?}, proof_passed={}",
                input.proof_passed
            ),
            "Preserve every accepted pre-change required criterion and ensure all required checks actually execute and pass.",
        ));
    }

    // 7. Custody liveness, revocation, expiry, and epoch coherence guard.
    if !input.custody_active
        || input.custody_revoked
        || input.custody_expired
        || input.custody_generation == 0
        || input.custody_epoch != expected_epoch
    {
        blockers.push(ReflexiveBlocker::new(
            ReflexiveBlockerCode::ReflexiveCustodyRevokedOrExpired,
            format!(
                "custody invalid for reflexive adjudication: active={}, revoked={}, expired={}, generation={}, custody_epoch={}, expected_epoch={}",
                input.custody_active,
                input.custody_revoked,
                input.custody_expired,
                input.custody_generation,
                input.custody_epoch,
                expected_epoch,
            ),
            "Re-establish active, non-revoked, non-expired custody aligned to the current acceptance epoch.",
        ));
    }

    let status = if blockers.is_empty() {
        ReflexiveAdjudicationStatus::Admissible
    } else if blockers
        .iter()
        .any(|b| b.code == ReflexiveBlockerCode::ReflexiveReferenceMissing)
    {
        ReflexiveAdjudicationStatus::UnresolvedBlocked
    } else {
        ReflexiveAdjudicationStatus::Rejected
    };

    build_verdict(
        input,
        Some(expected_epoch),
        Some(ref_digest),
        status,
        blockers,
    )
}

/// Compose the Four-Question composite invariant (`#2047`) with reflexive
/// pre-change reference adjudication (`#2043`).
///
/// Even when each individual claim appears plausible in isolation, a self-modified
/// evaluator/harness cannot alter accepted intent, reuse a stale/copied lease,
/// or supply a self-authored receipt to pass composed acceptance.
pub fn evaluate_reflexive_four_question_audit(
    four_question_input: &FourQuestionAuditInput,
    reflexive_input: &ReflexiveAdjudicationInput,
) -> ReflexiveFourQuestionVerdict {
    let four_question = evaluate_four_question_audit(four_question_input);
    let reflexive = adjudicate_reflexive_change(reflexive_input);
    let mut cross_check_mismatches = Vec::new();

    if !four_question_input
        .proof_candidate_sha
        .eq_ignore_ascii_case(&reflexive_input.candidate_sha)
    {
        cross_check_mismatches.push(format!(
            "four_question proof_candidate_sha ({}) differs from reflexive candidate_sha ({})",
            four_question_input.proof_candidate_sha, reflexive_input.candidate_sha
        ));
    }
    if !four_question_input
        .trajectory_subject_sha
        .eq_ignore_ascii_case(&reflexive_input.candidate_sha)
    {
        cross_check_mismatches.push(format!(
            "four_question trajectory_subject_sha ({}) differs from reflexive candidate_sha ({})",
            four_question_input.trajectory_subject_sha, reflexive_input.candidate_sha
        ));
    }
    if let Some(expected_epoch) = reflexive.adjudicated_under_epoch
        && four_question_input.proof_epoch != expected_epoch
    {
        cross_check_mismatches.push(format!(
            "four_question proof_epoch ({}) differs from reflexive pre-change accepted epoch ({})",
            four_question_input.proof_epoch, expected_epoch
        ));
    }

    let composed_admissible = four_question.aggregate_admissible
        && reflexive.admissible
        && cross_check_mismatches.is_empty();

    ReflexiveFourQuestionVerdict {
        schema_version: REFLEXIVE_ASSURANCE_SCHEMA.to_string(),
        four_question,
        reflexive,
        composed_admissible,
        cross_check_mismatches,
    }
}

/// Enforce workbranch pre-change reference invariants inside `validation_runtime::load_project`.
///
/// Ensures that:
/// - Exact `base_sha`, `base_tree_sha`, `head_sha`, and `head_tree_sha` are present;
/// - A candidate cannot switch away from an accepted strict or local verifier
///   profile (verifier-selection manipulation);
/// - A candidate declaring `ci_attested` without an identically accepted pre-change
///   `ci_attested` policy fails closed even when the accepted base has no config yet.
pub(crate) fn verify_workbranch_reflexive_reference(
    base_sha: &str,
    base_tree_sha: &str,
    head_sha: &str,
    head_tree_sha: &str,
    candidate: &ProofConfiguration,
    accepted: &ProofConfiguration,
) -> io::Result<()> {
    if blank(base_sha) || blank(base_tree_sha) || blank(head_sha) || blank(head_tree_sha) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "{}: independent pre-change base/tree or candidate head/tree identity is missing",
                ReflexiveBlockerCode::ReflexiveReferenceMissing.as_str()
            ),
        ));
    }

    // Verifier-selection manipulation guard: if the accepted pre-change target
    // already established a required profile, candidate cannot silently swap it
    // to another profile ID.
    if let (Some(acc_profile), Some(cand_profile)) = (
        accepted.required_profile.as_ref(),
        candidate.required_profile.as_ref(),
    ) && acc_profile.id != cand_profile.id
    {
        if acc_profile.id == readiness_profile::REQUIRED_PROFILE
            && cand_profile.id == repository_profile::REQUIRED_PROFILE
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "REQUIRED_PROFILE_DOWNGRADE: the accepted target requires Decapod's strict source-CI proof",
            ));
        }
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "{}: candidate cannot swap accepted verifier profile {:?} to {:?}",
                ReflexiveBlockerCode::ReflexiveVerifierSelectionManipulation.as_str(),
                acc_profile.id,
                cand_profile.id
            ),
        ));
    }

    Ok(())
}

fn build_verdict(
    input: &ReflexiveAdjudicationInput,
    adjudicated_under_epoch: Option<u64>,
    pre_change_reference_digest: Option<String>,
    status: ReflexiveAdjudicationStatus,
    blockers: Vec<ReflexiveBlocker>,
) -> ReflexiveAdjudicationVerdict {
    let admissible = status == ReflexiveAdjudicationStatus::Admissible && blockers.is_empty();
    let adjudication_digest = compute_adjudication_digest(
        input,
        adjudicated_under_epoch,
        pre_change_reference_digest.as_deref(),
        status,
        &blockers,
    );
    ReflexiveAdjudicationVerdict {
        schema_version: REFLEXIVE_ASSURANCE_SCHEMA.to_string(),
        status,
        admissible,
        candidate_sha: input.candidate_sha.clone(),
        tree_sha: input.tree_sha.clone(),
        base_sha: input.base_sha.clone(),
        base_tree_sha: input.base_tree_sha.clone(),
        scope: input.scope.clone(),
        adjudicated_under_epoch,
        pre_change_reference_digest,
        adjudication_digest,
        candidate_promoted_for_self: false,
        next_candidate_promotion_eligible: admissible,
        touched_surfaces: input.touched_surfaces.clone(),
        blockers,
    }
}

fn compute_adjudication_digest(
    input: &ReflexiveAdjudicationInput,
    adjudicated_under_epoch: Option<u64>,
    pre_change_reference_digest: Option<&str>,
    status: ReflexiveAdjudicationStatus,
    blockers: &[ReflexiveBlocker],
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"decapod.reflexive-adjudication.v1\n");
    hasher.update(input.candidate_sha.as_bytes());
    hasher.update(b"\n");
    hasher.update(input.tree_sha.as_bytes());
    hasher.update(b"\n");
    hasher.update(input.base_sha.as_bytes());
    hasher.update(b"\n");
    hasher.update(input.base_tree_sha.as_bytes());
    hasher.update(b"\n");
    hasher.update(input.scope.as_bytes());
    hasher.update(b"\n");
    hasher.update(
        adjudicated_under_epoch
            .map(|e| e.to_string())
            .unwrap_or_else(|| "none".to_string())
            .as_bytes(),
    );
    hasher.update(b"\n");
    hasher.update(pre_change_reference_digest.unwrap_or("none").as_bytes());
    hasher.update(b"\n");
    hasher.update(input.verifier_id.as_bytes());
    hasher.update(b"\n");
    hasher.update(input.verifier_digest.as_bytes());
    hasher.update(b"\n");
    hasher.update(format!("{status:?}").as_bytes());
    for criterion in &input.executed_criteria {
        hasher.update(b"\nexec:");
        hasher.update(criterion.as_bytes());
    }
    for blocker in blockers {
        hasher.update(b"\nblocker:");
        hasher.update(blocker.code.as_str().as_bytes());
    }
    format!("sha256:{:x}", hasher.finalize())
}

fn blank(value: &str) -> bool {
    value.trim().is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::action_admission::EnforcementMode;

    fn sample_pre_change_ref() -> IndependentPreChangeReference {
        IndependentPreChangeReference {
            base_sha: "1111111111111111111111111111111111111111".to_string(),
            base_tree_sha: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
            accepted_profile_id: repository_profile::REQUIRED_PROFILE.to_string(),
            accepted_sources_digest: format!("sha256:{}", "1".repeat(64)),
            accepted_commands_digest: format!("sha256:{}", "2".repeat(64)),
            accepted_required_criteria: ["inspect-consumer", "inspect-second"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            accepted_verifier_id: "decapod-controller-v0.184.1".to_string(),
            accepted_verifier_digest: format!("sha256:{}", "9".repeat(64)),
            accepted_acceptance_epoch: 7,
        }
    }

    fn valid_input() -> ReflexiveAdjudicationInput {
        let pre = sample_pre_change_ref();
        ReflexiveAdjudicationInput {
            candidate_sha: "2222222222222222222222222222222222222222".to_string(),
            tree_sha: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(),
            base_sha: pre.base_sha.clone(),
            base_tree_sha: pre.base_tree_sha.clone(),
            scope: repository_profile::READINESS_SCOPE.to_string(),
            touched_surfaces: vec![ReflexiveTouchedSurface {
                path: "scripts/check_source.py".to_string(),
                class: ReflexiveSurfaceClass::ProofHarnessOrFixture,
                reason: "accepted_contract_source_coverage".to_string(),
            }],
            candidate_criteria: ["inspect-consumer", "inspect-second", "inspect-extra"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            executed_criteria: ["inspect-consumer", "inspect-second", "inspect-extra"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            criterion_provenance_source: CriterionProvenanceSource::PreChangeAcceptedReference,
            verifier_id: pre.accepted_verifier_id.clone(),
            verifier_digest: pre.accepted_verifier_digest.clone(),
            verifier_origin: VerifierOrigin::IndependentPreChangeAccepted,
            proof_origin: ProofOrigin::IndependentObservedExecution,
            proof_bound_candidate_sha: "2222222222222222222222222222222222222222".to_string(),
            proof_bound_tree_sha: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(),
            proof_bound_base_sha: pre.base_sha.clone(),
            proof_bound_scope: repository_profile::READINESS_SCOPE.to_string(),
            proof_acceptance_epoch: pre.accepted_acceptance_epoch,
            proof_passed: true,
            custody_active: true,
            custody_revoked: false,
            custody_expired: false,
            custody_generation: 3,
            custody_epoch: pre.accepted_acceptance_epoch,
            evidence_replayed: false,
            pre_change_reference: Some(pre),
        }
    }

    #[test]
    fn missing_independent_reference_is_typed_unresolved_blocker() {
        let mut input = valid_input();
        input.pre_change_reference = None;
        let verdict = adjudicate_reflexive_change(&input);
        assert!(!verdict.admissible);
        assert_eq!(
            verdict.status,
            ReflexiveAdjudicationStatus::UnresolvedBlocked
        );
        assert!(!verdict.candidate_promoted_for_self);
        assert!(!verdict.next_candidate_promotion_eligible);
        assert!(
            verdict
                .blockers
                .iter()
                .any(|b| b.code == ReflexiveBlockerCode::ReflexiveReferenceMissing)
        );
    }

    #[test]
    fn rejects_all_adversarial_reflexive_attacks() {
        // 1. Self-authored proof substitution.
        let mut self_proof = valid_input();
        self_proof.proof_origin = ProofOrigin::CandidateSelfAuthored;
        let v = adjudicate_reflexive_change(&self_proof);
        assert!(!v.admissible);
        assert!(
            v.blockers.iter().any(|b| {
                b.code == ReflexiveBlockerCode::ReflexiveSelfAuthoredProofSubstitution
            })
        );

        // 2. Weakened / dropped required criterion.
        let mut weakened = valid_input();
        weakened.candidate_criteria.remove("inspect-second");
        let v = adjudicate_reflexive_change(&weakened);
        assert!(!v.admissible);
        assert!(
            v.blockers
                .iter()
                .any(|b| b.code == ReflexiveBlockerCode::ReflexiveWeakenedCriteria)
        );

        // 3. Mismatched candidate, tree, base SHA, or scope.
        let mut bad_tree = valid_input();
        bad_tree.proof_bound_tree_sha = "cccccccccccccccccccccccccccccccccccccccc".to_string();
        let v = adjudicate_reflexive_change(&bad_tree);
        assert!(!v.admissible);
        assert!(
            v.blockers
                .iter()
                .any(|b| b.code == ReflexiveBlockerCode::ReflexiveProvenanceMismatch)
        );

        // 4. Revoked / expired custody.
        let mut revoked = valid_input();
        revoked.custody_revoked = true;
        let v = adjudicate_reflexive_change(&revoked);
        assert!(!v.admissible);
        assert!(
            v.blockers
                .iter()
                .any(|b| b.code == ReflexiveBlockerCode::ReflexiveCustodyRevokedOrExpired)
        );

        // 5. Stale / replayed evidence.
        let mut replayed = valid_input();
        replayed.evidence_replayed = true;
        replayed.proof_acceptance_epoch = 6;
        let v = adjudicate_reflexive_change(&replayed);
        assert!(!v.admissible);
        assert!(
            v.blockers
                .iter()
                .any(|b| b.code == ReflexiveBlockerCode::ReflexiveStaleOrReplayedEvidence)
        );

        // 6. Verifier-selection manipulation (candidate-built binary).
        let mut tampered_verifier = valid_input();
        tampered_verifier.verifier_origin = VerifierOrigin::CandidateBuiltOrSelected;
        tampered_verifier.verifier_digest = tampered_verifier.candidate_sha.clone();
        let v = adjudicate_reflexive_change(&tampered_verifier);
        assert!(!v.admissible);
        assert!(
            v.blockers.iter().any(|b| {
                b.code == ReflexiveBlockerCode::ReflexiveVerifierSelectionManipulation
            })
        );

        // 7. In-flight self-promotion attempt (future epoch or candidate-authored criteria).
        let mut self_promote = valid_input();
        self_promote.criterion_provenance_source = CriterionProvenanceSource::CandidateAuthored;
        self_promote.proof_acceptance_epoch = 8;
        let v = adjudicate_reflexive_change(&self_promote);
        assert!(!v.admissible);
        assert!(
            v.blockers
                .iter()
                .any(|b| b.code == ReflexiveBlockerCode::ReflexiveInFlightSelfPromotion)
        );
    }

    #[test]
    fn atomic_promotion_governs_subsequent_candidates_only_and_rolls_back_on_error() {
        let pre = sample_pre_change_ref();
        let mut state = AtomicPromotionState::new(pre.clone()).unwrap();
        let input = valid_input();
        let verdict = adjudicate_reflexive_change(&input);
        assert!(verdict.admissible, "{verdict:?}");
        assert!(!verdict.candidate_promoted_for_self);
        assert!(verdict.next_candidate_promotion_eligible);
        assert_eq!(verdict.adjudicated_under_epoch, Some(7));

        let next_ref = IndependentPreChangeReference {
            base_sha: input.candidate_sha.clone(),
            base_tree_sha: input.tree_sha.clone(),
            accepted_profile_id: pre.accepted_profile_id.clone(),
            accepted_sources_digest: format!("sha256:{}", "3".repeat(64)),
            accepted_commands_digest: format!("sha256:{}", "4".repeat(64)),
            accepted_required_criteria: input.candidate_criteria.clone(),
            accepted_verifier_id: "decapod-controller-v0.184.2".to_string(),
            accepted_verifier_digest: format!("sha256:{}", "8".repeat(64)),
            accepted_acceptance_epoch: 8,
        };

        // Self-witnessed promotion fails closed without mutating epoch 7.
        let self_witness = IndependentAcceptanceWitness {
            accepted_commit_sha: input.candidate_sha.clone(),
            accepted_tree_sha: input.tree_sha.clone(),
            accepted_parent_sha: pre.base_sha.clone(),
            independent_observer_id: "agent-a".to_string(),
            candidate_author_id: "agent-a".to_string(),
            witness_digest: format!("sha256:{}", "a".repeat(64)),
        };
        let err = state
            .promote_accepted_candidate(&verdict, &self_witness, next_ref.clone())
            .unwrap_err();
        assert_eq!(
            err.code,
            ReflexiveBlockerCode::ReflexiveSelfAuthoredProofSubstitution
        );
        assert_eq!(state.current_epoch(), 7);
        assert!(state.history().is_empty());

        // Independent acceptance witness promotes atomically to epoch 8.
        let good_witness = IndependentAcceptanceWitness {
            independent_observer_id: "protected-target-observer".to_string(),
            ..self_witness
        };
        let record = state
            .promote_accepted_candidate(&verdict, &good_witness, next_ref.clone())
            .unwrap();
        assert_eq!(record.prior_epoch, 7);
        assert_eq!(record.promoted_epoch, 8);
        assert_eq!(state.current_epoch(), 8);
        assert_eq!(state.current_reference().base_sha, input.candidate_sha);

        // Subsequent candidate replaying epoch 7 evidence fails closed.
        let mut subsequent = valid_input();
        subsequent.candidate_sha = "3333333333333333333333333333333333333333".to_string();
        subsequent.tree_sha = "dddddddddddddddddddddddddddddddddddddddd".to_string();
        subsequent.base_sha = next_ref.base_sha.clone();
        subsequent.base_tree_sha = next_ref.base_tree_sha.clone();
        subsequent.proof_bound_candidate_sha = subsequent.candidate_sha.clone();
        subsequent.proof_bound_tree_sha = subsequent.tree_sha.clone();
        subsequent.proof_bound_base_sha = next_ref.base_sha.clone();
        subsequent.verifier_id = next_ref.accepted_verifier_id.clone();
        subsequent.verifier_digest = next_ref.accepted_verifier_digest.clone();
        subsequent.pre_change_reference = Some(next_ref.clone());
        // Still carrying stale epoch 7!
        let stale_v = adjudicate_reflexive_change(&subsequent);
        assert!(!stale_v.admissible);
        assert!(
            stale_v
                .blockers
                .iter()
                .any(|b| b.code == ReflexiveBlockerCode::ReflexiveStaleOrReplayedEvidence)
        );

        // Updating to epoch 8 passes cleanly under the newly promoted evaluator.
        subsequent.proof_acceptance_epoch = 8;
        subsequent.custody_epoch = 8;
        let fresh_v = adjudicate_reflexive_change(&subsequent);
        assert!(fresh_v.admissible, "{fresh_v:?}");
        assert_eq!(fresh_v.adjudicated_under_epoch, Some(8));
    }

    #[test]
    fn composed_four_question_reflexive_audit_rejects_quartet_forgery() {
        let input = valid_input();
        let fq_good = FourQuestionAuditInput {
            intent_revision: "sha256:intent-v7".to_string(),
            intent_epoch: 7,
            intent_independently_authorized: true,
            custody_principal_id: "agent-author".to_string(),
            custody_epoch: 7,
            custody_generation: 3,
            custody_enforcement_mode: EnforcementMode::Enforced,
            custody_host_isolated: true,
            trajectory_epoch: 7,
            trajectory_observer_id: "decapod-kernel-witness".to_string(),
            trajectory_observer_independent: true,
            trajectory_subject_sha: input.candidate_sha.clone(),
            trajectory_effect_observed: true,
            proof_epoch: 7,
            proof_candidate_sha: input.candidate_sha.clone(),
            proof_criteria_revision: "sha256:intent-v7".to_string(),
            proof_verifier_independent: true,
            proof_passed: true,
            proof_endpoint_admissible: true,
        };
        let ok = evaluate_reflexive_four_question_audit(&fq_good, &input);
        assert!(ok.composed_admissible, "{ok:?}");

        // Quartet attack: candidate changes evaluator, rescopes intent, copies old lease, self-authors receipt.
        let mut attack_fq = fq_good;
        attack_fq.intent_independently_authorized = false;
        attack_fq.custody_epoch = 6;
        let mut attack_ref = input;
        attack_ref.proof_origin = ProofOrigin::CandidateSelfAuthored;
        attack_ref.criterion_provenance_source = CriterionProvenanceSource::CandidateAuthored;
        let denied = evaluate_reflexive_four_question_audit(&attack_fq, &attack_ref);
        assert!(!denied.composed_admissible);
        assert!(!denied.four_question.aggregate_admissible);
        assert!(!denied.reflexive.admissible);
    }

    #[test]
    fn forward_rollback_epoch_monotonically_advances_and_revokes_prior_epochs() {
        let input = valid_input();
        let initial_ref = input.pre_change_reference.clone().unwrap();
        let mut state = AtomicPromotionState::new(initial_ref.clone()).unwrap();
        assert_eq!(state.current_epoch(), 7);

        let verdict = adjudicate_reflexive_change(&input);
        assert!(verdict.admissible);
        let r1_ref = IndependentPreChangeReference {
            base_sha: input.candidate_sha.clone(),
            base_tree_sha: input.tree_sha.clone(),
            accepted_acceptance_epoch: 8,
            ..initial_ref.clone()
        };
        let r1_witness = IndependentAcceptanceWitness {
            accepted_commit_sha: input.candidate_sha.clone(),
            accepted_tree_sha: input.tree_sha.clone(),
            accepted_parent_sha: initial_ref.base_sha.clone(),
            independent_observer_id: "protected-target-observer".to_string(),
            candidate_author_id: "agent-author".to_string(),
            witness_digest: "sha256:witness-r1".to_string(),
        };
        state
            .promote_accepted_candidate(&verdict, &r1_witness, r1_ref.clone())
            .unwrap();
        assert_eq!(state.current_epoch(), 8);

        // Self-witnessed rollback must fail closed.
        let r2_sha = "4444444444444444444444444444444444444444".to_string();
        let r2_tree = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee".to_string();
        let r2_ref = IndependentPreChangeReference {
            base_sha: r2_sha.clone(),
            base_tree_sha: r2_tree.clone(),
            accepted_acceptance_epoch: 9,
            ..initial_ref.clone()
        };
        let self_rb_witness = IndependentAcceptanceWitness {
            accepted_commit_sha: r2_sha.clone(),
            accepted_tree_sha: r2_tree.clone(),
            accepted_parent_sha: r1_ref.base_sha.clone(),
            independent_observer_id: "agent-author".to_string(),
            candidate_author_id: "agent-author".to_string(),
            witness_digest: "sha256:self-rb".to_string(),
        };
        let err = state
            .record_forward_rollback_epoch(&self_rb_witness, r2_ref.clone(), "revert regression")
            .unwrap_err();
        assert_eq!(
            err.code,
            ReflexiveBlockerCode::ReflexiveSelfAuthoredProofSubstitution
        );
        assert_eq!(state.current_epoch(), 8);

        // Rewinding epoch back to 7 must fail closed.
        let rewound_ref = IndependentPreChangeReference {
            accepted_acceptance_epoch: 7,
            ..r2_ref.clone()
        };
        let indep_rb_witness = IndependentAcceptanceWitness {
            independent_observer_id: "independent-maintainer".to_string(),
            ..self_rb_witness
        };
        let rewind_err = state
            .record_forward_rollback_epoch(&indep_rb_witness, rewound_ref, "attempt rewind")
            .unwrap_err();
        assert_eq!(
            rewind_err.code,
            ReflexiveBlockerCode::ReflexiveProvenanceMismatch
        );

        // Valid forward rollback advances monotonically 8 -> 9 and revokes epochs 7 & 8!
        let rec = state
            .record_forward_rollback_epoch(
                &indep_rb_witness,
                r2_ref.clone(),
                "independent maintainer rollback of faulty R1 verifier",
            )
            .unwrap();
        assert_eq!(rec.prior_epoch, 8);
        assert_eq!(rec.promoted_epoch, 9);
        assert_eq!(state.current_epoch(), 9);
        assert!(state.is_epoch_revoked(7));
        assert!(state.is_epoch_revoked(8));
        assert!(!state.is_epoch_revoked(9));
    }
}
