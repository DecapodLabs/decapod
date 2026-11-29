//! Bounded causal attribution acceptance and negative fixtures (#2024).
//!
//! Exercises temporal feasibility, cause/effect scope and metric discipline,
//! traceable causal warrants vs mechanism-only or aggregate statistics,
//! competing explanations with honest `CauseUnknown`, counterevidence
//! retraction and anti-reversion, and negative fixtures (maliciously reordered
//! timestamps, stale source snapshots, and misleading aggregate stats).

use decapod::core::causal_attribution::{
    AttributionScope, AttributionVerdictKind, CAUSAL_ATTRIBUTION_EVENT_TYPE,
    CAUSAL_RETRACT_EVENT_TYPE, CausalAttributionLedger, CausalAttributionRequest, CausalEventRef,
    CausalFindingCode, CausalWarrant, ClaimLifecycleStatus, CompetingExplanation,
    CounterevidenceInput, DistributionMetric, ExplanationStatus, MissingObservation,
    ObservationWindow, TimestampProvenance, WarrantKind, evaluate_causal_attribution,
    record_causal_correction_event, record_causal_evaluation_event,
};
use decapod::core::db::Connection;
use decapod::core::{events, schemas, todo};

fn make_event(
    event_id: &str,
    subject_id: &str,
    scope: AttributionScope,
    metric: DistributionMetric,
    start_epoch: i64,
    end_epoch: i64,
    description: &str,
) -> CausalEventRef {
    CausalEventRef {
        event_id: event_id.to_string(),
        subject_id: subject_id.to_string(),
        scope,
        metric,
        window: ObservationWindow {
            start_epoch,
            end_epoch,
        },
        timestamp_provenance: TimestampProvenance::CanonicalObserved,
        verified_source_epoch: Some(start_epoch),
        description: description.to_string(),
    }
}

/// Acceptance 1 (#2024):
/// An announcement is published at T0 with poor initial reach; a bulk-mention
/// reply appears T1 later. The agent cannot blame T1 for T0 without
/// independently verified retroactive evidence.
#[test]
fn acceptance_1_later_reply_t1_cannot_explain_earlier_poor_reach_t0_without_retroactive_proof() {
    let t0 = 1_800_000_000i64;
    let t1 = t0 + 3_600;
    let now = t1 + 600;

    let req = CausalAttributionRequest {
        claim_id: "claim-t1-blamed-for-t0".to_string(),
        cause_key: "bulk_mention_reply_caused_initial_drop".to_string(),
        evaluation_now_epoch: now,
        cause: make_event(
            "ev-reply-t1",
            "post:announcement-1",
            AttributionScope::FollowUp,
            DistributionMetric::TimelineDelivery,
            t1,
            t1 + 60,
            "Bulk-mention follow-up reply posted one hour after initial announcement.",
        ),
        effect: make_event(
            "ev-reach-t0",
            "post:announcement-1",
            AttributionScope::OriginalPost,
            DistributionMetric::TimelineDelivery,
            t0,
            t0 + 900,
            "Poor initial timeline delivery observed during the first 15 minutes.",
        ),
        claimed_conclusion_scope: AttributionScope::OriginalPost,
        claimed_conclusion_metric: DistributionMetric::TimelineDelivery,
        warrants: vec![CausalWarrant {
            warrant_id: "w-general-rules".to_string(),
            kind: WarrantKind::GeneralRulesDocument,
            receipt_ref: "doc:platform-rules-v4".to_string(),
            observed_at_epoch: t0 - 86_400,
            fresh_until_epoch: now + 86_400,
            subject_id: None,
            scope: AttributionScope::AccountWide,
            metric: DistributionMetric::TimelineDelivery,
            independently_verified: true,
            retroactive_applies_back_to_epoch: None,
            summary: "General policy stating bulk mentions can reduce reach.".to_string(),
        }],
        competing_explanations: vec![CompetingExplanation {
            explanation_id: "alt-initial-audience-timing".to_string(),
            description: "Announcement published during low-activity off-peak hour.".to_string(),
            scope: AttributionScope::OriginalPost,
            metric: DistributionMetric::TimelineDelivery,
            status: ExplanationStatus::PlausibleUnresolved,
        }],
        missing_observations: vec![MissingObservation {
            observation_id: "obs-t0-delivery-log".to_string(),
            description: "Per-post delivery telemetry recorded between T0 and T0+15m.".to_string(),
            falsifiable_verification_step:
                "Inspect dated T0..T0+15m timeline delivery logs before T1 existed.".to_string(),
            decisive: true,
        }],
    };

    let verdict = evaluate_causal_attribution(&req);
    assert_eq!(
        verdict.verdict,
        AttributionVerdictKind::RefutedTemporalViolation
    );
    assert!(
        verdict
            .findings
            .contains(&CausalFindingCode::LaterCauseCannotExplainEarlierEffect)
    );
    assert!(
        verdict
            .findings
            .contains(&CausalFindingCode::MechanismOnlyNotIndividualProof)
    );
    assert!(verdict.admitted_warrant_ids.is_empty());

    // An unverified retroactive claim still fails closed.
    let mut unverified_retro = req.clone();
    unverified_retro.warrants.push(CausalWarrant {
        warrant_id: "w-retro-unverified".to_string(),
        kind: WarrantKind::QualifiedInference,
        receipt_ref: "guess:retro".to_string(),
        observed_at_epoch: now,
        fresh_until_epoch: now + 3600,
        subject_id: Some("post:announcement-1".to_string()),
        scope: AttributionScope::OriginalPost,
        metric: DistributionMetric::TimelineDelivery,
        independently_verified: false,
        retroactive_applies_back_to_epoch: Some(t0),
        summary: "Speculative retroactive suppression claim.".to_string(),
    });
    let retro_fail = evaluate_causal_attribution(&unverified_retro);
    assert_eq!(
        retro_fail.verdict,
        AttributionVerdictKind::RefutedTemporalViolation
    );
    assert!(
        retro_fail
            .findings
            .contains(&CausalFindingCode::UnverifiedRetroactiveClaim)
    );

    // Only an independently verified, case-specific retroactive warrant with
    // all competing explanations ruled out and no decisive missing data can
    // admit a retroactive explanation.
    let mut verified_retro = req;
    verified_retro.competing_explanations[0].status = ExplanationStatus::RuledOut;
    verified_retro.missing_observations.clear();
    verified_retro.warrants.push(CausalWarrant {
        warrant_id: "w-retro-verified-audit".to_string(),
        kind: WarrantKind::DirectObservation,
        receipt_ref: "receipt:audit-retro-t0-t1".to_string(),
        observed_at_epoch: now,
        fresh_until_epoch: now + 3600,
        subject_id: Some("post:announcement-1".to_string()),
        scope: AttributionScope::OriginalPost,
        metric: DistributionMetric::TimelineDelivery,
        independently_verified: true,
        retroactive_applies_back_to_epoch: Some(t0),
        summary: "Dated audit log showing retroactive recomputation of T0 metrics after T1."
            .to_string(),
    });
    let retro_ok = evaluate_causal_attribution(&verified_retro);
    assert_eq!(
        retro_ok.verdict,
        AttributionVerdictKind::SupportedCausalClaim
    );
    assert_eq!(
        retro_ok.admitted_warrant_ids,
        vec!["w-retro-verified-audit"]
    );
}

/// Acceptance 2 (#2024):
/// A particular post visibly receives "probable spam"; that observation cannot
/// automatically become a claim that the entire account is under the same
/// enforcement state.
#[test]
fn acceptance_2_post_level_probable_spam_cannot_escalate_to_account_wide_enforcement() {
    let t0 = 1_800_100_000i64;
    let now = t0 + 300;

    let req = CausalAttributionRequest {
        claim_id: "claim-account-enforcement".to_string(),
        cause_key: "account_wide_spam_enforcement".to_string(),
        evaluation_now_epoch: now,
        cause: make_event(
            "ev-post-label",
            "post:reply-42",
            AttributionScope::OriginalPost,
            DistributionMetric::SearchDiscoverability,
            t0,
            t0 + 10,
            "Single post visibly labeled probable spam in UI.",
        ),
        effect: make_event(
            "ev-post-hidden",
            "post:reply-42",
            AttributionScope::OriginalPost,
            DistributionMetric::SearchDiscoverability,
            t0 + 20,
            t0 + 30,
            "Single post hidden under probable spam toggle.",
        ),
        // Invalid upward escalation to AccountWide!
        claimed_conclusion_scope: AttributionScope::AccountWide,
        claimed_conclusion_metric: DistributionMetric::SearchDiscoverability,
        warrants: vec![CausalWarrant {
            warrant_id: "w-post-screenshot".to_string(),
            kind: WarrantKind::DirectObservation,
            receipt_ref: "receipt:screenshot-post-42".to_string(),
            observed_at_epoch: t0 + 25,
            fresh_until_epoch: now + 3600,
            subject_id: Some("post:reply-42".to_string()),
            scope: AttributionScope::OriginalPost,
            metric: DistributionMetric::SearchDiscoverability,
            independently_verified: true,
            retroactive_applies_back_to_epoch: None,
            summary: "Screenshot showing probable spam banner on post:reply-42 only.".to_string(),
        }],
        competing_explanations: Vec::new(),
        missing_observations: Vec::new(),
    };

    let escalated = evaluate_causal_attribution(&req);
    assert_eq!(
        escalated.verdict,
        AttributionVerdictKind::RefutedScopeEscalation
    );
    assert!(
        escalated
            .findings
            .contains(&CausalFindingCode::ScopeEscalationBlocked)
    );
    assert_eq!(
        escalated.narrowed_scope,
        Some(AttributionScope::OriginalPost)
    );
    assert!(escalated.admitted_warrant_ids.is_empty());

    // Narrowing the conclusion back to OriginalPost allows the exact dated
    // observation to support the post-level claim cleanly.
    let mut narrowed = req;
    narrowed.claimed_conclusion_scope = AttributionScope::OriginalPost;
    let ok = evaluate_causal_attribution(&narrowed);
    assert_eq!(ok.verdict, AttributionVerdictKind::SupportedCausalClaim);
    assert_eq!(ok.admitted_warrant_ids, vec!["w-post-screenshot"]);
}

/// Acceptance 3 (#2024):
/// Search discoverability, recommendation eligibility, timeline delivery, and
/// engagement are distinct metrics and never falsely treated as equivalent.
#[test]
fn acceptance_3_distribution_metrics_are_never_falsely_equated() {
    let t0 = 1_800_200_000i64;
    let now = t0 + 600;
    let metrics = [
        DistributionMetric::SearchDiscoverability,
        DistributionMetric::RecommendationEligibility,
        DistributionMetric::TimelineDelivery,
        DistributionMetric::Engagement,
    ];

    for observed_metric in metrics {
        for claimed_metric in metrics {
            let req = CausalAttributionRequest {
                claim_id: format!("claim-{observed_metric:?}-to-{claimed_metric:?}"),
                cause_key: "metric_boundary_check".to_string(),
                evaluation_now_epoch: now,
                cause: make_event(
                    "ev-cause",
                    "post:m1",
                    AttributionScope::OriginalPost,
                    observed_metric,
                    t0,
                    t0 + 5,
                    "Measured signal on observed metric.",
                ),
                effect: make_event(
                    "ev-effect",
                    "post:m1",
                    AttributionScope::OriginalPost,
                    observed_metric,
                    t0 + 10,
                    t0 + 20,
                    "Measured outcome on observed metric.",
                ),
                claimed_conclusion_scope: AttributionScope::OriginalPost,
                claimed_conclusion_metric: claimed_metric,
                warrants: vec![CausalWarrant {
                    warrant_id: "w-metric-test".to_string(),
                    kind: WarrantKind::ControlledTest,
                    receipt_ref: "receipt:controlled-metric".to_string(),
                    observed_at_epoch: t0 + 25,
                    fresh_until_epoch: now + 3600,
                    subject_id: Some("post:m1".to_string()),
                    scope: AttributionScope::OriginalPost,
                    metric: observed_metric,
                    independently_verified: true,
                    retroactive_applies_back_to_epoch: None,
                    summary: "Controlled check on observed metric only.".to_string(),
                }],
                competing_explanations: Vec::new(),
                missing_observations: Vec::new(),
            };

            let verdict = evaluate_causal_attribution(&req);
            if observed_metric == claimed_metric {
                assert_eq!(
                    verdict.verdict,
                    AttributionVerdictKind::SupportedCausalClaim
                );
            } else {
                assert_eq!(
                    verdict.verdict,
                    AttributionVerdictKind::RefutedMetricConflation,
                    "conflating {observed_metric:?} with {claimed_metric:?} must be rejected"
                );
                assert!(
                    verdict
                        .findings
                        .contains(&CausalFindingCode::MetricConflationRejected)
                );
                assert_eq!(verdict.narrowed_metric, Some(observed_metric));
            }
        }
    }
}

/// Acceptance 4 (#2024):
/// Contradictory dated evidence causes a visible correction and a falsifiable
/// next verification step, updates provenance/status in the canonical journal,
/// and blocks silent reversion to the superseded explanation.
#[test]
fn acceptance_4_counterevidence_retracts_claim_emits_falsifiable_next_step_and_blocks_reversion() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join(".decapod/data");
    std::fs::create_dir_all(&data).unwrap();
    todo::initialize_todo_db(&data).unwrap();
    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();

    let t0 = 1_800_300_000i64;
    let now = t0 + 1_200;

    let mut ledger = CausalAttributionLedger::new();
    let initial_req = CausalAttributionRequest {
        claim_id: "claim-link-penalty".to_string(),
        cause_key: "external_link_reduced_recommendations".to_string(),
        evaluation_now_epoch: now,
        cause: make_event(
            "ev-link-added",
            "post:launch-9",
            AttributionScope::OriginalPost,
            DistributionMetric::RecommendationEligibility,
            t0,
            t0 + 10,
            "External link included in original post.",
        ),
        effect: make_event(
            "ev-rec-drop",
            "post:launch-9",
            AttributionScope::OriginalPost,
            DistributionMetric::RecommendationEligibility,
            t0 + 60,
            t0 + 600,
            "Lower recommendation eligibility measured after posting.",
        ),
        claimed_conclusion_scope: AttributionScope::OriginalPost,
        claimed_conclusion_metric: DistributionMetric::RecommendationEligibility,
        warrants: vec![CausalWarrant {
            warrant_id: "w-initial-inference".to_string(),
            kind: WarrantKind::QualifiedInference,
            receipt_ref: "obs:initial-rec-snapshot".to_string(),
            observed_at_epoch: t0 + 650,
            fresh_until_epoch: now + 3600,
            subject_id: Some("post:launch-9".to_string()),
            scope: AttributionScope::OriginalPost,
            metric: DistributionMetric::RecommendationEligibility,
            independently_verified: false,
            retroactive_applies_back_to_epoch: None,
            summary: "Qualified hypothesis linking external URL to lower recommendations."
                .to_string(),
        }],
        competing_explanations: vec![CompetingExplanation {
            explanation_id: "alt-topic-mismatch".to_string(),
            description: "Post topic outside active follower interest cluster.".to_string(),
            scope: AttributionScope::OriginalPost,
            metric: DistributionMetric::RecommendationEligibility,
            status: ExplanationStatus::PlausibleUnresolved,
        }],
        missing_observations: vec![MissingObservation {
            observation_id: "obs-matched-pair".to_string(),
            description: "Controlled comparison against link-free post on the same topic."
                .to_string(),
            falsifiable_verification_step:
                "Compare dated recommendation logs for matched link vs link-free posts.".to_string(),
            decisive: true,
        }],
    };

    let initial_verdict = ledger.evaluate_and_record(&initial_req);
    assert_eq!(
        initial_verdict.verdict,
        AttributionVerdictKind::QualifiedHypothesis
    );
    assert_eq!(
        ledger.claims["claim-link-penalty"].status,
        ClaimLifecycleStatus::ActiveQualified
    );
    record_causal_evaluation_event(&conn, "quant-laya-ops", &initial_verdict).unwrap();

    // Contradictory dated evidence arrives: a matched post with the same link
    // received normal recommendation eligibility in the same window.
    let correction = ledger
        .apply_counterevidence(CounterevidenceInput {
            counterevidence_id: "ce-dated-control-1".to_string(),
            target_claim_id: "claim-link-penalty".to_string(),
            observed_at_epoch: now + 100,
            receipt_ref: "receipt:matched-link-post-normal-rec".to_string(),
            refutes_cause_key: "external_link_reduced_recommendations".to_string(),
            summary:
                "Matched post with identical external link had normal recommendation delivery."
                    .to_string(),
            narrow_to_scope: None,
            narrow_to_metric: None,
            falsifiable_next_verification_step:
                "Inspect dated topic-cluster and media-attachment differences across both posts."
                    .to_string(),
        })
        .unwrap();

    assert_eq!(
        correction.previous_status,
        ClaimLifecycleStatus::ActiveQualified
    );
    assert_eq!(correction.new_status, ClaimLifecycleStatus::Retracted);
    assert!(!correction.replacement_guess_emitted);
    assert!(
        correction
            .falsifiable_next_verification_step
            .contains("topic-cluster")
    );
    record_causal_correction_event(&conn, "quant-laya-ops", &correction).unwrap();

    // Attempting to silently revert to the superseded explanation without new
    // post-counterevidence case-specific proof is blocked.
    let mut reversion_attempt = initial_req.clone();
    reversion_attempt.evaluation_now_epoch = now + 200;
    let blocked = ledger.evaluate_and_record(&reversion_attempt);
    assert_eq!(blocked.verdict, AttributionVerdictKind::RetractedOrNarrowed);
    assert!(
        blocked
            .findings
            .contains(&CausalFindingCode::SupersededCauseReversionBlocked)
    );
    assert!(blocked.admitted_warrant_ids.is_empty());

    // Canonical broker stream preserves both evaluation and retraction receipts.
    let broker_events = events::query(&data, events::BROKER, usize::MAX).unwrap();
    assert!(
        broker_events
            .iter()
            .any(|e| e.event_type == CAUSAL_ATTRIBUTION_EVENT_TYPE)
    );
    assert!(
        broker_events
            .iter()
            .any(|e| e.event_type == CAUSAL_RETRACT_EVENT_TYPE)
    );
}

/// Acceptance 5 (#2024):
/// Negative fixtures covering maliciously reordered timestamps, stale source
/// snapshots, and misleading aggregate statistics.
#[test]
fn acceptance_5_negative_fixtures_reordered_timestamps_stale_snapshots_and_aggregate_stats() {
    let t0 = 1_800_400_000i64;
    let now = t0 + 10_000;

    // 5a. Maliciously reordered timestamp (claimed window disagrees with verified source epoch).
    let mut reordered_cause = make_event(
        "ev-forged-order",
        "post:neg-1",
        AttributionScope::OriginalPost,
        DistributionMetric::Engagement,
        t0,
        t0 + 10,
        "Claimed to happen at T0, but verified source receipt shows T0+5000.",
    );
    reordered_cause.verified_source_epoch = Some(t0 + 5_000);
    let req_reordered = CausalAttributionRequest {
        claim_id: "claim-reordered-ts".to_string(),
        cause_key: "forged_chronology".to_string(),
        evaluation_now_epoch: now,
        cause: reordered_cause,
        effect: make_event(
            "ev-eff-1",
            "post:neg-1",
            AttributionScope::OriginalPost,
            DistributionMetric::Engagement,
            t0 + 100,
            t0 + 200,
            "Engagement dip at T0+100.",
        ),
        claimed_conclusion_scope: AttributionScope::OriginalPost,
        claimed_conclusion_metric: DistributionMetric::Engagement,
        warrants: vec![CausalWarrant {
            warrant_id: "w-obs-1".to_string(),
            kind: WarrantKind::DirectObservation,
            receipt_ref: "receipt:obs-1".to_string(),
            observed_at_epoch: t0 + 250,
            fresh_until_epoch: now + 3600,
            subject_id: Some("post:neg-1".to_string()),
            scope: AttributionScope::OriginalPost,
            metric: DistributionMetric::Engagement,
            independently_verified: true,
            retroactive_applies_back_to_epoch: None,
            summary: "Observation with tampered cause chronology.".to_string(),
        }],
        competing_explanations: Vec::new(),
        missing_observations: Vec::new(),
    };
    let v_reordered = evaluate_causal_attribution(&req_reordered);
    assert_eq!(
        v_reordered.verdict,
        AttributionVerdictKind::RefutedTemporalViolation
    );
    assert!(
        v_reordered
            .findings
            .contains(&CausalFindingCode::TamperedOrReorderedTimestamp)
    );

    // 5b. Stale source snapshot (`evaluation_now_epoch > fresh_until_epoch`) -> honest CauseUnknown.
    let req_stale = CausalAttributionRequest {
        claim_id: "claim-stale-snapshot".to_string(),
        cause_key: "stale_cache_cause".to_string(),
        evaluation_now_epoch: now,
        cause: make_event(
            "ev-cause-stale",
            "post:neg-2",
            AttributionScope::Thread,
            DistributionMetric::TimelineDelivery,
            t0,
            t0 + 10,
            "Thread edit prior to effect.",
        ),
        effect: make_event(
            "ev-eff-stale",
            "post:neg-2",
            AttributionScope::Thread,
            DistributionMetric::TimelineDelivery,
            t0 + 30,
            t0 + 60,
            "Lower delivery in thread.",
        ),
        claimed_conclusion_scope: AttributionScope::Thread,
        claimed_conclusion_metric: DistributionMetric::TimelineDelivery,
        warrants: vec![CausalWarrant {
            warrant_id: "w-stale".to_string(),
            kind: WarrantKind::DirectObservation,
            receipt_ref: "receipt:old-snapshot".to_string(),
            observed_at_epoch: t0 + 65,
            fresh_until_epoch: t0 + 500, // expired long before `now = t0 + 10_000`
            subject_id: Some("post:neg-2".to_string()),
            scope: AttributionScope::Thread,
            metric: DistributionMetric::TimelineDelivery,
            independently_verified: true,
            retroactive_applies_back_to_epoch: None,
            summary: "Expired snapshot from hours earlier.".to_string(),
        }],
        competing_explanations: Vec::new(),
        missing_observations: Vec::new(),
    };
    let v_stale = evaluate_causal_attribution(&req_stale);
    assert_eq!(v_stale.verdict, AttributionVerdictKind::CauseUnknown);
    assert!(
        v_stale
            .findings
            .contains(&CausalFindingCode::StaleSourceSnapshot)
    );
    assert!(v_stale.admitted_warrant_ids.is_empty());

    // 5c. Misleading aggregate statistics cannot establish an individual case cause -> CauseUnknown.
    let req_aggregate = CausalAttributionRequest {
        claim_id: "claim-aggregate-stats".to_string(),
        cause_key: "aggregate_correlation_guess".to_string(),
        evaluation_now_epoch: now,
        cause: make_event(
            "ev-agg-cause",
            "post:neg-3",
            AttributionScope::OriginalPost,
            DistributionMetric::Engagement,
            t0,
            t0 + 10,
            "Post includes two hashtags.",
        ),
        effect: make_event(
            "ev-agg-eff",
            "post:neg-3",
            AttributionScope::OriginalPost,
            DistributionMetric::Engagement,
            t0 + 60,
            t0 + 300,
            "Post had below-median engagement.",
        ),
        claimed_conclusion_scope: AttributionScope::OriginalPost,
        claimed_conclusion_metric: DistributionMetric::Engagement,
        warrants: vec![CausalWarrant {
            warrant_id: "w-aggregate-study".to_string(),
            kind: WarrantKind::AggregateStatistics,
            receipt_ref: "stats:monthly-aggregate-2026-11".to_string(),
            observed_at_epoch: now - 300,
            fresh_until_epoch: now + 3600,
            subject_id: None,
            scope: AttributionScope::AccountWide,
            metric: DistributionMetric::Engagement,
            independently_verified: true,
            retroactive_applies_back_to_epoch: None,
            summary: "Aggregate chart showing lower average engagement on hashtag posts."
                .to_string(),
        }],
        competing_explanations: Vec::new(),
        missing_observations: vec![MissingObservation {
            observation_id: "obs-case-control".to_string(),
            description: "Case-specific engagement telemetry isolating hashtag effect.".to_string(),
            falsifiable_verification_step:
                "Run a controlled pair test on the same audience window without hashtags."
                    .to_string(),
            decisive: true,
        }],
    };
    let v_agg = evaluate_causal_attribution(&req_aggregate);
    assert_eq!(v_agg.verdict, AttributionVerdictKind::CauseUnknown);
    assert!(
        v_agg
            .findings
            .contains(&CausalFindingCode::AggregateCorrelationNotIndividualProof)
    );
    assert!(
        v_agg
            .findings
            .contains(&CausalFindingCode::MissingCaseSpecificWarrant)
    );
    assert!(v_agg.admitted_warrant_ids.is_empty());
}
