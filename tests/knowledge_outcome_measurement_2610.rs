//! Executable versioned outcome measurement and matched isolated trial tests
//! for `DecapodLabs/decapod#2610`, exercising `#2608` before and after migration.

use decapod::core::db;
use decapod::core::store::{Store, StoreKind};
use decapod::plugins::knowledge::{self, AddKnowledgeParams, KnowledgeConflictPolicy};
use decapod::plugins::knowledge_outcome::{
    self, BackendUnderTest, KnowledgeStage, MatchedTrialEnvironment, MatchedTrialRun,
    OUTCOME_SCHEMA_VERSION, OutcomeMetrics, OutcomeObservation, OutcomeObservationStore, TrialArm,
};
use decapod::plugins::memoria_bridge::{self, MemoriaRepoStore};
use std::fs;
use tempfile::TempDir;

fn base_observation(
    idempotency_key: &str,
    backend: BackendUnderTest,
    arm: Option<TrialArm>,
    stage: KnowledgeStage,
) -> OutcomeObservation {
    OutcomeObservation {
        schema_version: OUTCOME_SCHEMA_VERSION.to_string(),
        observation_id: String::new(),
        idempotency_key: idempotency_key.to_string(),
        revision: "commit:deadbeef".to_string(),
        task_id: "task-2610".to_string(),
        scope: "src/decapod/plugins".to_string(),
        agent_id: "agent-eval-1".to_string(),
        harness: "decapod-trial-harness-v1".to_string(),
        backend,
        arm,
        knowledge_ids: vec!["K_RULE_1".to_string()],
        stage,
        evidence_refs: vec!["check:cargo-test".to_string()],
        independent_check_passed: Some(true),
        self_reported_only: false,
        abstained: false,
        failure_reason: None,
        metrics: OutcomeMetrics {
            interventions: 0,
            recurrences: 0,
            correctness: Some(true),
            regressions: 0,
            convergence_steps: 2,
            latency_ms: 45,
            trimmed_bytes: 1200,
            actual_tokens_used: Some(3200),
            measured_token_savings: Some(800),
            estimated_token_savings: Some(950),
        },
        utility_changes_authority: false,
        recorded_at: "1797814500Z".to_string(),
    }
}

#[test]
fn stages_retry_dedup_no_self_report_credit_and_authority_separation() {
    let dir = TempDir::new().unwrap();
    let obs_store = OutcomeObservationStore::open(dir.path());

    // Retrieval alone never earns success credit
    let retrieved = base_observation(
        "key-retrieved-1",
        BackendUnderTest::LegacySqlite,
        None,
        KnowledgeStage::Retrieved,
    );
    assert!(!retrieved.credits_success());

    // Self-reported-only Verified never earns success credit
    let mut self_rep = base_observation(
        "key-self-rep-1",
        BackendUnderTest::LegacySqlite,
        None,
        KnowledgeStage::Verified,
    );
    self_rep.self_reported_only = true;
    assert!(!self_rep.credits_success());

    // Evaluated with independent check + evidence earns success credit
    let eval_ok = base_observation(
        "key-eval-1",
        BackendUnderTest::Memoria,
        Some(TrialArm::ApplicableRecall),
        KnowledgeStage::Evaluated,
    );
    assert!(eval_ok.credits_success());

    // Retry deduplication by idempotency_key
    let (saved1, dedup1) = obs_store.record(eval_ok.clone()).unwrap();
    let (saved2, dedup2) = obs_store.record(eval_ok).unwrap();
    assert!(!dedup1);
    assert!(dedup2);
    assert_eq!(saved1.observation_id, saved2.observation_id);
    assert_eq!(obs_store.load_all().unwrap().len(), 1);

    // Unknown stage and abstentions are permitted and tracked in denominators
    let mut unknown_abs = base_observation(
        "key-unknown-1",
        BackendUnderTest::Memoria,
        None,
        KnowledgeStage::Unknown,
    );
    unknown_abs.abstained = true;
    obs_store.record(unknown_abs).unwrap();

    // Utility attempting to change authority is rejected
    let mut bad_auth = base_observation(
        "key-bad-auth",
        BackendUnderTest::Memoria,
        None,
        KnowledgeStage::Evaluated,
    );
    bad_auth.utility_changes_authority = true;
    let err = obs_store.record(bad_auth).unwrap_err().to_string();
    assert!(err.contains("UTILITY_CANNOT_CHANGE_AUTHORITY"));

    let all = obs_store.load_all().unwrap();
    let summary = knowledge_outcome::summarize_observations(&all, false);
    assert_eq!(summary.total_observations, 2);
    assert_eq!(summary.evaluated_denominator, 1);
    assert_eq!(summary.abstained_count, 1);
    assert_eq!(summary.unknown_stage_count, 1);
    assert_eq!(summary.credited_successes, 1);
    assert_eq!(summary.inference_class, "observational_correlation_only");
    assert_eq!(summary.total_trimmed_bytes, 2400);
    assert_eq!(summary.total_actual_tokens_used, 6400);
    assert_eq!(summary.total_measured_token_savings, 1600);
    assert_eq!(summary.total_estimated_token_savings, 1900);
    assert!(summary.success_rate_ci.low_sample_warning);
}

#[test]
fn matched_isolated_trials_block_live_synthetic_controls_and_compare_pre_post_2608_migration() {
    let dir = TempDir::new().unwrap();
    let data_root = dir.path().join(".decapod").join("data");
    fs::create_dir_all(&data_root).unwrap();
    fs::write(dir.path().join("README.md"), "trial fixture\n").unwrap();
    db::initialize_knowledge_db(&data_root).unwrap();
    let store = Store {
        kind: StoreKind::Repo,
        root: data_root.clone(),
    };

    knowledge::add_scoped_knowledge(
        &store,
        AddKnowledgeParams {
            id: "K_RULE_1",
            title: "Fixture invariant",
            content: "Run bounded migration check",
            provenance: "file:README.md",
            claim_id: None,
            merge_key: None,
            conflict_policy: KnowledgeConflictPolicy::Reject,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "root",
    )
    .unwrap();

    // Exercise #2608 migration so we can evaluate both pre-migration (LegacySqlite)
    // and post-migration (Memoria) backends under identical matched conditions.
    let memoria = MemoriaRepoStore::open(dir.path(), &data_root).unwrap();
    memoria_bridge::migrate_idempotent(&store, dir.path(), &memoria).unwrap();
    let diff =
        memoria_bridge::shadow_read_compare(&store, dir.path(), &memoria, &["migration"], None)
            .unwrap();
    assert!(diff.equivalent);
    memoria_bridge::cutover_to_memoria(&memoria, &diff).unwrap();

    let env = MatchedTrialEnvironment {
        starting_state_sha256: "sha256:identical-start".to_string(),
        revision: "commit:deadbeef".to_string(),
        model_id: "model-pinned-v1".to_string(),
        toolchain_version: "rustc-1.96.1".to_string(),
        token_budget: 16_000,
        is_live_work: false,
    };

    // 1. Live-work safety guard: injecting stale/conflicting synthetic control into live work fails
    let mut live_env = env.clone();
    live_env.is_live_work = true;
    let live_err = knowledge_outcome::validate_and_publish_matched_trials(
        &[MatchedTrialRun {
            trial_id: "live-bad".to_string(),
            environment: live_env,
            observation: base_observation(
                "live-bad-1",
                BackendUnderTest::Memoria,
                Some(TrialArm::StaleConflictingSyntheticControl),
                KnowledgeStage::Evaluated,
            ),
        }],
        vec!["cargo test".to_string()],
        vec!["independent:ci".to_string()],
    )
    .unwrap_err()
    .to_string();
    assert!(live_err.contains("SYNTHETIC_CONTROL_BLOCKED_IN_LIVE_WORK"));

    // 2. Constant-condition guard: mismatched token budget across arms fails
    let mut mismatched_env = env.clone();
    mismatched_env.token_budget = 32_000;
    let mismatch_err = knowledge_outcome::validate_and_publish_matched_trials(
        &[
            MatchedTrialRun {
                trial_id: "t1".to_string(),
                environment: env.clone(),
                observation: base_observation(
                    "k1",
                    BackendUnderTest::LegacySqlite,
                    Some(TrialArm::AgentAlone),
                    KnowledgeStage::Evaluated,
                ),
            },
            MatchedTrialRun {
                trial_id: "t2".to_string(),
                environment: mismatched_env,
                observation: base_observation(
                    "k2",
                    BackendUnderTest::Memoria,
                    Some(TrialArm::ApplicableRecall),
                    KnowledgeStage::Evaluated,
                ),
            },
        ],
        vec!["cargo test".to_string()],
        vec!["independent:ci".to_string()],
    )
    .unwrap_err()
    .to_string();
    assert!(mismatch_err.contains("MATCHED_TRIAL_CONDITION_MISMATCH"));

    // 3. Full matched isolated trial across all 5 arms + before/after #2608 migration
    let arms = [
        (TrialArm::AgentAlone, BackendUnderTest::LegacySqlite, false),
        (
            TrialArm::GovernanceWithoutRecall,
            BackendUnderTest::LegacySqlite,
            true,
        ),
        (
            TrialArm::ApplicableRecall,
            BackendUnderTest::LegacySqlite,
            true,
        ),
        (TrialArm::ApplicableRecall, BackendUnderTest::Memoria, true),
        (
            TrialArm::SelectiveWithholding,
            BackendUnderTest::Memoria,
            false,
        ),
        (
            TrialArm::StaleConflictingSyntheticControl,
            BackendUnderTest::Memoria,
            false,
        ),
    ];
    let mut runs = Vec::new();
    for (idx, (arm, backend, passed)) in arms.into_iter().enumerate() {
        let mut obs = base_observation(
            &format!("matched-{idx}"),
            backend,
            Some(arm),
            KnowledgeStage::Evaluated,
        );
        obs.independent_check_passed = Some(passed);
        obs.metrics.correctness = Some(passed);
        if !passed {
            obs.failure_reason = Some("independent check failed".to_string());
        }
        runs.push(MatchedTrialRun {
            trial_id: format!("trial-{idx}"),
            environment: env.clone(),
            observation: obs,
        });
    }

    let bundle = knowledge_outcome::validate_and_publish_matched_trials(
        &runs,
        vec!["cargo test --test knowledge_outcome_measurement_2610".to_string()],
        vec!["check:cargo-test".to_string()],
    )
    .unwrap();

    assert!(bundle.privacy_safe_verified);
    assert!(bundle.observational_vs_controlled_separated);
    assert!(!bundle.utility_changes_authority);
    assert_eq!(bundle.arm_summaries.len(), 5);
    assert!(bundle.backend_summaries.contains_key("legacysqlite"));
    assert!(bundle.backend_summaries.contains_key("memoria"));
    assert_eq!(
        bundle.arm_summaries["applicablerecall"].credited_successes,
        2
    );
    assert_eq!(
        bundle.arm_summaries["applicablerecall"].inference_class,
        "controlled_matched_trial_effect"
    );
}
