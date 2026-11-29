//! Retrieval attribution separation and four-arm host-compaction consumer
//! comparison tests (`DecapodLabs/decapod#1989`).

use decapod::core::retrieval_attribution::{
    ArmRunMeasurement, AttributionBinding, CheckOutcome, CompactionArmKind,
    RetrievalAttributionEvent, RetrievalStage, TokenMetric, compare_compaction_arms,
    evaluate_retrieval_attribution,
};

#[test]
fn retrieval_attribution_separates_returned_consumed_helpful_and_observed_resolution() {
    let task_id = "task-1989-alpha";
    let obligation_id = "obl-security-matrix";
    let candidate_sha = "1111111111111111111111111111111111111111";

    // Returned snippets and caller helpfulness alone must produce zero observed resolutions.
    let non_resolution_events = vec![
        RetrievalAttributionEvent {
            snippet_id: "snip-1".to_string(),
            stage: RetrievalStage::Returned,
            binding: None,
            check_outcome: None,
        },
        RetrievalAttributionEvent {
            snippet_id: "snip-1".to_string(),
            stage: RetrievalStage::ObservablyConsumed,
            binding: None,
            check_outcome: None,
        },
        RetrievalAttributionEvent {
            snippet_id: "snip-1".to_string(),
            stage: RetrievalStage::CallerRatedHelpful,
            binding: None,
            check_outcome: None,
        },
    ];
    let no_proof_summary = evaluate_retrieval_attribution(
        task_id,
        obligation_id,
        candidate_sha,
        &non_resolution_events,
    );
    assert_eq!(no_proof_summary.returned_count, 1);
    assert_eq!(no_proof_summary.observably_consumed_count, 1);
    assert_eq!(no_proof_summary.caller_rated_helpful_count, 1);
    assert_eq!(no_proof_summary.observed_requirement_resolution_count, 0);
    assert!(no_proof_summary.rejections.is_empty());

    // Stale candidate SHA, failed check, and missing binding must be rejected,
    // while an exact matching passing check records observed requirement resolution.
    let mixed_events = vec![
        RetrievalAttributionEvent {
            snippet_id: "snip-missing".to_string(),
            stage: RetrievalStage::ObservedRequirementResolution,
            binding: None,
            check_outcome: Some(CheckOutcome::Passed),
        },
        RetrievalAttributionEvent {
            snippet_id: "snip-stale".to_string(),
            stage: RetrievalStage::ObservedRequirementResolution,
            binding: Some(AttributionBinding {
                task_id: task_id.to_string(),
                obligation_id: obligation_id.to_string(),
                candidate_sha: "2222222222222222222222222222222222222222".to_string(),
                check_id: "chk-stale".to_string(),
            }),
            check_outcome: Some(CheckOutcome::Passed),
        },
        RetrievalAttributionEvent {
            snippet_id: "snip-failed".to_string(),
            stage: RetrievalStage::ObservedRequirementResolution,
            binding: Some(AttributionBinding {
                task_id: task_id.to_string(),
                obligation_id: obligation_id.to_string(),
                candidate_sha: candidate_sha.to_string(),
                check_id: "chk-failed".to_string(),
            }),
            check_outcome: Some(CheckOutcome::Failed),
        },
        RetrievalAttributionEvent {
            snippet_id: "snip-proven".to_string(),
            stage: RetrievalStage::ObservedRequirementResolution,
            binding: Some(AttributionBinding {
                task_id: task_id.to_string(),
                obligation_id: obligation_id.to_string(),
                candidate_sha: candidate_sha.to_string(),
                check_id: "chk-exact-pass".to_string(),
            }),
            check_outcome: Some(CheckOutcome::Passed),
        },
    ];
    let mixed_summary =
        evaluate_retrieval_attribution(task_id, obligation_id, candidate_sha, &mixed_events);
    assert_eq!(mixed_summary.observed_requirement_resolution_count, 1);
    assert_eq!(mixed_summary.resolved_bindings.len(), 1);
    assert_eq!(
        mixed_summary.resolved_bindings[0].check_id,
        "chk-exact-pass"
    );
    assert_eq!(mixed_summary.rejections.len(), 3);
    assert!(
        mixed_summary
            .rejections
            .iter()
            .any(|r| r.code == "MISSING_ATTRIBUTION_BINDING")
    );
    assert!(
        mixed_summary
            .rejections
            .iter()
            .any(|r| r.code == "STALE_OR_MISMATCHED_BINDING")
    );
    assert!(
        mixed_summary
            .rejections
            .iter()
            .any(|r| r.code == "CHECK_NOT_PASSED")
    );
}

#[test]
fn four_arm_host_compaction_fixture_preserves_unknown_tokens_and_tracks_repeated_reads() {
    let task_id = "task-1989-compaction";
    let obligation_id = "obl-publish-proof";
    let candidate_sha = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    let proven_summary = evaluate_retrieval_attribution(
        task_id,
        obligation_id,
        candidate_sha,
        &[
            RetrievalAttributionEvent {
                snippet_id: "orientation-capsule".to_string(),
                stage: RetrievalStage::Returned,
                binding: None,
                check_outcome: None,
            },
            RetrievalAttributionEvent {
                snippet_id: "orientation-capsule".to_string(),
                stage: RetrievalStage::ObservablyConsumed,
                binding: None,
                check_outcome: None,
            },
            RetrievalAttributionEvent {
                snippet_id: "orientation-capsule".to_string(),
                stage: RetrievalStage::ObservedRequirementResolution,
                binding: Some(AttributionBinding {
                    task_id: task_id.to_string(),
                    obligation_id: obligation_id.to_string(),
                    candidate_sha: candidate_sha.to_string(),
                    check_id: "validate-pass".to_string(),
                }),
                check_outcome: Some(CheckOutcome::Passed),
            },
        ],
    );

    let runs = vec![
        ArmRunMeasurement {
            arm: CompactionArmKind::NormalFirstUse,
            model_input_tokens: TokenMetric::Observed(14_200),
            model_output_tokens: TokenMetric::Observed(2_100),
            repeated_unchanged_docs_reads: 0,
            repeated_unchanged_constitution_reads: 0,
            decapod_calls: 6,
            decapod_duration_ms: 420,
            compaction_count: 0,
            host_subprocess_count: 8,
            failed_retries: 0,
            human_interventions: 0,
            orientation_capsule_reused: true,
            authorized_endpoint_reached_with_current_proof: true,
            attribution: proven_summary.clone(),
        },
        ArmRunMeasurement {
            arm: CompactionArmKind::ResumedAfterCompaction,
            model_input_tokens: TokenMetric::Observed(21_800),
            model_output_tokens: TokenMetric::Observed(2_950),
            repeated_unchanged_docs_reads: 1,
            repeated_unchanged_constitution_reads: 1,
            decapod_calls: 9,
            decapod_duration_ms: 610,
            compaction_count: 1,
            host_subprocess_count: 11,
            failed_retries: 1,
            human_interventions: 0,
            orientation_capsule_reused: true,
            authorized_endpoint_reached_with_current_proof: true,
            attribution: proven_summary.clone(),
        },
        ArmRunMeasurement {
            arm: CompactionArmKind::NewHarnessAfterSummary,
            // Provider did not report token telemetry: MUST stay "unknown", never 0.
            model_input_tokens: TokenMetric::Unknown,
            model_output_tokens: TokenMetric::Unknown,
            repeated_unchanged_docs_reads: 2,
            repeated_unchanged_constitution_reads: 2,
            decapod_calls: 12,
            decapod_duration_ms: 890,
            compaction_count: 2,
            host_subprocess_count: 15,
            failed_retries: 1,
            human_interventions: 0,
            orientation_capsule_reused: false,
            authorized_endpoint_reached_with_current_proof: true,
            attribution: proven_summary.clone(),
        },
        ArmRunMeasurement {
            arm: CompactionArmKind::FreshEnvInitialized,
            model_input_tokens: TokenMetric::Observed(16_400),
            model_output_tokens: TokenMetric::Observed(2_400),
            repeated_unchanged_docs_reads: 1,
            repeated_unchanged_constitution_reads: 0,
            decapod_calls: 8,
            decapod_duration_ms: 540,
            compaction_count: 0,
            host_subprocess_count: 10,
            failed_retries: 0,
            human_interventions: 0,
            orientation_capsule_reused: true,
            authorized_endpoint_reached_with_current_proof: true,
            attribution: proven_summary,
        },
    ];

    let report = compare_compaction_arms(&runs);
    assert!(report.complete_four_arm_coverage);
    assert!(report.missing_arms.is_empty());
    assert!(report.any_unknown_model_tokens);
    assert!(report.all_arms_reached_authorized_endpoint_with_current_proof);
    assert_eq!(report.rows.len(), 4);

    // Verify exact JSON serialization preserves "unknown" (never imputed as 0).
    let serialized = serde_json::to_value(&report).expect("serialize compaction report");
    let new_arm_row = serialized["rows"]
        .as_array()
        .expect("rows array")
        .iter()
        .find(|row| row["arm"] == "new_harness_after_summary")
        .expect("new_harness_after_summary row");
    assert_eq!(new_arm_row["model_input_tokens"], "unknown");
    assert_eq!(new_arm_row["model_output_tokens"], "unknown");
    assert_eq!(new_arm_row["total_model_tokens"], "unknown");
    assert_eq!(new_arm_row["repeated_unchanged_reads"], 4);
    assert_eq!(new_arm_row["repeated_reads_delta_vs_baseline"], 4);

    let baseline_row = serialized["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["arm"] == "normal_first_use")
        .expect("normal_first_use row");
    assert_eq!(baseline_row["total_model_tokens"], 16_300);
    assert_eq!(baseline_row["repeated_reads_delta_vs_baseline"], 0);

    // Negative control: an arm that fails to reach the authorized endpoint with current proof
    // must flip `all_arms_reached_authorized_endpoint_with_current_proof` to false.
    let mut incomplete_runs = runs;
    incomplete_runs[1].authorized_endpoint_reached_with_current_proof = false;
    let incomplete_report = compare_compaction_arms(&incomplete_runs);
    assert!(!incomplete_report.all_arms_reached_authorized_endpoint_with_current_proof);
}
