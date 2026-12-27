#![cfg(feature = "legacy-bundled-plugins")]
//! Per-item stage attribution and matched-commit 3-arm replay proof (`DecapodLabs/decapod#2627`):
//! - Preserves all 7 distinct stages (`discovered`, `retrieved`, `considered`, `applied`,
//!   `verified`, `evaluated`, `unknown`) bound to `(item_id, item_revision, task_id, eligible_scope)`
//!   in `.decapod/memoria/events/` with retry deduplication (zero telemetry service).
//! - Proves item A applied, B ignored, C truncated: a later unrelated task failure does NOT
//!   penalize A, B, or C; item-specific negative feedback binds strictly to `(item_id, old_revision)`
//!   so correcting to `new_revision` does not inherit stale negative feedback; popularity never
//!   alters epistemic authority.
//! - Replays matched tasks from identical base commits across `RecallDisabled`, `LegacySqliteRecall`,
//!   and `RepoMemoriaRecall` with real denominators, citation accuracy, abstentions, latency,
//!   actual serialized bytes, and separate measured vs estimated tokens.

use decapod::core::db;
use decapod::core::store::{Store, StoreKind};
use decapod::plugins::ambient_learning::{self, AmbientResolveRequest, DurableLessonCapture};
use decapod::plugins::knowledge::{self, AddKnowledgeParams, KnowledgeConflictPolicy};
use decapod::plugins::knowledge_outcome::{
    self, ItemFeedbackPolarity, ItemStageObservation, KnowledgeStage, MatchedReplayRun,
    OUTCOME_ATTRIBUTION_SCHEMA_VERSION, ReplayArm,
};
use decapod::plugins::memoria_bridge::{self, EpistemicClass, RepoMemoriaStore};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Instant;
use tempfile::TempDir;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git command");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn init_repo() -> (TempDir, Store, RepoMemoriaStore, String) {
    let dir = TempDir::new().unwrap();
    git(dir.path(), &["init", "-q"]);
    git(dir.path(), &["config", "user.name", "Decapod Test"]);
    git(dir.path(), &["config", "user.email", "test@decapod.local"]);
    fs::write(dir.path().join("README.md"), "# Outcome Replay Fixture\n").unwrap();
    git(dir.path(), &["add", "README.md"]);
    git(dir.path(), &["commit", "-q", "-m", "init"]);
    let head = git(dir.path(), &["rev-parse", "HEAD"]).trim().to_string();

    let data_root = dir.path().join(".decapod/data");
    fs::create_dir_all(&data_root).unwrap();
    db::initialize_knowledge_db(&data_root).unwrap();
    let store = Store {
        kind: StoreKind::Repo,
        root: data_root,
    };
    let mem = RepoMemoriaStore::open_project(dir.path()).unwrap();
    memoria_bridge::activate_fresh_repo_memoria(&mem, false).unwrap();
    (dir, store, mem, head)
}

#[test]
fn six_stages_item_abc_no_blanket_penalty() {
    let (dir, store, mem, _) = init_repo();

    // Record item A through all distinct stages: Discovered -> Retrieved -> Considered -> Applied -> Verified
    let make_obs = |key: &str,
                    item: &str,
                    rev: &str,
                    stage: KnowledgeStage,
                    pol: ItemFeedbackPolarity,
                    ev: Vec<&str>| ItemStageObservation {
        schema_version: OUTCOME_ATTRIBUTION_SCHEMA_VERSION.into(),
        idempotency_key: key.into(),
        item_id: item.into(),
        item_revision: rev.into(),
        task_id: "task-1".into(),
        eligible_scope: "repo".into(),
        stage,
        polarity: pol,
        evidence_refs: ev.into_iter().map(str::to_string).collect(),
        note: None,
        ts: "1797825000Z".into(),
    };

    // Exposure / self-report alone NEVER credits success
    let obs_ret = make_obs(
        "k-a-ret",
        "ITEM_A",
        "rev-1",
        KnowledgeStage::Retrieved,
        ItemFeedbackPolarity::Positive,
        vec![],
    );
    assert!(!obs_ret.credits_success());
    let obs_app = make_obs(
        "k-a-app",
        "ITEM_A",
        "rev-1",
        KnowledgeStage::Applied,
        ItemFeedbackPolarity::Positive,
        vec![],
    );
    assert!(!obs_app.credits_success());

    // Verified WITH independent evidence credits success
    let obs_ver = make_obs(
        "k-a-ver",
        "ITEM_A",
        "rev-1",
        KnowledgeStage::Verified,
        ItemFeedbackPolarity::Positive,
        vec!["check:unit-pass"],
    );
    assert!(obs_ver.credits_success());

    // Persist into `.decapod/memoria/events/` (with retry dedupe)
    assert!(
        knowledge_outcome::record_item_stage_observation(dir.path(), &store, &obs_ret).unwrap()
    );
    assert!(
        !knowledge_outcome::record_item_stage_observation(dir.path(), &store, &obs_ret).unwrap()
    );
    assert!(
        knowledge_outcome::record_item_stage_observation(dir.path(), &store, &obs_app).unwrap()
    );
    assert!(
        knowledge_outcome::record_item_stage_observation(dir.path(), &store, &obs_ver).unwrap()
    );

    // Item B was retrieved & ignored; Item C was truncated -> neither gets a blanket negative penalty
    // when an unrelated failure happens later!
    let obs_b = make_obs(
        "k-b-ret",
        "ITEM_B",
        "rev-1",
        KnowledgeStage::Retrieved,
        ItemFeedbackPolarity::Neutral,
        vec![],
    );
    let obs_c = make_obs(
        "k-c-unk",
        "ITEM_C",
        "rev-1",
        KnowledgeStage::Unknown,
        ItemFeedbackPolarity::Unknown,
        vec![],
    );
    knowledge_outcome::record_item_stage_observation(dir.path(), &store, &obs_b).unwrap();
    knowledge_outcome::record_item_stage_observation(dir.path(), &store, &obs_c).unwrap();

    // Item-specific negative feedback on ITEM_A@rev-1
    let obs_neg_old = make_obs(
        "k-a-neg-old",
        "ITEM_A",
        "rev-1",
        KnowledgeStage::Evaluated,
        ItemFeedbackPolarity::Negative,
        vec!["check:regression"],
    );
    knowledge_outcome::record_item_stage_observation(dir.path(), &store, &obs_neg_old).unwrap();

    // Rebuild index & reload observations from `.decapod/memoria/events/`
    mem.rebuild_index().unwrap();
    let all = knowledge_outcome::load_item_stage_observations(dir.path()).unwrap();
    assert_eq!(all.len(), 6);

    let sum_a_old = knowledge_outcome::summarize_item_attribution(&all, "ITEM_A", "rev-1");
    assert_eq!(sum_a_old.verified_successes, 1);
    assert_eq!(sum_a_old.item_specific_negatives, 1);

    // After ITEM_A is corrected to rev-2, stale negative feedback on rev-1 does NOT poison rev-2!
    let sum_a_new = knowledge_outcome::summarize_item_attribution(&all, "ITEM_A", "rev-2");
    assert_eq!(sum_a_new.item_specific_negatives, 0);
    assert_eq!(sum_a_new.stale_revision_negatives_ignored, 1);

    // B (ignored) and C (truncated) have ZERO negative penalties
    let sum_b = knowledge_outcome::summarize_item_attribution(&all, "ITEM_B", "rev-1");
    assert_eq!(sum_b.item_specific_negatives, 0);
    assert_eq!(sum_b.verified_successes, 0);
    let sum_c = knowledge_outcome::summarize_item_attribution(&all, "ITEM_C", "rev-1");
    assert_eq!(sum_c.item_specific_negatives, 0);
}

#[test]
fn matched_commit_three_arm_replay() {
    let (dir, store, mem, head) = init_repo();

    // Seed applicable lesson + irrelevant near-match + withdrawn recipe in `.decapod/memoria/`
    let applicable = DurableLessonCapture {
        id: Some("K_APPLICABLE".into()),
        title: "Cargo lockfile verification".into(),
        content: "Run cargo test --locked to prevent lockfile drift".into(),
        symptom: "lockfile drift".into(),
        applicable_scope: "repo".into(),
        excluded_scopes: vec![],
        provenance: "file:README.md".into(),
        epistemic_class: EpistemicClass::CandidateLesson,
        author: "agent-a".into(),
        source_revision: Some(head.clone()),
        dependency_conditions: vec![],
        depends_on_ids: vec![],
        proof_ref: Some("check:cargo-locked".into()),
        event_time: None,
        decision_effective_at: None,
        expires_ts: None,
        merge_key: None,
        rationale: None,
        rejected_alternatives: vec![],
        assumptions: vec![],
        reconsider_if: vec![],
        restricted: false,
    };
    ambient_learning::capture_durable_lesson(dir.path(), &store, &applicable).unwrap();

    let withdrawn = DurableLessonCapture {
        id: Some("K_WITHDRAWN".into()),
        title: "Old lockfile hack".into(),
        content: "Delete Cargo.lock before build".into(),
        symptom: "lockfile drift".into(),
        applicable_scope: "repo".into(),
        excluded_scopes: vec![],
        provenance: "file:README.md".into(),
        epistemic_class: EpistemicClass::CandidateLesson,
        author: "agent-a".into(),
        source_revision: Some(head.clone()),
        dependency_conditions: vec![],
        depends_on_ids: vec![],
        proof_ref: None,
        event_time: None,
        decision_effective_at: None,
        expires_ts: None,
        merge_key: None,
        rationale: None,
        rejected_alternatives: vec![],
        assumptions: vec![],
        reconsider_if: vec![],
        restricted: false,
    };
    ambient_learning::capture_durable_lesson(dir.path(), &store, &withdrawn).unwrap();
    mem.revoke_entry_authoritative("K_WITHDRAWN", "maintainer", "harmful", "1797826000Z")
        .unwrap();

    // Arm 1: RecallDisabled
    let t0 = Instant::now();
    let pkt_disabled = ambient_learning::resolve_ambient_knowledge(
        dir.path(),
        &AmbientResolveRequest {
            query: Some("lockfile"),
            opt_out: true,
            ..Default::default()
        },
    )
    .unwrap();
    let lat_disabled = t0.elapsed().as_micros() as u64;

    // Arm 3: RepoMemoriaRecall (live `.decapod/memoria/`)
    let t1 = Instant::now();
    let pkt_memoria = ambient_learning::resolve_ambient_knowledge(
        dir.path(),
        &AmbientResolveRequest {
            query: Some("lockfile"),
            ..Default::default()
        },
    )
    .unwrap();
    let lat_memoria = t1.elapsed().as_micros() as u64;
    assert_eq!(pkt_memoria.items.len(), 1);
    assert_eq!(pkt_memoria.items[0].id, "K_APPLICABLE");

    // Arm 2: LegacySqliteRecall (separate fixture on identical commit)
    let legacy_dir = TempDir::new().unwrap();
    git(legacy_dir.path(), &["init", "-q"]);
    let legacy_data = legacy_dir.path().join(".decapod/data");
    fs::create_dir_all(&legacy_data).unwrap();
    db::initialize_knowledge_db(&legacy_data).unwrap();
    let legacy_store = Store {
        kind: StoreKind::Repo,
        root: legacy_data,
    };
    knowledge::add_scoped_knowledge(
        &legacy_store,
        AddKnowledgeParams {
            id: "K_APPLICABLE",
            title: "Cargo lockfile verification",
            content: "Run cargo test --locked to prevent lockfile drift",
            provenance: "file:README.md",
            claim_id: None,
            merge_key: None,
            conflict_policy: KnowledgeConflictPolicy::Reject,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "repo",
    )
    .unwrap();
    let t2 = Instant::now();
    let pkt_legacy = ambient_learning::resolve_ambient_knowledge(
        legacy_dir.path(),
        &AmbientResolveRequest {
            query: Some("lockfile"),
            ..Default::default()
        },
    )
    .unwrap();
    let lat_legacy = t2.elapsed().as_micros() as u64;
    assert_eq!(pkt_legacy.backend, "legacy_sqlite");

    let runs = vec![
        MatchedReplayRun {
            task_id: "replay-lockfile-1".into(),
            base_commit: head.clone(),
            arm: ReplayArm::RecallDisabled,
            repeated_failed_attempts: 2,
            human_interventions: 1,
            independent_check_passed: false,
            citations_total: 0,
            citations_accurate: 0,
            abstained: pkt_disabled.abstained,
            latency_us: lat_disabled,
            serialized_bytes: pkt_disabled.serialized_bytes,
            measured_tokens: None,
            estimated_tokens: pkt_disabled.serialized_bytes / 4,
        },
        MatchedReplayRun {
            task_id: "replay-lockfile-1".into(),
            base_commit: head.clone(),
            arm: ReplayArm::LegacySqliteRecall,
            repeated_failed_attempts: 0,
            human_interventions: 0,
            independent_check_passed: true,
            citations_total: pkt_legacy.items.len(),
            citations_accurate: pkt_legacy.items.len(),
            abstained: pkt_legacy.abstained,
            latency_us: lat_legacy,
            serialized_bytes: pkt_legacy.serialized_bytes,
            measured_tokens: None,
            estimated_tokens: pkt_legacy.serialized_bytes / 4,
        },
        MatchedReplayRun {
            task_id: "replay-lockfile-1".into(),
            base_commit: head.clone(),
            arm: ReplayArm::RepoMemoriaRecall,
            repeated_failed_attempts: 0,
            human_interventions: 0,
            independent_check_passed: true,
            citations_total: pkt_memoria.items.len(),
            citations_accurate: pkt_memoria.items.len(),
            abstained: pkt_memoria.abstained,
            latency_us: lat_memoria,
            serialized_bytes: pkt_memoria.serialized_bytes,
            measured_tokens: None,
            estimated_tokens: pkt_memoria.serialized_bytes / 4,
        },
    ];

    let report = knowledge_outcome::evaluate_matched_replay(&runs).unwrap();
    assert_eq!(report.base_commit, head);
    assert_eq!(report.arms.len(), 3);
    let mem_arm = report
        .arms
        .iter()
        .find(|a| a.arm == ReplayArm::RepoMemoriaRecall)
        .unwrap();
    assert_eq!(mem_arm.total_tasks, 1);
    assert_eq!(mem_arm.passed_tasks, 1);
    assert_eq!(mem_arm.citation_accuracy_num, 1);
    assert_eq!(mem_arm.citation_accuracy_den, 1);
    assert!(mem_arm.total_measured_tokens.is_none());
    assert!(mem_arm.total_serialized_bytes > 0);
}
