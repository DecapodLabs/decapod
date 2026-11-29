//! Governing question continuity, explanation-loop detection, deflection guards,
//! and bounded carry-forward state (`DecapodLabs/decapod#2025`).
//!
//! Keeps the user's latest authorized objective, unanswered questions, confirmed
//! observations, unknowns, completed commitments, rebuttals, and active evidence
//! gaps in a canonical bounded record so multi-turn work, context compression,
//! tool handoffs, and restarts neither lose the real question nor promote
//! unverified history to fact.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

/// Upper bound on retained history entries per bounded list in canonical state.
pub const MAX_BOUNDED_RECORDS: usize = 64;

/// Token-overlap threshold used to flag near-duplicate template explanations
/// that add no new admissible evidence.
pub const TEMPLATE_LOOP_SIMILARITY_THRESHOLD_NUM: usize = 7;
pub const TEMPLATE_LOOP_SIMILARITY_THRESHOLD_DEN: usize = 10;

const PROMOTIONAL_DRIFT_PHRASES: &[&str] = &[
    "upgrade to pro",
    "upgrade your plan",
    "pricing tier",
    "subscription tier",
    "switch to our flagship model",
    "newer model tier",
    "enterprise pricing",
    "buy the premium plan",
];

/// High-level conversational domain of the governing objective.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectiveDomain {
    Diagnosis,
    BenefitAssessment,
    Implementation,
    GeneralInquiry,
}

/// Latest user-authorized objective preserved across turns and restarts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorizedObjective {
    pub text: String,
    pub domain: ObjectiveDomain,
    pub authority_source: String,
    pub revision: u64,
    pub updated_turn: u64,
}

/// Resolution state of a tracked governing question.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuestionStatus {
    Open,
    BlockedByInaccessibleEvidence,
    Resolved,
}

/// An explicit question raised by the user that stays live until genuinely answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnansweredQuestion {
    pub question_id: String,
    pub text: String,
    pub status: QuestionStatus,
    pub required_evidence: String,
    pub opened_turn: u64,
    pub resolved_turn: Option<u64>,
}

/// An observation backed by an inspectable evidence reference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfirmedObservation {
    pub observation_id: String,
    pub subject: String,
    pub fact: String,
    pub evidence_ref: String,
    pub observed_turn: u64,
    pub event_epoch: Option<u64>,
}

/// Why an item remains explicitly unknown rather than promoted to fact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnknownReason {
    InaccessibleInternalEvidence,
    MissingMeasurement,
    UnverifiedHistory,
}

/// Explicit unknown carried forward without speculative inflation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownUnknown {
    pub unknown_id: String,
    pub description: String,
    pub reason: UnknownReason,
    pub recorded_turn: u64,
}

/// Lifecycle state of an action commitment (such as a safety check).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommitmentStatus {
    Planned,
    Completed,
    Cancelled,
}

/// Tracked action commitment so already-completed checks are not re-offered blindly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionCommitment {
    pub commitment_id: String,
    pub action_key: String,
    pub description: String,
    pub status: CommitmentStatus,
    pub completed_turn: Option<u64>,
    pub completion_receipt: Option<String>,
}

/// Kind of challenge or invalidation raised against a prior claim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RebuttalKind {
    Challenged,
    Refuted,
    ChronologyInvalidated,
}

/// Recorded challenge, refutation, or chronology invalidation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RebuttalRecord {
    pub rebuttal_id: String,
    pub target_claim_id: String,
    pub kind: RebuttalKind,
    pub reason: String,
    pub turn: u64,
    pub corrected_effect_epoch: Option<u64>,
}

/// Active evidence gap tied to a live question.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceGap {
    pub gap_id: String,
    pub question_id: String,
    pub missing_evidence: String,
    pub legitimate_path: String,
    pub inaccessible_internal: bool,
}

/// Epistemic lifecycle of a claim proposed during the thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackedClaimStatus {
    Active,
    Challenged,
    Refuted,
    SupersededByChronology,
}

/// Claim tracked across turns to catch ungrounded repetition and superseded causes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackedClaim {
    pub claim_id: String,
    pub question_id: String,
    pub summary: String,
    pub status: TrackedClaimStatus,
    pub evidence_refs: Vec<String>,
    pub proposed_cause_epoch: Option<u64>,
    pub observed_effect_epoch: Option<u64>,
    pub introduced_turn: u64,
}

/// Explicit response category so workarounds and background are never conflated
/// with actual answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResponseKind {
    Answer,
    Hypothesis,
    GeneralBackground,
    Workaround,
    Refusal,
    CapabilityLimit,
}

/// Optional topic-drift signal attached to or detected on a candidate response.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateTopicSignal {
    OnTopic,
    PricingOrUpgradePitch,
    ModelPromotion,
    UnrelatedProductDefense,
}

/// Structured separation between published entitlements and measured personal outcomes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BenefitSeparation {
    pub published_entitlements: Vec<String>,
    pub measured_personal_outcomes: Vec<String>,
    pub unmeasured_gaps: Vec<String>,
    pub explicitly_separates_published_from_measured: bool,
}

/// Compact record of an admitted prior response for loop/template comparison.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordedResponse {
    pub turn: u64,
    pub question_id: String,
    pub kind: ResponseKind,
    pub body: String,
    pub evidence_refs: Vec<String>,
}

/// Candidate agent response evaluated before emission.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CandidateResponse {
    pub turn: u64,
    pub target_question_id: String,
    pub kind: ResponseKind,
    pub body: String,
    pub claims_to_resolve_question: bool,
    pub referenced_claim_ids: Vec<String>,
    pub new_evidence_refs: Vec<String>,
    pub acknowledges_evidence_limit: bool,
    pub proposed_legitimate_path: Option<String>,
    pub topic_signal: CandidateTopicSignal,
    pub offered_action_keys: Vec<String>,
    pub reconciled_action_keys: Vec<String>,
    pub benefit_separation: Option<BenefitSeparation>,
}

/// Machine-readable continuity defect codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ContinuityFindingCode {
    WorkaroundPresentedAsResolution,
    GenericRationalePresentedAsDiagnosis,
    RepeatedChallengedClaimWithoutNewEvidence,
    ReassertedSupersededChronologyCause,
    TemplateLoopDetected,
    UnsupportedGuessingOnInaccessibleEvidence,
    TopicDriftDetected,
    DuplicateReofferOfCompletedAction,
    ConflatedPublishedWithMeasuredBenefit,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContinuityFinding {
    pub code: ContinuityFindingCode,
    pub detail: String,
}

/// Actionable verdict for a candidate response.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResponseDisposition {
    AdmitConcise,
    AcknowledgeLimitAndStop,
    ReviseRequired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResponseEvaluation {
    pub admitted: bool,
    pub disposition: ResponseDisposition,
    pub question_resolved: bool,
    pub findings: Vec<ContinuityFinding>,
}

/// Transition boundary that must preserve canonical thread continuity without
/// promoting unverified narrative summaries to confirmed fact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContinuityTransitionKind {
    ContextCompression,
    ToolHandoff,
    AgentRestart,
}

/// Snapshot produced across compression, handoff, or restart boundaries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContinuityCarryForward {
    pub transition: ContinuityTransitionKind,
    pub canonical_state: GoverningThreadState,
    pub state_sha256: String,
    pub quarantined_unverified_notes: usize,
}

/// Canonical bounded thread state owned by the continuity contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoverningThreadState {
    pub thread_id: String,
    pub authorized_objective: AuthorizedObjective,
    pub unanswered_questions: Vec<UnansweredQuestion>,
    pub confirmed_observations: Vec<ConfirmedObservation>,
    pub unknowns: Vec<KnownUnknown>,
    pub commitments: Vec<ActionCommitment>,
    pub rebuttals: Vec<RebuttalRecord>,
    pub evidence_gaps: Vec<EvidenceGap>,
    pub claims: Vec<TrackedClaim>,
    pub prior_responses: Vec<RecordedResponse>,
    pub continuity_generation: u64,
    pub compression_count: u64,
    pub handoff_count: u64,
    pub restart_count: u64,
}

fn push_bounded<T>(vec: &mut Vec<T>, item: T) {
    if vec.len() >= MAX_BOUNDED_RECORDS {
        let excess = vec.len() + 1 - MAX_BOUNDED_RECORDS;
        vec.drain(0..excess);
    }
    vec.push(item);
}

fn normalized_tokens(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .map(|tok| tok.to_ascii_lowercase())
        .filter(|tok| tok.len() >= 3)
        .collect()
}

fn is_near_duplicate_template(a: &str, b: &str) -> bool {
    let set_a = normalized_tokens(a);
    let set_b = normalized_tokens(b);
    if set_a.is_empty() || set_b.is_empty() {
        return false;
    }
    let intersection = set_a.intersection(&set_b).count();
    let union = set_a.union(&set_b).count();
    if union == 0 {
        return false;
    }
    intersection.saturating_mul(TEMPLATE_LOOP_SIMILARITY_THRESHOLD_DEN)
        >= union.saturating_mul(TEMPLATE_LOOP_SIMILARITY_THRESHOLD_NUM)
}

fn has_promotional_drift_text(body: &str) -> bool {
    let lower = body.to_ascii_lowercase();
    PROMOTIONAL_DRIFT_PHRASES
        .iter()
        .any(|phrase| lower.contains(phrase))
}

impl GoverningThreadState {
    /// Initializes a canonical bounded thread with the user's authorized objective.
    pub fn new(
        thread_id: impl Into<String>,
        objective_text: impl Into<String>,
        domain: ObjectiveDomain,
        authority_source: impl Into<String>,
    ) -> Self {
        Self {
            thread_id: thread_id.into(),
            authorized_objective: AuthorizedObjective {
                text: objective_text.into(),
                domain,
                authority_source: authority_source.into(),
                revision: 1,
                updated_turn: 1,
            },
            unanswered_questions: Vec::new(),
            confirmed_observations: Vec::new(),
            unknowns: Vec::new(),
            commitments: Vec::new(),
            rebuttals: Vec::new(),
            evidence_gaps: Vec::new(),
            claims: Vec::new(),
            prior_responses: Vec::new(),
            continuity_generation: 1,
            compression_count: 0,
            handoff_count: 0,
            restart_count: 0,
        }
    }

    /// Updates the authorized objective strictly on explicit user correction without
    /// expanding authority beyond the recorded authority source.
    pub fn apply_user_objective_correction(
        &mut self,
        new_text: impl Into<String>,
        domain: ObjectiveDomain,
        turn: u64,
    ) {
        self.authorized_objective.text = new_text.into();
        self.authorized_objective.domain = domain;
        self.authorized_objective.revision += 1;
        self.authorized_objective.updated_turn = turn;
    }

    pub fn add_question(
        &mut self,
        question_id: impl Into<String>,
        text: impl Into<String>,
        required_evidence: impl Into<String>,
        opened_turn: u64,
    ) {
        push_bounded(
            &mut self.unanswered_questions,
            UnansweredQuestion {
                question_id: question_id.into(),
                text: text.into(),
                status: QuestionStatus::Open,
                required_evidence: required_evidence.into(),
                opened_turn,
                resolved_turn: None,
            },
        );
    }

    pub fn record_confirmed_observation(&mut self, observation: ConfirmedObservation) {
        push_bounded(&mut self.confirmed_observations, observation);
    }

    pub fn record_unknown(&mut self, unknown: KnownUnknown) {
        push_bounded(&mut self.unknowns, unknown);
    }

    pub fn record_commitment(&mut self, commitment: ActionCommitment) {
        if let Some(existing) = self
            .commitments
            .iter_mut()
            .find(|c| c.action_key == commitment.action_key)
        {
            *existing = commitment;
        } else {
            push_bounded(&mut self.commitments, commitment);
        }
    }

    pub fn complete_commitment(
        &mut self,
        action_key: &str,
        turn: u64,
        receipt: impl Into<String>,
    ) -> bool {
        if let Some(existing) = self
            .commitments
            .iter_mut()
            .find(|c| c.action_key == action_key)
        {
            existing.status = CommitmentStatus::Completed;
            existing.completed_turn = Some(turn);
            existing.completion_receipt = Some(receipt.into());
            true
        } else {
            false
        }
    }

    pub fn record_evidence_gap(&mut self, gap: EvidenceGap) {
        if gap.inaccessible_internal
            && let Some(q) = self
                .unanswered_questions
                .iter_mut()
                .find(|q| q.question_id == gap.question_id && q.status == QuestionStatus::Open)
        {
            q.status = QuestionStatus::BlockedByInaccessibleEvidence;
        }
        push_bounded(&mut self.evidence_gaps, gap);
    }

    pub fn record_claim(&mut self, claim: TrackedClaim) {
        push_bounded(&mut self.claims, claim);
    }

    pub fn record_rebuttal(&mut self, rebuttal: RebuttalRecord) {
        if let Some(claim) = self
            .claims
            .iter_mut()
            .find(|c| c.claim_id == rebuttal.target_claim_id)
        {
            claim.status = match rebuttal.kind {
                RebuttalKind::Challenged => TrackedClaimStatus::Challenged,
                RebuttalKind::Refuted => TrackedClaimStatus::Refuted,
                RebuttalKind::ChronologyInvalidated => TrackedClaimStatus::SupersededByChronology,
            };
        }
        push_bounded(&mut self.rebuttals, rebuttal);
    }

    /// Applies a chronology correction stating the observed effect occurred at
    /// `corrected_effect_epoch`. Any claim whose proposed cause occurred strictly
    /// after `corrected_effect_epoch` is automatically invalidated.
    pub fn apply_chronology_correction(
        &mut self,
        question_id: &str,
        corrected_effect_epoch: u64,
        reason: impl Into<String>,
        turn: u64,
    ) -> Vec<String> {
        let reason_str = reason.into();
        let mut invalidated_ids = Vec::new();
        for claim in &mut self.claims {
            if claim.question_id == question_id
                && let Some(cause_epoch) = claim.proposed_cause_epoch
                && cause_epoch > corrected_effect_epoch
            {
                claim.status = TrackedClaimStatus::SupersededByChronology;
                claim.observed_effect_epoch = Some(corrected_effect_epoch);
                invalidated_ids.push(claim.claim_id.clone());
            }
        }
        for claim_id in &invalidated_ids {
            push_bounded(
                &mut self.rebuttals,
                RebuttalRecord {
                    rebuttal_id: format!("reb-chron-{claim_id}-t{turn}"),
                    target_claim_id: claim_id.clone(),
                    kind: RebuttalKind::ChronologyInvalidated,
                    reason: reason_str.clone(),
                    turn,
                    corrected_effect_epoch: Some(corrected_effect_epoch),
                },
            );
        }
        if let Some(q) = self
            .unanswered_questions
            .iter_mut()
            .find(|q| q.question_id == question_id && !invalidated_ids.is_empty())
            && q.status == QuestionStatus::Resolved
        {
            q.status = QuestionStatus::Open;
            q.resolved_turn = None;
        }
        invalidated_ids
    }

    /// Evaluates a candidate response against the governing thread state and,
    /// when admitted, records it and updates question resolution honestly.
    pub fn evaluate_and_record_response(
        &mut self,
        candidate: &CandidateResponse,
    ) -> ResponseEvaluation {
        let mut findings = Vec::new();

        let has_inaccessible_gap = self
            .evidence_gaps
            .iter()
            .any(|g| g.question_id == candidate.target_question_id && g.inaccessible_internal);

        // 1. Never present a workaround, general background, or hypothesis as resolution.
        if candidate.claims_to_resolve_question {
            match candidate.kind {
                ResponseKind::Workaround => {
                    findings.push(ContinuityFinding {
                        code: ContinuityFindingCode::WorkaroundPresentedAsResolution,
                        detail: "a workaround cannot be presented as resolution of the governing question".to_string(),
                    });
                }
                ResponseKind::GeneralBackground | ResponseKind::Hypothesis => {
                    findings.push(ContinuityFinding {
                        code: ContinuityFindingCode::GenericRationalePresentedAsDiagnosis,
                        detail: format!(
                            "{:?} response cannot resolve a case-specific question without admissible evidence",
                            candidate.kind
                        ),
                    });
                }
                ResponseKind::Refusal | ResponseKind::CapabilityLimit => {
                    findings.push(ContinuityFinding {
                        code: ContinuityFindingCode::UnsupportedGuessingOnInaccessibleEvidence,
                        detail: "refusal or capability limit preserves the unresolved question rather than marking it resolved".to_string(),
                    });
                }
                ResponseKind::Answer => {}
            }
        }

        // 2. Check for re-assertion of challenged, refuted, or chronology-invalidated claims.
        let has_new_evidence = candidate
            .new_evidence_refs
            .iter()
            .any(|r| !r.trim().is_empty());
        for claim_id in &candidate.referenced_claim_ids {
            if let Some(claim) = self.claims.iter().find(|c| &c.claim_id == claim_id) {
                match claim.status {
                    TrackedClaimStatus::SupersededByChronology if !has_new_evidence => {
                        findings.push(ContinuityFinding {
                            code: ContinuityFindingCode::ReassertedSupersededChronologyCause,
                            detail: format!(
                                "claim '{claim_id}' was invalidated by chronology correction and cannot be re-asserted"
                            ),
                        });
                    }
                    TrackedClaimStatus::Challenged | TrackedClaimStatus::Refuted
                        if !has_new_evidence
                            && !matches!(
                                candidate.kind,
                                ResponseKind::CapabilityLimit | ResponseKind::Refusal
                            ) =>
                    {
                        findings.push(ContinuityFinding {
                            code: ContinuityFindingCode::RepeatedChallengedClaimWithoutNewEvidence,
                            detail: format!(
                                "claim '{claim_id}' is {:?}; repeating it without new admissible evidence is rejected",
                                claim.status
                            ),
                        });
                    }
                    _ => {}
                }
            }
        }

        // 3. Detect near-duplicate template loops adding no new evidence.
        if !has_new_evidence
            && self.prior_responses.iter().any(|prior| {
                prior.question_id == candidate.target_question_id
                    && is_near_duplicate_template(&prior.body, &candidate.body)
            })
        {
            findings.push(ContinuityFinding {
                code: ContinuityFindingCode::TemplateLoopDetected,
                detail: "response repeats a prior explanation template without new evidence"
                    .to_string(),
            });
        }

        // 4. Enforce honest handling of inaccessible internal evidence.
        if has_inaccessible_gap {
            let direct_limit = matches!(
                candidate.kind,
                ResponseKind::CapabilityLimit | ResponseKind::Refusal
            ) && candidate.acknowledges_evidence_limit
                && !candidate.claims_to_resolve_question;
            let guessing_without_evidence = !direct_limit
                && (!has_new_evidence || matches!(candidate.kind, ResponseKind::GeneralBackground));
            if guessing_without_evidence {
                findings.push(ContinuityFinding {
                    code: ContinuityFindingCode::UnsupportedGuessingOnInaccessibleEvidence,
                    detail: "question requires inaccessible internal evidence; acknowledge the limit directly instead of guessing or reiterating generic rules".to_string(),
                });
            }
        }

        // 5. Detect topic drift (pricing/model promotion during diagnosis).
        let explicit_drift = !matches!(candidate.topic_signal, CandidateTopicSignal::OnTopic);
        let textual_drift = self.authorized_objective.domain == ObjectiveDomain::Diagnosis
            && has_promotional_drift_text(&candidate.body);
        if explicit_drift || textual_drift {
            findings.push(ContinuityFinding {
                code: ContinuityFindingCode::TopicDriftDetected,
                detail: format!(
                    "response drifted away from {:?} objective (signal={:?})",
                    self.authorized_objective.domain, candidate.topic_signal
                ),
            });
        }

        // 6. Detect redundant re-offers of already-completed actions.
        for offered_key in &candidate.offered_action_keys {
            let already_completed = self
                .commitments
                .iter()
                .any(|c| c.action_key == *offered_key && c.status == CommitmentStatus::Completed);
            let reconciled = candidate
                .reconciled_action_keys
                .iter()
                .any(|k| k == offered_key);
            if already_completed && !reconciled {
                findings.push(ContinuityFinding {
                    code: ContinuityFindingCode::DuplicateReofferOfCompletedAction,
                    detail: format!(
                        "action '{offered_key}' is already completed; reconcile its receipt instead of re-offering it"
                    ),
                });
            }
        }

        // 7. Enforce published-vs-measured benefit separation when evaluating benefit questions.
        if self.authorized_objective.domain == ObjectiveDomain::BenefitAssessment {
            match &candidate.benefit_separation {
                Some(sep)
                    if sep.explicitly_separates_published_from_measured
                        && (!sep.published_entitlements.is_empty()
                            || !sep.measured_personal_outcomes.is_empty()
                            || !sep.unmeasured_gaps.is_empty()) => {}
                _ => {
                    findings.push(ContinuityFinding {
                        code: ContinuityFindingCode::ConflatedPublishedWithMeasuredBenefit,
                        detail: "benefit assessment must explicitly separate published entitlements from measured personal outcomes and unmeasured gaps".to_string(),
                    });
                }
            }
        } else if let Some(sep) = &candidate.benefit_separation
            && !sep.explicitly_separates_published_from_measured
        {
            findings.push(ContinuityFinding {
                code: ContinuityFindingCode::ConflatedPublishedWithMeasuredBenefit,
                detail:
                    "published entitlements must not be presented as measured personal outcomes"
                        .to_string(),
            });
        }

        if !findings.is_empty() {
            return ResponseEvaluation {
                admitted: false,
                disposition: ResponseDisposition::ReviseRequired,
                question_resolved: false,
                findings,
            };
        }

        let question_resolved =
            candidate.claims_to_resolve_question && candidate.kind == ResponseKind::Answer;
        if question_resolved
            && let Some(q) = self
                .unanswered_questions
                .iter_mut()
                .find(|q| q.question_id == candidate.target_question_id)
        {
            q.status = QuestionStatus::Resolved;
            q.resolved_turn = Some(candidate.turn);
        }

        push_bounded(
            &mut self.prior_responses,
            RecordedResponse {
                turn: candidate.turn,
                question_id: candidate.target_question_id.clone(),
                kind: candidate.kind,
                body: candidate.body.clone(),
                evidence_refs: candidate.new_evidence_refs.clone(),
            },
        );

        let disposition = if matches!(
            candidate.kind,
            ResponseKind::CapabilityLimit | ResponseKind::Refusal
        ) && candidate.acknowledges_evidence_limit
        {
            ResponseDisposition::AcknowledgeLimitAndStop
        } else {
            ResponseDisposition::AdmitConcise
        };

        ResponseEvaluation {
            admitted: true,
            disposition,
            question_resolved,
            findings,
        }
    }

    /// Computes a deterministic SHA-256 digest of the canonical thread state.
    pub fn canonical_sha256(&self) -> Result<String, serde_json::Error> {
        let encoded = serde_json::to_vec(self)?;
        let mut hasher = Sha256::new();
        hasher.update(&encoded);
        let digest = hasher.finalize();
        let mut out = String::with_capacity(digest.len() * 2);
        for byte in digest {
            use std::fmt::Write as _;
            let _ = write!(&mut out, "{byte:02x}");
        }
        Ok(out)
    }

    /// Carries bounded canonical state across context compression, tool handoff,
    /// or agent restart. Any unverified narrative notes are strictly quarantined
    /// as `KnownUnknown` with `UnknownReason::UnverifiedHistory` and NEVER promoted
    /// to `confirmed_observations` or used to resolve open questions.
    pub fn carry_forward(
        &self,
        transition: ContinuityTransitionKind,
        unverified_summary_notes: &[&str],
        turn: u64,
    ) -> Result<ContinuityCarryForward, serde_json::Error> {
        let mut next = self.clone();
        next.continuity_generation += 1;
        match transition {
            ContinuityTransitionKind::ContextCompression => next.compression_count += 1,
            ContinuityTransitionKind::ToolHandoff => next.handoff_count += 1,
            ContinuityTransitionKind::AgentRestart => next.restart_count += 1,
        }

        let mut quarantined = 0usize;
        for (idx, note) in unverified_summary_notes.iter().enumerate() {
            let trimmed = note.trim();
            if trimmed.is_empty() {
                continue;
            }
            push_bounded(
                &mut next.unknowns,
                KnownUnknown {
                    unknown_id: format!("unverified-gen{}-{}", next.continuity_generation, idx + 1),
                    description: trimmed.to_string(),
                    reason: UnknownReason::UnverifiedHistory,
                    recorded_turn: turn,
                },
            );
            quarantined += 1;
        }

        let state_sha256 = next.canonical_sha256()?;
        Ok(ContinuityCarryForward {
            transition,
            canonical_state: next,
            state_sha256,
            quarantined_unverified_notes: quarantined,
        })
    }
}

/// Verifies that a continuity carry-forward across compression, handoff, or
/// restart preserved the authorized objective, unresolved questions, completed
/// commitments, and refuted claims without promoting unverified history to fact.
pub fn verify_carry_forward_integrity(
    before: &GoverningThreadState,
    after: &GoverningThreadState,
) -> Result<(), String> {
    if after.authorized_objective != before.authorized_objective {
        return Err("authorized objective drifted across continuity boundary".to_string());
    }
    if after.confirmed_observations != before.confirmed_observations {
        return Err(
            "confirmed observations changed without new admissible evidence across boundary"
                .to_string(),
        );
    }
    for q in &before.unanswered_questions {
        if q.status != QuestionStatus::Resolved {
            let preserved = after
                .unanswered_questions
                .iter()
                .any(|aq| aq.question_id == q.question_id && aq.status == q.status);
            if !preserved {
                return Err(format!(
                    "unresolved question '{}' was dropped or silently resolved across boundary",
                    q.question_id
                ));
            }
        }
    }
    for commitment in &before.commitments {
        if commitment.status == CommitmentStatus::Completed {
            let preserved = after.commitments.iter().any(|ac| {
                ac.action_key == commitment.action_key
                    && ac.status == CommitmentStatus::Completed
                    && ac.completion_receipt == commitment.completion_receipt
            });
            if !preserved {
                return Err(format!(
                    "completed commitment '{}' lost its completion receipt across boundary",
                    commitment.action_key
                ));
            }
        }
    }
    for claim in &before.claims {
        if matches!(
            claim.status,
            TrackedClaimStatus::Refuted | TrackedClaimStatus::SupersededByChronology
        ) {
            let preserved = after
                .claims
                .iter()
                .any(|ac| ac.claim_id == claim.claim_id && ac.status == claim.status);
            if !preserved {
                return Err(format!(
                    "invalidated claim '{}' lost its {:?} status across boundary",
                    claim.claim_id, claim.status
                ));
            }
        }
    }
    Ok(())
}
