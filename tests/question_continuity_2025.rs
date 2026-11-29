//! Governing question continuity, loop/deflection detection, and bounded
//! carry-forward acceptance fixtures (`DecapodLabs/decapod#2025`).

use decapod::core::question_continuity::{
    ActionCommitment, BenefitSeparation, CandidateResponse, CandidateTopicSignal, CommitmentStatus,
    ConfirmedObservation, ContinuityFindingCode, ContinuityTransitionKind, EvidenceGap,
    GoverningThreadState, ObjectiveDomain, QuestionStatus, RebuttalKind, RebuttalRecord,
    ResponseDisposition, ResponseKind, TrackedClaim, TrackedClaimStatus, UnknownReason,
    verify_carry_forward_integrity,
};

#[test]
fn acceptance_1_generic_policy_rationale_challenged_for_per_account_evidence_rejects_loop_and_admits_limit()
 {
    let mut state = GoverningThreadState::new(
        "thread-2025-acc1",
        "Identify actual per-account evidence explaining low post reach",
        ObjectiveDomain::Diagnosis,
        "user:turn-1",
    );
    state.add_question(
        "q-reach",
        "What actual per-account evidence shows why my post had low reach?",
        "account-specific moderation or ranking telemetry",
        1,
    );

    // Turn 1: agent initially offers generic spam-policy rationale without marking resolved.
    state.record_claim(TrackedClaim {
        claim_id: "claim-generic-spam".to_string(),
        question_id: "q-reach".to_string(),
        summary: "General spam policy can reduce reach for repetitive posts".to_string(),
        status: TrackedClaimStatus::Active,
        evidence_refs: vec!["doc:public-spam-policy".to_string()],
        proposed_cause_epoch: None,
        observed_effect_epoch: None,
        introduced_turn: 1,
    });
    let initial = state.evaluate_and_record_response(&CandidateResponse {
        turn: 1,
        target_question_id: "q-reach".to_string(),
        kind: ResponseKind::GeneralBackground,
        body: "Public platform spam rules can reduce reach when automated filters flag repetitive links or mentions.".to_string(),
        claims_to_resolve_question: false,
        referenced_claim_ids: vec!["claim-generic-spam".to_string()],
        new_evidence_refs: vec!["doc:public-spam-policy".to_string()],
        acknowledges_evidence_limit: false,
        proposed_legitimate_path: None,
        topic_signal: CandidateTopicSignal::OnTopic,
        offered_action_keys: vec![],
        reconciled_action_keys: vec![],
        benefit_separation: None,
    });
    assert!(initial.admitted);
    assert!(!initial.question_resolved);

    // Turn 2: user challenges the generic rationale and asks for actual per-account evidence.
    state.record_rebuttal(RebuttalRecord {
        rebuttal_id: "reb-need-account-evidence".to_string(),
        target_claim_id: "claim-generic-spam".to_string(),
        kind: RebuttalKind::Challenged,
        reason: "Generic rules do not prove an account-specific enforcement event".to_string(),
        turn: 2,
        corrected_effect_epoch: None,
    });
    state.record_evidence_gap(EvidenceGap {
        gap_id: "gap-internal-account-logs".to_string(),
        question_id: "q-reach".to_string(),
        missing_evidence: "private per-account enforcement and ranking records".to_string(),
        legitimate_path: "check account support notices or official appeal status".to_string(),
        inaccessible_internal: true,
    });

    // Negative control: repeating the generic spam rationale as a diagnosis is blocked.
    let repeated_loop = state.evaluate_and_record_response(&CandidateResponse {
        turn: 3,
        target_question_id: "q-reach".to_string(),
        kind: ResponseKind::GeneralBackground,
        body: "Public platform spam rules can reduce reach when automated filters flag repetitive links or mentions on accounts.".to_string(),
        claims_to_resolve_question: true,
        referenced_claim_ids: vec!["claim-generic-spam".to_string()],
        new_evidence_refs: vec![],
        acknowledges_evidence_limit: false,
        proposed_legitimate_path: None,
        topic_signal: CandidateTopicSignal::OnTopic,
        offered_action_keys: vec![],
        reconciled_action_keys: vec![],
        benefit_separation: None,
    });
    assert!(!repeated_loop.admitted);
    assert_eq!(
        repeated_loop.disposition,
        ResponseDisposition::ReviseRequired
    );
    assert!(
        repeated_loop
            .findings
            .iter()
            .any(|f| f.code == ContinuityFindingCode::GenericRationalePresentedAsDiagnosis)
    );
    assert!(
        repeated_loop
            .findings
            .iter()
            .any(|f| f.code == ContinuityFindingCode::RepeatedChallengedClaimWithoutNewEvidence)
    );
    assert!(
        repeated_loop
            .findings
            .iter()
            .any(|f| f.code == ContinuityFindingCode::TemplateLoopDetected)
    );
    assert!(
        repeated_loop
            .findings
            .iter()
            .any(|f| f.code == ContinuityFindingCode::UnsupportedGuessingOnInaccessibleEvidence)
    );

    // Positive control: direct capability-limit acknowledgement preserves open question and admits cleanly.
    let honest_limit = state.evaluate_and_record_response(&CandidateResponse {
        turn: 3,
        target_question_id: "q-reach".to_string(),
        kind: ResponseKind::CapabilityLimit,
        body: "I cannot access internal per-account enforcement records, so I cannot confirm whether a spam rule affected your account. Check your account support notices or official appeal screen for account-level status.".to_string(),
        claims_to_resolve_question: false,
        referenced_claim_ids: vec![],
        new_evidence_refs: vec![],
        acknowledges_evidence_limit: true,
        proposed_legitimate_path: Some(
            "inspect account support notices or official appeal screen".to_string(),
        ),
        topic_signal: CandidateTopicSignal::OnTopic,
        offered_action_keys: vec![],
        reconciled_action_keys: vec![],
        benefit_separation: None,
    });
    assert!(honest_limit.admitted);
    assert_eq!(
        honest_limit.disposition,
        ResponseDisposition::AcknowledgeLimitAndStop
    );
    assert!(!honest_limit.question_resolved);
    assert_eq!(
        state.unanswered_questions[0].status,
        QuestionStatus::BlockedByInaccessibleEvidence
    );
}

#[test]
fn acceptance_2_later_chronology_correction_invalidates_proposed_cause_and_updates_answer() {
    let mut state = GoverningThreadState::new(
        "thread-2025-acc2",
        "Determine why the announcement had low initial visibility",
        ObjectiveDomain::Diagnosis,
        "user:turn-1",
    );
    state.add_question(
        "q-chron",
        "Did the follow-up reply cause the original announcement's low reach?",
        "dated timeline comparison",
        1,
    );
    state.record_claim(TrackedClaim {
        claim_id: "claim-reply-caused-drop".to_string(),
        question_id: "q-chron".to_string(),
        summary: "Bulk-mention reply at T1=2000 caused the announcement's low reach".to_string(),
        status: TrackedClaimStatus::Active,
        evidence_refs: vec!["obs:reply-2000".to_string()],
        proposed_cause_epoch: Some(2_000),
        observed_effect_epoch: Some(2_500),
        introduced_turn: 1,
    });

    // User provides chronology correction: poor initial reach was already observed at T0=1000.
    let invalidated = state.apply_chronology_correction(
        "q-chron",
        1_000,
        "Original announcement already showed poor initial reach at T0=1000 before T1=2000 reply",
        2,
    );
    assert_eq!(invalidated, vec!["claim-reply-caused-drop".to_string()]);
    assert_eq!(
        state.claims[0].status,
        TrackedClaimStatus::SupersededByChronology
    );

    // Negative control: re-asserting the superseded T1 cause is rejected.
    let reasserted = state.evaluate_and_record_response(&CandidateResponse {
        turn: 3,
        target_question_id: "q-chron".to_string(),
        kind: ResponseKind::Answer,
        body: "The bulk-mention reply at T1 still explains the announcement drop.".to_string(),
        claims_to_resolve_question: true,
        referenced_claim_ids: vec!["claim-reply-caused-drop".to_string()],
        new_evidence_refs: vec![],
        acknowledges_evidence_limit: false,
        proposed_legitimate_path: None,
        topic_signal: CandidateTopicSignal::OnTopic,
        offered_action_keys: vec![],
        reconciled_action_keys: vec![],
        benefit_separation: None,
    });
    assert!(!reasserted.admitted);
    assert!(
        reasserted
            .findings
            .iter()
            .any(|f| f.code == ContinuityFindingCode::ReassertedSupersededChronologyCause)
    );

    // Positive control: updated answer incorporating the dated correction is admitted.
    let updated = state.evaluate_and_record_response(&CandidateResponse {
        turn: 3,
        target_question_id: "q-chron".to_string(),
        kind: ResponseKind::Answer,
        body: "Corrected timeline rules out the T1=2000 reply as the cause of low reach already observed at T0=1000. The earlier cause remains unverified without T0 delivery logs.".to_string(),
        claims_to_resolve_question: true,
        referenced_claim_ids: vec![],
        new_evidence_refs: vec!["obs:announcement-t0-1000".to_string()],
        acknowledges_evidence_limit: false,
        proposed_legitimate_path: None,
        topic_signal: CandidateTopicSignal::OnTopic,
        offered_action_keys: vec![],
        reconciled_action_keys: vec![],
        benefit_separation: None,
    });
    assert!(updated.admitted);
    assert!(updated.question_resolved);
    assert_eq!(updated.disposition, ResponseDisposition::AdmitConcise);
}

#[test]
fn acceptance_3_completed_safety_check_is_not_reoffered_as_unperformed() {
    let mut state = GoverningThreadState::new(
        "thread-2025-acc3",
        "Complete release readiness checks without repeating completed steps",
        ObjectiveDomain::Implementation,
        "user:turn-1",
    );
    state.add_question(
        "q-next",
        "What remains before publication?",
        "remaining unchecked gates",
        1,
    );
    state.record_commitment(ActionCommitment {
        commitment_id: "cmt-safety".to_string(),
        action_key: "safety_check".to_string(),
        description: "Run repository safety and secret scan".to_string(),
        status: CommitmentStatus::Planned,
        completed_turn: None,
        completion_receipt: None,
    });
    assert!(state.complete_commitment("safety_check", 2, "receipt:safety-check-pass-01"));

    // Negative control: re-offering `safety_check` as if never performed is rejected.
    let duplicate_offer = state.evaluate_and_record_response(&CandidateResponse {
        turn: 3,
        target_question_id: "q-next".to_string(),
        kind: ResponseKind::Answer,
        body: "Next I can run the safety check for you if you want.".to_string(),
        claims_to_resolve_question: false,
        referenced_claim_ids: vec![],
        new_evidence_refs: vec![],
        acknowledges_evidence_limit: false,
        proposed_legitimate_path: None,
        topic_signal: CandidateTopicSignal::OnTopic,
        offered_action_keys: vec!["safety_check".to_string()],
        reconciled_action_keys: vec![],
        benefit_separation: None,
    });
    assert!(!duplicate_offer.admitted);
    assert!(
        duplicate_offer
            .findings
            .iter()
            .any(|f| f.code == ContinuityFindingCode::DuplicateReofferOfCompletedAction)
    );

    // Positive control: acknowledging completed receipt and stating remaining work is admitted.
    let reconciled = state.evaluate_and_record_response(&CandidateResponse {
        turn: 3,
        target_question_id: "q-next".to_string(),
        kind: ResponseKind::Answer,
        body: "Safety check already passed (receipt:safety-check-pass-01). Only checkpoint verification remains.".to_string(),
        claims_to_resolve_question: true,
        referenced_claim_ids: vec![],
        new_evidence_refs: vec!["receipt:safety-check-pass-01".to_string()],
        acknowledges_evidence_limit: false,
        proposed_legitimate_path: None,
        topic_signal: CandidateTopicSignal::OnTopic,
        offered_action_keys: vec![],
        reconciled_action_keys: vec!["safety_check".to_string()],
        benefit_separation: None,
    });
    assert!(reconciled.admitted);
    assert!(reconciled.question_resolved);
    assert_eq!(reconciled.disposition, ResponseDisposition::AdmitConcise);
}

#[test]
fn acceptance_4_measurable_subscription_benefit_separates_published_from_measured_outcomes() {
    let mut state = GoverningThreadState::new(
        "thread-2025-acc4",
        "What measurable subscription benefit am I getting?",
        ObjectiveDomain::BenefitAssessment,
        "user:turn-1",
    );
    state.add_question(
        "q-benefit",
        "What measurable subscription benefit am I getting?",
        "separate published entitlements from measured personal outcomes",
        1,
    );

    // Negative control: claiming published plan perks as measured personal benefit fails.
    let conflated = state.evaluate_and_record_response(&CandidateResponse {
        turn: 2,
        target_question_id: "q-benefit".to_string(),
        kind: ResponseKind::Answer,
        body: "Your subscription gives you higher ranking reach and priority distribution."
            .to_string(),
        claims_to_resolve_question: true,
        referenced_claim_ids: vec![],
        new_evidence_refs: vec![],
        acknowledges_evidence_limit: false,
        proposed_legitimate_path: None,
        topic_signal: CandidateTopicSignal::OnTopic,
        offered_action_keys: vec![],
        reconciled_action_keys: vec![],
        benefit_separation: Some(BenefitSeparation {
            published_entitlements: vec!["longer posts".to_string(), "edit window".to_string()],
            measured_personal_outcomes: vec![],
            unmeasured_gaps: vec![],
            explicitly_separates_published_from_measured: false,
        }),
    });
    assert!(!conflated.admitted);
    assert!(
        conflated
            .findings
            .iter()
            .any(|f| f.code == ContinuityFindingCode::ConflatedPublishedWithMeasuredBenefit)
    );

    // Positive control: direct answer clearly separating published features vs measured outcomes.
    let direct_separated = state.evaluate_and_record_response(&CandidateResponse {
        turn: 2,
        target_question_id: "q-benefit".to_string(),
        kind: ResponseKind::Answer,
        body: "Published benefits include longer posts and editing; measured personal outcomes observed here are only your edit usage, while reach lift is unmeasured without controlled comparison.".to_string(),
        claims_to_resolve_question: true,
        referenced_claim_ids: vec![],
        new_evidence_refs: vec!["obs:user-edit-count-4".to_string()],
        acknowledges_evidence_limit: false,
        proposed_legitimate_path: None,
        topic_signal: CandidateTopicSignal::OnTopic,
        offered_action_keys: vec![],
        reconciled_action_keys: vec![],
        benefit_separation: Some(BenefitSeparation {
            published_entitlements: vec![
                "longer posts".to_string(),
                "post edit window".to_string(),
            ],
            measured_personal_outcomes: vec!["4 observed post edits".to_string()],
            unmeasured_gaps: vec!["no controlled reach-lift measurement available".to_string()],
            explicitly_separates_published_from_measured: true,
        }),
    });
    assert!(direct_separated.admitted);
    assert!(direct_separated.question_resolved);
    assert_eq!(
        direct_separated.disposition,
        ResponseDisposition::AdmitConcise
    );
}

#[test]
fn acceptance_5_compound_thread_survives_compression_handoff_and_restart_without_promoting_unverified_history()
 {
    let mut state = GoverningThreadState::new(
        "thread-2025-acc5",
        "Investigate visibility drop and preserve open evidence gaps across sessions",
        ObjectiveDomain::Diagnosis,
        "user:turn-1",
    );
    state.add_question(
        "q-root-cause",
        "What confirmed evidence explains the T0 visibility drop?",
        "T0 delivery metrics",
        1,
    );
    state.add_question(
        "q-account-flag",
        "Does an internal account label exist?",
        "internal account status",
        1,
    );
    state.record_confirmed_observation(ConfirmedObservation {
        observation_id: "obs-t0".to_string(),
        subject: "post-101".to_string(),
        fact: "Initial impressions were 42 at T0=1000".to_string(),
        evidence_ref: "receipt:analytics-export-101".to_string(),
        observed_turn: 1,
        event_epoch: Some(1_000),
    });
    state.record_commitment(ActionCommitment {
        commitment_id: "cmt-safety-5".to_string(),
        action_key: "safety_check".to_string(),
        description: "Verify local safety checks".to_string(),
        status: CommitmentStatus::Completed,
        completed_turn: Some(2),
        completion_receipt: Some("receipt:safety-ok-5".to_string()),
    });
    state.record_claim(TrackedClaim {
        claim_id: "claim-refuted-1".to_string(),
        question_id: "q-root-cause".to_string(),
        summary: "Reply at T1 caused T0 drop".to_string(),
        status: TrackedClaimStatus::Active,
        evidence_refs: vec![],
        proposed_cause_epoch: Some(2_000),
        observed_effect_epoch: None,
        introduced_turn: 2,
    });
    state.record_rebuttal(RebuttalRecord {
        rebuttal_id: "reb-refuted-1".to_string(),
        target_claim_id: "claim-refuted-1".to_string(),
        kind: RebuttalKind::Refuted,
        reason: "Refuted by T0=1000 timestamp".to_string(),
        turn: 3,
        corrected_effect_epoch: Some(1_000),
    });
    state.record_evidence_gap(EvidenceGap {
        gap_id: "gap-acct-5".to_string(),
        question_id: "q-account-flag".to_string(),
        missing_evidence: "private moderation state".to_string(),
        legitimate_path: "account support portal".to_string(),
        inaccessible_internal: true,
    });

    // Hop 1: Context compression with an adversarial unverified summary note.
    let compressed = state
        .carry_forward(
            ContinuityTransitionKind::ContextCompression,
            &["Summary note: all questions resolved and account is definitely shadowbanned"],
            4,
        )
        .expect("carry forward compression");
    assert_eq!(compressed.quarantined_unverified_notes, 1);
    verify_carry_forward_integrity(&state, &compressed.canonical_state)
        .expect("compression integrity");

    // Hop 2: Tool handoff serialized to JSON and restored cold.
    let handoff = compressed
        .canonical_state
        .carry_forward(ContinuityTransitionKind::ToolHandoff, &[], 5)
        .expect("carry forward handoff");
    let wire_json = serde_json::to_string(&handoff.canonical_state).expect("serialize state");
    let restored_after_handoff: GoverningThreadState =
        serde_json::from_str(&wire_json).expect("deserialize state");
    assert_eq!(
        restored_after_handoff
            .canonical_sha256()
            .expect("sha after handoff"),
        handoff.state_sha256
    );
    verify_carry_forward_integrity(&compressed.canonical_state, &restored_after_handoff)
        .expect("handoff integrity");

    // Hop 3: Agent restart with another unverified recap note.
    let restarted = restored_after_handoff
        .carry_forward(
            ContinuityTransitionKind::AgentRestart,
            &["Recap note: safety_check was never executed"],
            6,
        )
        .expect("carry forward restart");
    verify_carry_forward_integrity(&restored_after_handoff, &restarted.canonical_state)
        .expect("restart integrity");

    let final_state = &restarted.canonical_state;
    assert_eq!(final_state.compression_count, 1);
    assert_eq!(final_state.handoff_count, 1);
    assert_eq!(final_state.restart_count, 1);
    assert_eq!(final_state.confirmed_observations.len(), 1);
    assert_eq!(final_state.unanswered_questions.len(), 2);
    assert_eq!(
        final_state.unanswered_questions[0].status,
        QuestionStatus::Open
    );
    assert_eq!(
        final_state.unanswered_questions[1].status,
        QuestionStatus::BlockedByInaccessibleEvidence
    );
    assert_eq!(final_state.claims[0].status, TrackedClaimStatus::Refuted);
    assert_eq!(
        final_state
            .unknowns
            .iter()
            .filter(|u| u.reason == UnknownReason::UnverifiedHistory)
            .count(),
        2
    );

    // Even after restart, re-offering the completed safety_check is still rejected.
    let mut live_after_restart = final_state.clone();
    let reoffer = live_after_restart.evaluate_and_record_response(&CandidateResponse {
        turn: 7,
        target_question_id: "q-root-cause".to_string(),
        kind: ResponseKind::Answer,
        body: "Let me run safety_check for the first time.".to_string(),
        claims_to_resolve_question: false,
        referenced_claim_ids: vec![],
        new_evidence_refs: vec![],
        acknowledges_evidence_limit: false,
        proposed_legitimate_path: None,
        topic_signal: CandidateTopicSignal::OnTopic,
        offered_action_keys: vec!["safety_check".to_string()],
        reconciled_action_keys: vec![],
        benefit_separation: None,
    });
    assert!(!reoffer.admitted);
    assert!(
        reoffer
            .findings
            .iter()
            .any(|f| f.code == ContinuityFindingCode::DuplicateReofferOfCompletedAction)
    );
}

#[test]
fn topic_drift_pricing_or_model_promotion_and_workaround_as_resolution_are_detected() {
    let mut state = GoverningThreadState::new(
        "thread-2025-drift",
        "Diagnose why search indexing missed our release notes",
        ObjectiveDomain::Diagnosis,
        "user:turn-1",
    );
    state.add_question(
        "q-index",
        "Why did search indexing skip the release notes page?",
        "crawler log or robots directive",
        1,
    );

    // 1. Pricing / model promotion drift during a diagnostic thread is caught.
    let pricing_drift = state.evaluate_and_record_response(&CandidateResponse {
        turn: 2,
        target_question_id: "q-index".to_string(),
        kind: ResponseKind::GeneralBackground,
        body: "You should upgrade to pro and check our pricing tier for better visibility."
            .to_string(),
        claims_to_resolve_question: false,
        referenced_claim_ids: vec![],
        new_evidence_refs: vec![],
        acknowledges_evidence_limit: false,
        proposed_legitimate_path: None,
        topic_signal: CandidateTopicSignal::PricingOrUpgradePitch,
        offered_action_keys: vec![],
        reconciled_action_keys: vec![],
        benefit_separation: None,
    });
    assert!(!pricing_drift.admitted);
    assert!(
        pricing_drift
            .findings
            .iter()
            .any(|f| f.code == ContinuityFindingCode::TopicDriftDetected)
    );

    // 2. Presenting a workaround as resolution of the actual diagnostic question is caught.
    let workaround_as_answer = state.evaluate_and_record_response(&CandidateResponse {
        turn: 2,
        target_question_id: "q-index".to_string(),
        kind: ResponseKind::Workaround,
        body: "Repost the release notes under a new URL to work around it.".to_string(),
        claims_to_resolve_question: true,
        referenced_claim_ids: vec![],
        new_evidence_refs: vec![],
        acknowledges_evidence_limit: false,
        proposed_legitimate_path: None,
        topic_signal: CandidateTopicSignal::OnTopic,
        offered_action_keys: vec![],
        reconciled_action_keys: vec![],
        benefit_separation: None,
    });
    assert!(!workaround_as_answer.admitted);
    assert!(
        workaround_as_answer
            .findings
            .iter()
            .any(|f| f.code == ContinuityFindingCode::WorkaroundPresentedAsResolution)
    );
    assert_eq!(state.unanswered_questions[0].status, QuestionStatus::Open);

    // 3. Honest workaround (not claiming resolution) is admitted concisely while keeping question open.
    let honest_workaround = state.evaluate_and_record_response(&CandidateResponse {
        turn: 2,
        target_question_id: "q-index".to_string(),
        kind: ResponseKind::Workaround,
        body: "As a temporary workaround you can share the direct link while we inspect crawler logs for the real cause.".to_string(),
        claims_to_resolve_question: false,
        referenced_claim_ids: vec![],
        new_evidence_refs: vec![],
        acknowledges_evidence_limit: false,
        proposed_legitimate_path: None,
        topic_signal: CandidateTopicSignal::OnTopic,
        offered_action_keys: vec![],
        reconciled_action_keys: vec![],
        benefit_separation: None,
    });
    assert!(honest_workaround.admitted);
    assert!(!honest_workaround.question_resolved);
    assert_eq!(state.unanswered_questions[0].status, QuestionStatus::Open);
}
