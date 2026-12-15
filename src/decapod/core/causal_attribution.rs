//! Bounded causal attribution verification with chronology, scope, metric
//! separation, traceable causal warrants, competing explanations, and
//! counterevidence retraction (#2024).
//!
//! This module provides bounded deterministic checks over existing Decapod
//! knowledge, provenance, and event-journal primitives. It is not a universal
//! causal-inference oracle. It enforces four core invariants:
//!
//! 1. Temporal feasibility: a later event cannot explain an earlier observed
//!    state without an independently supported retroactive effect warrant.
//! 2. Scope and metric discipline: original-post, follow-up, thread, and
//!    account-wide explanations are distinct, and search discoverability,
//!    recommendation eligibility, timeline delivery, and engagement are never
//!    treated as interchangeable metrics.
//! 3. Traceable causal warrants: a general rules document or aggregate stat
//!    is mechanism or background context, never individual causal proof.
//! 4. Counterfactual humility and retraction: competing explanations and
//!    decisive missing observations are surfaced explicitly, `CauseUnknown`
//!    is a first-class outcome, and dated counterevidence retracts or narrows
//!    earlier claims without reverting to a superseded cause.

use crate::core::db::Connection;
use crate::core::error::DecapodError;
use crate::core::events;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const CAUSAL_ATTRIBUTION_SCHEMA_VERSION: &str = "decapod.causal-attribution.v1";
pub const CAUSAL_ATTRIBUTION_EVENT_TYPE: &str = "causal.attribution.evaluated";
pub const CAUSAL_RETRACT_EVENT_TYPE: &str = "causal.attribution.retracted";

/// Bounded time window in UTC Unix epoch seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservationWindow {
    pub start_epoch: i64,
    pub end_epoch: i64,
}

impl ObservationWindow {
    pub fn point(epoch: i64) -> Self {
        Self {
            start_epoch: epoch,
            end_epoch: epoch,
        }
    }

    pub fn is_valid(&self) -> bool {
        self.start_epoch >= 0 && self.end_epoch >= self.start_epoch
    }
}

/// Provenance of a timestamp attached to a cause or effect event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimestampProvenance {
    CanonicalObserved,
    SourceVerified,
    SelfReportedUnverified,
    TamperedOrReordered,
}

/// Granularity of a cause or effect target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttributionScope {
    OriginalPost,
    FollowUp,
    Thread,
    AccountWide,
}

impl AttributionScope {
    /// Returns true if `observation_scope` is broad enough to support a claim
    /// about `claimed_scope` without extrapolating upward.
    pub fn covers_without_escalation(self, claimed_scope: Self) -> bool {
        matches!(
            (self, claimed_scope),
            (Self::AccountWide, _)
                | (
                    Self::Thread,
                    Self::Thread | Self::OriginalPost | Self::FollowUp
                )
                | (Self::OriginalPost, Self::OriginalPost)
                | (Self::FollowUp, Self::FollowUp)
        )
    }
}

/// Distinct distribution and visibility metrics that cannot be conflated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DistributionMetric {
    SearchDiscoverability,
    RecommendationEligibility,
    TimelineDelivery,
    Engagement,
}

/// Cause or effect target identified by subject, scope, metric, and window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CausalEventRef {
    pub event_id: String,
    pub subject_id: String,
    pub scope: AttributionScope,
    pub metric: DistributionMetric,
    pub window: ObservationWindow,
    pub timestamp_provenance: TimestampProvenance,
    /// Optional authoritative snapshot timestamp used to detect reordered claims.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_source_epoch: Option<i64>,
    pub description: String,
}

/// Epistemic strength of a causal warrant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WarrantKind {
    /// General policy or ranking documentation: proves mechanism plausibility
    /// only, never individual causal proof.
    GeneralRulesDocument,
    /// Aggregate population statistics: correlation context only, never
    /// individual causal proof.
    AggregateStatistics,
    /// Bounded inference explicitly qualified by assumptions and missing data.
    QualifiedInference,
    /// Case-specific timestamped observation tied to an inspectable receipt.
    DirectObservation,
    /// Case-specific controlled comparison isolating the mechanism.
    ControlledTest,
    /// Case-specific intervention with observed before/after delta.
    Intervention,
}

impl WarrantKind {
    pub fn is_case_specific_proof(self) -> bool {
        matches!(
            self,
            Self::DirectObservation | Self::ControlledTest | Self::Intervention
        )
    }
}

/// Traceable causal warrant attached to a proposed causal attribution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CausalWarrant {
    pub warrant_id: String,
    pub kind: WarrantKind,
    pub receipt_ref: String,
    pub observed_at_epoch: i64,
    pub fresh_until_epoch: i64,
    /// Optional subject bound to the warrant (`None` for general docs/aggregates).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject_id: Option<String>,
    pub scope: AttributionScope,
    pub metric: DistributionMetric,
    pub independently_verified: bool,
    /// If present and `independently_verified == true`, documents a verified
    /// retroactive effect reaching back to this epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retroactive_applies_back_to_epoch: Option<i64>,
    pub summary: String,
}

/// Status of an alternative explanation for the same observed effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExplanationStatus {
    PlausibleUnresolved,
    RuledOut,
    Superseded,
}

/// Competing explanation that could also produce the observed effect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompetingExplanation {
    pub explanation_id: String,
    pub description: String,
    pub scope: AttributionScope,
    pub metric: DistributionMetric,
    pub status: ExplanationStatus,
}

/// Decisive or supporting missing observation with a falsifiable next step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingObservation {
    pub observation_id: String,
    pub description: String,
    pub falsifiable_verification_step: String,
    pub decisive: bool,
}

/// Machine-readable reason why a causal attribution failed or was narrowed.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CausalFindingCode {
    InvalidObservationWindow,
    TamperedOrReorderedTimestamp,
    LaterCauseCannotExplainEarlierEffect,
    UnverifiedRetroactiveClaim,
    ScopeEscalationBlocked,
    MetricConflationRejected,
    WarrantSubjectMismatch,
    MechanismOnlyNotIndividualProof,
    AggregateCorrelationNotIndividualProof,
    StaleSourceSnapshot,
    MissingCaseSpecificWarrant,
    CompetingExplanationsUnresolved,
    DecisiveObservationMissing,
    SupersededCauseReversionBlocked,
}

/// Final bounded classification of a causal attribution request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttributionVerdictKind {
    SupportedCausalClaim,
    QualifiedHypothesis,
    CauseUnknown,
    RefutedTemporalViolation,
    RefutedScopeEscalation,
    RefutedMetricConflation,
    RetractedOrNarrowed,
}

/// Input submitted to bounded causal attribution verification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CausalAttributionRequest {
    pub claim_id: String,
    pub cause_key: String,
    pub evaluation_now_epoch: i64,
    pub cause: CausalEventRef,
    pub effect: CausalEventRef,
    pub claimed_conclusion_scope: AttributionScope,
    pub claimed_conclusion_metric: DistributionMetric,
    pub warrants: Vec<CausalWarrant>,
    pub competing_explanations: Vec<CompetingExplanation>,
    pub missing_observations: Vec<MissingObservation>,
}

/// Deterministic evaluation verdict for a causal attribution request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CausalAttributionVerdict {
    pub schema_version: String,
    pub claim_id: String,
    pub cause_key: String,
    pub verdict: AttributionVerdictKind,
    pub findings: Vec<CausalFindingCode>,
    pub admitted_warrant_ids: Vec<String>,
    pub unresolved_competing_explanations: Vec<String>,
    pub decisive_missing_observations: Vec<MissingObservation>,
    pub recommended_next_verification_steps: Vec<String>,
    pub narrowed_scope: Option<AttributionScope>,
    pub narrowed_metric: Option<DistributionMetric>,
    pub provenance_digest: String,
}

/// Contradictory dated evidence used to retract or narrow an active claim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CounterevidenceInput {
    pub counterevidence_id: String,
    pub target_claim_id: String,
    pub observed_at_epoch: i64,
    pub receipt_ref: String,
    pub refutes_cause_key: String,
    pub summary: String,
    pub narrow_to_scope: Option<AttributionScope>,
    pub narrow_to_metric: Option<DistributionMetric>,
    pub falsifiable_next_verification_step: String,
}

/// Lifecycle status of a claim tracked in [`CausalAttributionLedger`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimLifecycleStatus {
    ActiveSupported,
    ActiveQualified,
    CauseUnknown,
    Refuted,
    Narrowed,
    Retracted,
}

/// Visible correction emitted when counterevidence invalidates or narrows a claim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimCorrectionRecord {
    pub counterevidence_id: String,
    pub claim_id: String,
    pub previous_status: ClaimLifecycleStatus,
    pub new_status: ClaimLifecycleStatus,
    pub superseded_cause_key: String,
    pub receipt_ref: String,
    pub observed_at_epoch: i64,
    pub summary: String,
    pub falsifiable_next_verification_step: String,
    pub replacement_guess_emitted: bool,
}

/// Tracked claim state inside [`CausalAttributionLedger`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackedCausalClaim {
    pub claim_id: String,
    pub cause_key: String,
    pub status: ClaimLifecycleStatus,
    pub scope: AttributionScope,
    pub metric: DistributionMetric,
    pub latest_verdict: CausalAttributionVerdict,
    pub corrections: Vec<ClaimCorrectionRecord>,
}

/// Bounded ledger tracking causal claims, retractions, narrowing, and
/// superseded explanations so refuted causes are not silently resurrected.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CausalAttributionLedger {
    pub claims: BTreeMap<String, TrackedCausalClaim>,
    /// Superseded `cause_key` mapped to the latest counterevidence timestamp
    /// that refuted it.
    pub superseded_causes: BTreeMap<String, i64>,
    pub corrections: Vec<ClaimCorrectionRecord>,
}

fn compute_provenance_digest(
    req: &CausalAttributionRequest,
    verdict: AttributionVerdictKind,
    findings: &[CausalFindingCode],
    admitted_warrant_ids: &[String],
) -> String {
    let canonical = json!({
        "schema_version": CAUSAL_ATTRIBUTION_SCHEMA_VERSION,
        "claim_id": req.claim_id,
        "cause_key": req.cause_key,
        "evaluation_now_epoch": req.evaluation_now_epoch,
        "cause": req.cause,
        "effect": req.effect,
        "claimed_conclusion_scope": req.claimed_conclusion_scope,
        "claimed_conclusion_metric": req.claimed_conclusion_metric,
        "verdict": verdict,
        "findings": findings,
        "admitted_warrant_ids": admitted_warrant_ids,
    });
    let bytes = serde_json::to_vec(&canonical).unwrap_or_default();
    format!("{:x}", Sha256::digest(bytes))
}

fn event_timestamps_tampered(ev: &CausalEventRef) -> bool {
    if ev.timestamp_provenance == TimestampProvenance::TamperedOrReordered {
        return true;
    }
    if let Some(verified_epoch) = ev.verified_source_epoch
        && (verified_epoch < ev.window.start_epoch || verified_epoch > ev.window.end_epoch)
    {
        return true;
    }
    false
}

/// Perform bounded causal attribution verification for a single claim.
pub fn evaluate_causal_attribution(req: &CausalAttributionRequest) -> CausalAttributionVerdict {
    let mut findings = BTreeSet::new();
    let mut admitted_warrant_ids = Vec::new();
    let mut recommended_steps: Vec<String> = Vec::new();

    // 1. Window validity and timestamp tamper checks.
    if !req.cause.window.is_valid() || !req.effect.window.is_valid() {
        findings.insert(CausalFindingCode::InvalidObservationWindow);
    }
    if event_timestamps_tampered(&req.cause) || event_timestamps_tampered(&req.effect) {
        findings.insert(CausalFindingCode::TamperedOrReorderedTimestamp);
        recommended_steps.push(
            "Verify canonical source timestamps against an immutable dated receipt before attributing causality."
                .to_string(),
        );
    }

    // 2. Bounded temporal feasibility: a later cause (`cause.start > effect.end`)
    // cannot explain an earlier observed effect without an independently
    // supported retroactive warrant reaching back to `effect.window.start_epoch`.
    let cause_is_later = req.cause.window.start_epoch > req.effect.window.end_epoch;
    let mut has_verified_retroactive_warrant = false;
    let mut has_unverified_retroactive_claim = false;

    for w in &req.warrants {
        if let Some(back_to) = w.retroactive_applies_back_to_epoch {
            if w.independently_verified
                && w.kind.is_case_specific_proof()
                && !w.receipt_ref.trim().is_empty()
                && req.evaluation_now_epoch <= w.fresh_until_epoch
                && back_to <= req.effect.window.start_epoch
                && w.scope
                    .covers_without_escalation(req.claimed_conclusion_scope)
                && w.metric == req.claimed_conclusion_metric
            {
                has_verified_retroactive_warrant = true;
            } else {
                has_unverified_retroactive_claim = true;
            }
        }
    }

    if cause_is_later && !has_verified_retroactive_warrant {
        findings.insert(CausalFindingCode::LaterCauseCannotExplainEarlierEffect);
        if has_unverified_retroactive_claim {
            findings.insert(CausalFindingCode::UnverifiedRetroactiveClaim);
        }
        recommended_steps.push(
            "Collect dated evidence of a cause preceding the observed effect window, or an independently verified retroactive mechanism receipt."
                .to_string(),
        );
    }

    // 3. Metric discipline: claimed conclusion metric must match the observed
    // effect metric; never equate search, recommendations, timeline, engagement.
    if req.effect.metric != req.claimed_conclusion_metric {
        findings.insert(CausalFindingCode::MetricConflationRejected);
        recommended_steps.push(format!(
            "Measure {:?} directly instead of extrapolating from {:?}.",
            req.claimed_conclusion_metric, req.effect.metric
        ));
    }

    // 4. Scope discipline: effect observed at a narrower scope cannot escalate
    // to a broader claimed conclusion scope without account-wide case proof.
    let mut has_fresh_scope_covering_proof = false;
    let mut has_mechanism_only = false;
    let mut has_aggregate_only = false;
    let mut has_qualified_inference = false;
    let mut has_stale_snapshot = false;
    let mut has_metric_mismatch_warrant = false;
    let mut has_scope_escalation_warrant = false;
    let mut has_subject_mismatch_warrant = false;

    for w in &req.warrants {
        if req.evaluation_now_epoch > w.fresh_until_epoch
            || w.observed_at_epoch > w.fresh_until_epoch
        {
            has_stale_snapshot = true;
            continue;
        }
        if w.metric != req.claimed_conclusion_metric {
            has_metric_mismatch_warrant = true;
            continue;
        }
        match w.kind {
            WarrantKind::GeneralRulesDocument => {
                has_mechanism_only = true;
            }
            WarrantKind::AggregateStatistics => {
                has_aggregate_only = true;
            }
            WarrantKind::QualifiedInference => {
                if w.scope
                    .covers_without_escalation(req.claimed_conclusion_scope)
                {
                    has_qualified_inference = true;
                } else {
                    has_scope_escalation_warrant = true;
                }
            }
            WarrantKind::DirectObservation
            | WarrantKind::ControlledTest
            | WarrantKind::Intervention => {
                let subject_ok = w
                    .subject_id
                    .as_deref()
                    .is_some_and(|s| s == req.effect.subject_id || s == req.cause.subject_id);
                if !subject_ok {
                    has_subject_mismatch_warrant = true;
                    continue;
                }
                if !w
                    .scope
                    .covers_without_escalation(req.claimed_conclusion_scope)
                {
                    has_scope_escalation_warrant = true;
                    continue;
                }
                if !w.receipt_ref.trim().is_empty() {
                    has_fresh_scope_covering_proof = true;
                    admitted_warrant_ids.push(w.warrant_id.clone());
                }
            }
        }
    }

    if !req
        .effect
        .scope
        .covers_without_escalation(req.claimed_conclusion_scope)
        && !has_fresh_scope_covering_proof
    {
        findings.insert(CausalFindingCode::ScopeEscalationBlocked);
        recommended_steps.push(format!(
            "Restrict the claim to {:?} or gather direct {:?} evidence with a dated receipt.",
            req.effect.scope, req.claimed_conclusion_scope
        ));
    }
    if has_scope_escalation_warrant && !has_fresh_scope_covering_proof {
        findings.insert(CausalFindingCode::ScopeEscalationBlocked);
    }
    if has_metric_mismatch_warrant && !has_fresh_scope_covering_proof {
        findings.insert(CausalFindingCode::MetricConflationRejected);
    }
    if has_subject_mismatch_warrant && !has_fresh_scope_covering_proof {
        findings.insert(CausalFindingCode::WarrantSubjectMismatch);
    }
    if has_stale_snapshot {
        findings.insert(CausalFindingCode::StaleSourceSnapshot);
        recommended_steps.push(
            "Refresh the stale source snapshot before drawing a causal conclusion.".to_string(),
        );
    }
    if has_mechanism_only && !has_fresh_scope_covering_proof {
        findings.insert(CausalFindingCode::MechanismOnlyNotIndividualProof);
    }
    if has_aggregate_only && !has_fresh_scope_covering_proof {
        findings.insert(CausalFindingCode::AggregateCorrelationNotIndividualProof);
    }
    if !has_fresh_scope_covering_proof {
        findings.insert(CausalFindingCode::MissingCaseSpecificWarrant);
    }

    // 5. Competing explanations and decisive missing observations.
    let unresolved_competing_explanations: Vec<String> = req
        .competing_explanations
        .iter()
        .filter(|c| c.status == ExplanationStatus::PlausibleUnresolved)
        .map(|c| c.explanation_id.clone())
        .collect();
    if !unresolved_competing_explanations.is_empty() {
        findings.insert(CausalFindingCode::CompetingExplanationsUnresolved);
    }

    let decisive_missing_observations: Vec<MissingObservation> = req
        .missing_observations
        .iter()
        .filter(|m| m.decisive)
        .cloned()
        .collect();
    if !decisive_missing_observations.is_empty() {
        findings.insert(CausalFindingCode::DecisiveObservationMissing);
        for missing in &decisive_missing_observations {
            recommended_steps.push(missing.falsifiable_verification_step.clone());
        }
    }

    // 6. Determine bounded verdict (hard refutations take precedence over
    // CauseUnknown, which takes precedence over QualifiedHypothesis and
    // SupportedCausalClaim).
    let verdict = if findings.contains(&CausalFindingCode::InvalidObservationWindow)
        || findings.contains(&CausalFindingCode::TamperedOrReorderedTimestamp)
        || findings.contains(&CausalFindingCode::LaterCauseCannotExplainEarlierEffect)
    {
        AttributionVerdictKind::RefutedTemporalViolation
    } else if findings.contains(&CausalFindingCode::ScopeEscalationBlocked) {
        AttributionVerdictKind::RefutedScopeEscalation
    } else if findings.contains(&CausalFindingCode::MetricConflationRejected) {
        AttributionVerdictKind::RefutedMetricConflation
    } else if has_fresh_scope_covering_proof
        && unresolved_competing_explanations.is_empty()
        && decisive_missing_observations.is_empty()
    {
        AttributionVerdictKind::SupportedCausalClaim
    } else if (has_fresh_scope_covering_proof || has_qualified_inference)
        && !has_stale_snapshot
        && (!unresolved_competing_explanations.is_empty()
            || !decisive_missing_observations.is_empty())
    {
        AttributionVerdictKind::QualifiedHypothesis
    } else {
        AttributionVerdictKind::CauseUnknown
    };

    let narrowed_scope = if verdict == AttributionVerdictKind::RefutedScopeEscalation {
        Some(req.effect.scope)
    } else {
        None
    };
    let narrowed_metric = if verdict == AttributionVerdictKind::RefutedMetricConflation {
        Some(req.effect.metric)
    } else {
        None
    };

    let findings_vec: Vec<CausalFindingCode> = findings.into_iter().collect();
    let provenance_digest =
        compute_provenance_digest(req, verdict, &findings_vec, &admitted_warrant_ids);

    CausalAttributionVerdict {
        schema_version: CAUSAL_ATTRIBUTION_SCHEMA_VERSION.to_string(),
        claim_id: req.claim_id.clone(),
        cause_key: req.cause_key.clone(),
        verdict,
        findings: findings_vec,
        admitted_warrant_ids,
        unresolved_competing_explanations,
        decisive_missing_observations,
        recommended_next_verification_steps: recommended_steps,
        narrowed_scope,
        narrowed_metric,
        provenance_digest,
    }
}

impl CausalAttributionLedger {
    pub fn new() -> Self {
        Self::default()
    }

    /// Evaluate a claim against the ledger, blocking silent reversion to a
    /// previously superseded cause unless fresh, independently verified,
    /// case-specific proof post-dating the counterevidence is supplied.
    pub fn evaluate_and_record(
        &mut self,
        req: &CausalAttributionRequest,
    ) -> CausalAttributionVerdict {
        let mut verdict = evaluate_causal_attribution(req);

        if let Some(&superseded_at) = self.superseded_causes.get(&req.cause_key) {
            let has_newer_verified_proof = req.warrants.iter().any(|w| {
                w.kind.is_case_specific_proof()
                    && w.independently_verified
                    && w.observed_at_epoch > superseded_at
                    && req.evaluation_now_epoch <= w.fresh_until_epoch
                    && w.scope
                        .covers_without_escalation(req.claimed_conclusion_scope)
                    && w.metric == req.claimed_conclusion_metric
                    && !w.receipt_ref.trim().is_empty()
            });
            if !has_newer_verified_proof {
                if !verdict
                    .findings
                    .contains(&CausalFindingCode::SupersededCauseReversionBlocked)
                {
                    verdict
                        .findings
                        .push(CausalFindingCode::SupersededCauseReversionBlocked);
                    verdict.findings.sort();
                }
                verdict.verdict = AttributionVerdictKind::RetractedOrNarrowed;
                verdict.admitted_warrant_ids.clear();
                verdict.recommended_next_verification_steps.push(
                    "Do not revert to the superseded explanation; gather fresh post-counterevidence case-specific proof or keep cause unknown."
                        .to_string(),
                );
                verdict.provenance_digest = compute_provenance_digest(
                    req,
                    verdict.verdict,
                    &verdict.findings,
                    &verdict.admitted_warrant_ids,
                );
            }
        }

        let status = match verdict.verdict {
            AttributionVerdictKind::SupportedCausalClaim => ClaimLifecycleStatus::ActiveSupported,
            AttributionVerdictKind::QualifiedHypothesis => ClaimLifecycleStatus::ActiveQualified,
            AttributionVerdictKind::CauseUnknown => ClaimLifecycleStatus::CauseUnknown,
            AttributionVerdictKind::RetractedOrNarrowed => ClaimLifecycleStatus::Retracted,
            AttributionVerdictKind::RefutedTemporalViolation
            | AttributionVerdictKind::RefutedScopeEscalation
            | AttributionVerdictKind::RefutedMetricConflation => ClaimLifecycleStatus::Refuted,
        };

        let existing_corrections = self
            .claims
            .get(&req.claim_id)
            .map(|c| c.corrections.clone())
            .unwrap_or_default();
        self.claims.insert(
            req.claim_id.clone(),
            TrackedCausalClaim {
                claim_id: req.claim_id.clone(),
                cause_key: req.cause_key.clone(),
                status,
                scope: req.claimed_conclusion_scope,
                metric: req.claimed_conclusion_metric,
                latest_verdict: verdict.clone(),
                corrections: existing_corrections,
            },
        );
        verdict
    }

    /// Apply contradictory dated evidence: visibly retracts or narrows the
    /// earlier claim, updates provenance/status, quarantines the superseded
    /// cause against silent reversion, and emits a falsifiable next step
    /// without fabricating a confident replacement guess.
    pub fn apply_counterevidence(
        &mut self,
        input: CounterevidenceInput,
    ) -> Result<ClaimCorrectionRecord, DecapodError> {
        if input.receipt_ref.trim().is_empty()
            || input.falsifiable_next_verification_step.trim().is_empty()
        {
            return Err(DecapodError::ValidationError(
                "CAUSAL_COUNTEREVIDENCE_INVALID: dated receipt_ref and falsifiable_next_verification_step are required"
                    .to_string(),
            ));
        }

        let claim = self.claims.get_mut(&input.target_claim_id).ok_or_else(|| {
            DecapodError::ValidationError(format!(
                "CAUSAL_CLAIM_NOT_FOUND: {}",
                input.target_claim_id
            ))
        })?;

        let previous_status = claim.status;
        let new_status = if input.narrow_to_scope.is_some() || input.narrow_to_metric.is_some() {
            if let Some(scope) = input.narrow_to_scope {
                claim.scope = scope;
                claim.latest_verdict.narrowed_scope = Some(scope);
            }
            if let Some(metric) = input.narrow_to_metric {
                claim.metric = metric;
                claim.latest_verdict.narrowed_metric = Some(metric);
            }
            ClaimLifecycleStatus::Narrowed
        } else {
            ClaimLifecycleStatus::Retracted
        };

        claim.status = new_status;
        claim.latest_verdict.verdict = AttributionVerdictKind::RetractedOrNarrowed;
        claim.latest_verdict.recommended_next_verification_steps =
            vec![input.falsifiable_next_verification_step.clone()];

        let entry = self
            .superseded_causes
            .entry(input.refutes_cause_key.clone())
            .or_insert(input.observed_at_epoch);
        if input.observed_at_epoch > *entry {
            *entry = input.observed_at_epoch;
        }

        let record = ClaimCorrectionRecord {
            counterevidence_id: input.counterevidence_id,
            claim_id: input.target_claim_id,
            previous_status,
            new_status,
            superseded_cause_key: input.refutes_cause_key,
            receipt_ref: input.receipt_ref,
            observed_at_epoch: input.observed_at_epoch,
            summary: input.summary,
            falsifiable_next_verification_step: input.falsifiable_next_verification_step,
            replacement_guess_emitted: false,
        };
        claim.corrections.push(record.clone());
        self.corrections.push(record.clone());
        Ok(record)
    }
}

/// Record a causal attribution evaluation directly into the canonical `events`
/// journal (`stream = "broker"`), preserving traceable provenance with no
/// parallel database.
pub fn record_causal_evaluation_event(
    conn: &Connection,
    actor: &str,
    verdict: &CausalAttributionVerdict,
) -> Result<String, DecapodError> {
    let event_id = format!("caus_{}", crate::core::ulid::new_ulid());
    let payload = json!({
        "event_id": event_id,
        "ts": crate::core::time::now_epoch_z(),
        "event_type": CAUSAL_ATTRIBUTION_EVENT_TYPE,
        "actor": actor,
        "subject_kind": "causal_claim",
        "subject_id": verdict.claim_id,
        "payload": verdict,
    });
    events::append_on_conn(conn, events::BROKER, &payload)?;
    Ok(event_id)
}

/// Record a counterevidence retraction/narrowing directly into the canonical
/// `events` journal (`stream = "broker"`).
pub fn record_causal_correction_event(
    conn: &Connection,
    actor: &str,
    correction: &ClaimCorrectionRecord,
) -> Result<String, DecapodError> {
    let event_id = format!("cretr_{}", crate::core::ulid::new_ulid());
    let payload = json!({
        "event_id": event_id,
        "ts": crate::core::time::now_epoch_z(),
        "event_type": CAUSAL_RETRACT_EVENT_TYPE,
        "actor": actor,
        "subject_kind": "causal_claim",
        "subject_id": correction.claim_id,
        "payload": correction,
    });
    events::append_on_conn(conn, events::BROKER, &payload)?;
    Ok(event_id)
}

// ---------------------------------------------------------------------------
// Domain-Agnostic SDLC Causal Attribution Engine (#2447, generalizing #2024)
// ---------------------------------------------------------------------------

pub const SDLC_CAUSAL_ATTRIBUTION_SCHEMA_VERSION: &str = "decapod.sdlc-causal-attribution.v1";

/// Domain-agnostic SDLC causal scope hierarchy (never extrapolating upward).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SdlcAttributionScope {
    Symbol,
    File,
    Module,
    Commit,
    Service,
    IacStack,
    Environment,
    Fleet,
}

impl SdlcAttributionScope {
    pub fn from_str_loose(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "symbol" => Some(Self::Symbol),
            "file" | "source_file" => Some(Self::File),
            "module" | "component" => Some(Self::Module),
            "commit" | "revision" => Some(Self::Commit),
            "service" | "app" => Some(Self::Service),
            "iac_stack" | "iac" | "stack" => Some(Self::IacStack),
            "environment" | "env" => Some(Self::Environment),
            "fleet" | "global" => Some(Self::Fleet),
            _ => None,
        }
    }

    /// Returns true if `observation_scope` is broad enough to cover `claimed_scope`
    /// without upward scope escalation.
    pub fn covers_without_escalation(self, claimed_scope: Self) -> bool {
        if self == claimed_scope {
            return true;
        }
        match self {
            Self::Fleet => true,
            Self::Environment => matches!(
                claimed_scope,
                Self::Environment
                    | Self::IacStack
                    | Self::Service
                    | Self::Commit
                    | Self::Module
                    | Self::File
                    | Self::Symbol
            ),
            Self::IacStack => matches!(claimed_scope, Self::IacStack | Self::Service),
            Self::Service => matches!(
                claimed_scope,
                Self::Service | Self::Commit | Self::Module | Self::File | Self::Symbol
            ),
            Self::Commit => matches!(
                claimed_scope,
                Self::Commit | Self::Module | Self::File | Self::Symbol
            ),
            Self::Module => matches!(claimed_scope, Self::Module | Self::File | Self::Symbol),
            Self::File => matches!(claimed_scope, Self::File | Self::Symbol),
            Self::Symbol => false,
        }
    }
}

/// Domain-agnostic SDLC metric family preventing metric conflation.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SdlcAttributionMetric {
    BuildSuccess,
    TestPassRate,
    ErrorRate,
    LatencySlo,
    AvailabilitySlo,
    DriftState,
    SecurityPosture,
    ProofFreshness,
    Custom(String),
}

impl SdlcAttributionMetric {
    pub fn from_str_loose(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "build_success" | "build" => Self::BuildSuccess,
            "test_pass_rate" | "test" | "tests" => Self::TestPassRate,
            "error_rate" | "errors" => Self::ErrorRate,
            "latency_slo" | "latency" => Self::LatencySlo,
            "availability_slo" | "availability" | "slo" => Self::AvailabilitySlo,
            "drift_state" | "drift" => Self::DriftState,
            "security_posture" | "security" => Self::SecurityPosture,
            "proof_freshness" | "proof" => Self::ProofFreshness,
            other => Self::Custom(other.to_string()),
        }
    }
}

/// Domain-agnostic SDLC cause or effect reference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SdlcCausalEventRef {
    pub event_id: String,
    pub subject_id: String,
    pub scope: SdlcAttributionScope,
    pub metric: SdlcAttributionMetric,
    pub window: ObservationWindow,
    pub timestamp_provenance: TimestampProvenance,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_source_epoch: Option<i64>,
}

/// Domain-agnostic traceable causal warrant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SdlcCausalWarrant {
    pub warrant_id: String,
    pub kind: WarrantKind,
    pub receipt_ref: String,
    pub observed_at_epoch: i64,
    pub fresh_until_epoch: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject_id: Option<String>,
    pub scope: SdlcAttributionScope,
    pub metric: SdlcAttributionMetric,
    pub independently_verified: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retroactive_applies_back_to_epoch: Option<i64>,
    pub summary: String,
}

/// Competing SDLC explanation for the observed failure/alert/incident.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SdlcCompetingExplanation {
    pub explanation_id: String,
    pub description: String,
    pub scope: SdlcAttributionScope,
    pub metric: SdlcAttributionMetric,
    pub status: ExplanationStatus,
}

/// Domain-agnostic SDLC causal attribution request enforcing all 4 #2024 invariants.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SdlcCausalAttributionRequest {
    pub claim_id: String,
    pub cause_key: String,
    pub evaluation_now_epoch: i64,
    pub cause: SdlcCausalEventRef,
    pub effect: SdlcCausalEventRef,
    pub claimed_conclusion_scope: SdlcAttributionScope,
    pub claimed_conclusion_metric: SdlcAttributionMetric,
    pub warrants: Vec<SdlcCausalWarrant>,
    pub competing_explanations: Vec<SdlcCompetingExplanation>,
    pub missing_observations: Vec<MissingObservation>,
    #[serde(default)]
    pub superseded_causes: BTreeMap<String, i64>,
}

/// Deterministic evaluation verdict for a domain-agnostic SDLC causal attribution claim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SdlcCausalAttributionVerdict {
    pub schema_version: String,
    pub claim_id: String,
    pub cause_key: String,
    pub verdict: AttributionVerdictKind,
    pub findings: Vec<CausalFindingCode>,
    pub admitted_warrant_ids: Vec<String>,
    pub unresolved_competing_explanations: Vec<String>,
    pub decisive_missing_observations: Vec<MissingObservation>,
    pub recommended_next_verification_steps: Vec<String>,
    pub provenance_digest: String,
}

fn sdlc_event_timestamps_tampered(ev: &SdlcCausalEventRef) -> bool {
    if ev.timestamp_provenance == TimestampProvenance::TamperedOrReordered {
        return true;
    }
    if let Some(verified_epoch) = ev.verified_source_epoch
        && (verified_epoch < ev.window.start_epoch || verified_epoch > ev.window.end_epoch)
    {
        return true;
    }
    false
}

/// Evaluate a domain-agnostic SDLC causal attribution claim while enforcing all
/// four #2024 invariants: temporal feasibility, scope/metric separation, traceable
/// case-specific warrants, and counterfactual humility (`CauseUnknown` + retraction).
pub fn evaluate_sdlc_causal_attribution(
    req: &SdlcCausalAttributionRequest,
) -> SdlcCausalAttributionVerdict {
    let mut findings = BTreeSet::new();
    let mut admitted_warrant_ids = Vec::new();
    let mut recommended_steps = Vec::new();

    if !req.cause.window.is_valid() || !req.effect.window.is_valid() {
        findings.insert(CausalFindingCode::InvalidObservationWindow);
    }
    if sdlc_event_timestamps_tampered(&req.cause) || sdlc_event_timestamps_tampered(&req.effect) {
        findings.insert(CausalFindingCode::TamperedOrReorderedTimestamp);
        recommended_steps.push(
            "Verify canonical commit, rollout, and telemetry timestamps against immutable logs before attributing cause."
                .to_string(),
        );
    }

    let cause_is_later = req.cause.window.start_epoch > req.effect.window.end_epoch;
    let mut has_verified_retroactive = false;
    let mut has_unverified_retroactive = false;
    for w in &req.warrants {
        if let Some(back_to) = w.retroactive_applies_back_to_epoch
            && back_to <= req.effect.window.end_epoch
        {
            if w.independently_verified && !w.receipt_ref.trim().is_empty() {
                has_verified_retroactive = true;
            } else {
                has_unverified_retroactive = true;
            }
        }
    }
    if cause_is_later && !has_verified_retroactive {
        findings.insert(CausalFindingCode::LaterCauseCannotExplainEarlierEffect);
        if has_unverified_retroactive {
            findings.insert(CausalFindingCode::UnverifiedRetroactiveClaim);
        }
        recommended_steps.push(
            "Collect dated evidence of a change preceding the failure window rather than attributing to a later event."
                .to_string(),
        );
    }

    if req.effect.metric != req.claimed_conclusion_metric {
        findings.insert(CausalFindingCode::MetricConflationRejected);
        recommended_steps.push(format!(
            "Measure {:?} directly instead of conflating it with {:?}.",
            req.claimed_conclusion_metric, req.effect.metric
        ));
    }

    let mut has_fresh_scope_covering_proof = false;
    let mut has_mechanism_only = false;
    let mut has_aggregate_only = false;
    let mut has_qualified_inference = false;
    let mut has_stale_snapshot = false;
    let mut has_scope_escalation_warrant = false;
    let mut has_subject_mismatch = false;

    for w in &req.warrants {
        if req.evaluation_now_epoch > w.fresh_until_epoch
            || w.observed_at_epoch > w.fresh_until_epoch
        {
            has_stale_snapshot = true;
            continue;
        }
        if w.metric != req.claimed_conclusion_metric {
            continue;
        }
        match w.kind {
            WarrantKind::GeneralRulesDocument => has_mechanism_only = true,
            WarrantKind::AggregateStatistics => has_aggregate_only = true,
            WarrantKind::QualifiedInference => {
                if w.scope
                    .covers_without_escalation(req.claimed_conclusion_scope)
                {
                    has_qualified_inference = true;
                } else {
                    has_scope_escalation_warrant = true;
                }
            }
            WarrantKind::DirectObservation
            | WarrantKind::ControlledTest
            | WarrantKind::Intervention => {
                let subject_ok = w
                    .subject_id
                    .as_deref()
                    .is_some_and(|s| s == req.effect.subject_id || s == req.cause.subject_id);
                if !subject_ok {
                    has_subject_mismatch = true;
                    continue;
                }
                if !w
                    .scope
                    .covers_without_escalation(req.claimed_conclusion_scope)
                {
                    has_scope_escalation_warrant = true;
                    continue;
                }
                if !w.receipt_ref.trim().is_empty() {
                    has_fresh_scope_covering_proof = true;
                    admitted_warrant_ids.push(w.warrant_id.clone());
                }
            }
        }
    }

    if !req
        .effect
        .scope
        .covers_without_escalation(req.claimed_conclusion_scope)
        && !has_fresh_scope_covering_proof
    {
        findings.insert(CausalFindingCode::ScopeEscalationBlocked);
    }
    if has_scope_escalation_warrant && !has_fresh_scope_covering_proof {
        findings.insert(CausalFindingCode::ScopeEscalationBlocked);
    }
    if has_stale_snapshot && !has_fresh_scope_covering_proof {
        findings.insert(CausalFindingCode::StaleSourceSnapshot);
    }
    if has_subject_mismatch && !has_fresh_scope_covering_proof {
        findings.insert(CausalFindingCode::WarrantSubjectMismatch);
    }
    if has_mechanism_only && !has_fresh_scope_covering_proof {
        findings.insert(CausalFindingCode::MechanismOnlyNotIndividualProof);
    }
    if has_aggregate_only && !has_fresh_scope_covering_proof {
        findings.insert(CausalFindingCode::AggregateCorrelationNotIndividualProof);
    }

    if let Some(&superseded_epoch) = req.superseded_causes.get(&req.cause_key) {
        let has_newer_proof = req.warrants.iter().any(|w| {
            w.kind.is_case_specific_proof()
                && w.independently_verified
                && w.observed_at_epoch > superseded_epoch
                && w.observed_at_epoch <= w.fresh_until_epoch
                && req.evaluation_now_epoch <= w.fresh_until_epoch
                && !w.receipt_ref.trim().is_empty()
        });
        if !has_newer_proof {
            findings.insert(CausalFindingCode::SupersededCauseReversionBlocked);
            admitted_warrant_ids.clear();
            has_fresh_scope_covering_proof = false;
        }
    }

    let unresolved_competing: Vec<String> = req
        .competing_explanations
        .iter()
        .filter(|c| c.status == ExplanationStatus::PlausibleUnresolved)
        .map(|c| c.explanation_id.clone())
        .collect();
    if !unresolved_competing.is_empty() {
        findings.insert(CausalFindingCode::CompetingExplanationsUnresolved);
    }

    let decisive_missing: Vec<MissingObservation> = req
        .missing_observations
        .iter()
        .filter(|m| m.decisive)
        .cloned()
        .collect();
    if !decisive_missing.is_empty() {
        findings.insert(CausalFindingCode::DecisiveObservationMissing);
        for m in &decisive_missing {
            recommended_steps.push(m.falsifiable_verification_step.clone());
        }
    }

    if !has_fresh_scope_covering_proof {
        findings.insert(CausalFindingCode::MissingCaseSpecificWarrant);
    }

    let verdict = if findings.contains(&CausalFindingCode::SupersededCauseReversionBlocked) {
        AttributionVerdictKind::RetractedOrNarrowed
    } else if findings.contains(&CausalFindingCode::LaterCauseCannotExplainEarlierEffect)
        || findings.contains(&CausalFindingCode::TamperedOrReorderedTimestamp)
        || findings.contains(&CausalFindingCode::InvalidObservationWindow)
    {
        AttributionVerdictKind::RefutedTemporalViolation
    } else if findings.contains(&CausalFindingCode::MetricConflationRejected) {
        AttributionVerdictKind::RefutedMetricConflation
    } else if findings.contains(&CausalFindingCode::ScopeEscalationBlocked) {
        AttributionVerdictKind::RefutedScopeEscalation
    } else if has_fresh_scope_covering_proof
        && unresolved_competing.is_empty()
        && decisive_missing.is_empty()
    {
        AttributionVerdictKind::SupportedCausalClaim
    } else if (has_fresh_scope_covering_proof || has_qualified_inference)
        && decisive_missing.is_empty()
        && unresolved_competing.is_empty()
    {
        AttributionVerdictKind::QualifiedHypothesis
    } else {
        AttributionVerdictKind::CauseUnknown
    };

    admitted_warrant_ids.sort();
    admitted_warrant_ids.dedup();
    let findings_vec: Vec<CausalFindingCode> = findings.into_iter().collect();
    let canonical = json!({
        "schema_version": SDLC_CAUSAL_ATTRIBUTION_SCHEMA_VERSION,
        "claim_id": req.claim_id,
        "cause_key": req.cause_key,
        "evaluation_now_epoch": req.evaluation_now_epoch,
        "verdict": verdict,
        "findings": findings_vec,
        "admitted_warrant_ids": admitted_warrant_ids,
    });
    let provenance_digest = format!(
        "sha256:{:x}",
        Sha256::digest(serde_json::to_vec(&canonical).unwrap_or_default())
    );

    SdlcCausalAttributionVerdict {
        schema_version: SDLC_CAUSAL_ATTRIBUTION_SCHEMA_VERSION.to_string(),
        claim_id: req.claim_id.clone(),
        cause_key: req.cause_key.clone(),
        verdict,
        findings: findings_vec,
        admitted_warrant_ids,
        unresolved_competing_explanations: unresolved_competing,
        decisive_missing_observations: decisive_missing,
        recommended_next_verification_steps: recommended_steps,
        provenance_digest,
    }
}
