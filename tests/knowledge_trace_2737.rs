//! Exact reverse attribution through the real CLI, legacy SQLite, project `.decapod/memoria/`,
//! and local `<repo>.decapod` sidecar (without legacy SQLite) (`DecapodLabs/decapod#2737`).

use decapod::core::decide_compat as decide;
use decapod::core::observability_projections::snapshot::compute_repo_id;
use decapod::core::observability_projections::source_provenance::knowledge_trace::{
    ItemFeedbackPolarity, ItemStageObservation, KnowledgeStage, OUTCOME_ATTRIBUTION_SCHEMA_VERSION,
    analyze_trace_for_review, record_item_application, record_item_stage_observation,
};
use decapod::core::sidecar_state::SidecarStateRepo;
use decapod::core::state_backend::{
    AdvisoryKnowledgeInput, AdvisoryKnowledgeMetadata, FrontierTask, FrontierTodoStore,
};
use decapod::core::store::{Store, StoreKind};
use decapod::core::{db, events, schemas, storage_scope, todo};
use decapod::plugins::memoria_bridge::*;
use serde_json::Value;
use std::{fs, path::Path, process::Command};
use tempfile::TempDir;

fn git(root: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{:?}", out.stderr);
    String::from_utf8(out.stdout).unwrap().trim().into()
}

fn repo() -> TempDir {
    let dir = TempDir::new().unwrap();
    git(dir.path(), &["init", "-q"]);
    git(
        dir.path(),
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-qm",
            "base",
            "--allow-empty",
        ],
    );
    dir
}

fn trace(root: &Path, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .current_dir(root)
        .args([
            "data",
            "knowledge",
            "trace",
            "--scope",
            "repo",
            "--format",
            "json",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).unwrap();
    for forbidden in [
        "sensitive title",
        "sensitive note",
        "sensitive content",
        "file:///home/",
        "idempotency_key",
    ] {
        assert!(!text.contains(forbidden), "disclosed {forbidden}");
    }
    serde_json::from_str(&text).unwrap()
}

const REV1: &[&str] = &["--item-id", "retry", "--item-revision", "r1"];
const NOW: &str = "2026-12-21T08:00:00Z";

#[test]
fn absent_or_unsupported_stores_are_never_initialized() {
    let dir = repo();
    let root = dir.path();
    let state = root.join(".decapod");
    assert_eq!(trace(root, REV1)["status"], "unavailable");
    assert!(!state.exists());
    fs::create_dir(&state).unwrap();
    assert_eq!(trace(root, REV1)["status"], "unavailable");
    assert_eq!(fs::read_dir(&state).unwrap().count(), 0);

    // Local sidecar configured without initialized `<repo>.decapod` returns `unavailable`
    // and NEVER creates `<repo>.decapod` or `.decapod/data/`.
    fs::write(state.join("config.toml"), "[repo]\nbackend = \"local\"\n").unwrap();
    assert_eq!(trace(root, REV1)["status"], "unavailable");
    assert_eq!(fs::read_dir(&state).unwrap().count(), 1);
    assert!(
        !root
            .parent()
            .unwrap()
            .join(format!(
                "{}.decapod",
                root.file_name().unwrap().to_string_lossy()
            ))
            .exists()
    );

    // Cloud/Darkmatter returns `unsupported` with zero local fallback or directory creation.
    fs::write(
        state.join("config.toml"),
        "[repo]\nbackend = \"darkmatter\"\n",
    )
    .unwrap();
    assert_eq!(trace(root, REV1)["status"], "unsupported");
    assert_eq!(fs::read_dir(&state).unwrap().count(), 1);
}

fn initialize(root: &Path, project: bool) -> (Store, RepoMemoriaStore) {
    let data = root.join(".decapod/data");
    fs::create_dir_all(&data).unwrap();
    db::initialize_knowledge_db(&data).unwrap();
    todo::initialize_todo_db(&data).unwrap();
    decapod::plugins::federation::initialize_federation_db(&data).unwrap();
    let store = Store {
        kind: StoreKind::Repo,
        root: data.clone(),
    };
    {
        let conn = db::Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS decisions (
                id TEXT PRIMARY KEY, session_id TEXT, question_id TEXT, tree_id TEXT,
                question_text TEXT, chosen_value TEXT, chosen_label TEXT, rationale TEXT,
                user_note TEXT, federation_node_id TEXT, created_at TEXT, actor TEXT
            );",
        )
        .unwrap();
        storage_scope::ensure(&conn, &data).unwrap();
        events::ensure_tables(&conn).unwrap();
        conn.execute(
            "INSERT INTO agents(agent_id, trust_level, trust_granted_by, status, updated_at)
             VALUES('engineer', 'verified', 'operator', 'active', ?1)",
            [NOW],
        )
        .unwrap();
        for id in ["task-1", "task-2"] {
            conn.execute(
                "INSERT INTO tasks(id, hash, title, created_at, updated_at, dir_path, scope, revision)
                 VALUES(?1, ?1, ?1, ?2, ?2, '.', 'repo', 3)",
                [id, NOW],
            )
            .unwrap();
        }
    }
    let mem = RepoMemoriaStore::open_project(root).unwrap();
    if project {
        activate_fresh_repo_memoria(&mem, false).unwrap();
    }
    add_legacy_entry(
        &store,
        "retry",
        "sensitive title",
        "sensitive content",
        "cmd:fixture",
        "repo",
        None,
        decapod::plugins::knowledge::KnowledgeConflictPolicy::Reject,
    )
    .unwrap();
    (store, mem)
}

fn record_legacy_adopted_decision(
    store: &Store,
    session_id: &str,
    actor: &str,
    account: &decide::AdoptedDecisionAccount,
) -> String {
    let encoded_rationale = decide::validate_adopted_decision_account(account).unwrap();
    let record_id = format!("DD_{}", decapod::core::ulid::new_ulid());
    let conn = db::Connection::open(store.root.join(schemas::LOCAL_DB_NAME)).unwrap();
    conn.execute(
        "INSERT INTO decisions(id, session_id, question_id, tree_id, question_text, chosen_value, chosen_label, rationale, user_note, federation_node_id, created_at, actor)
         VALUES(?1, ?2, ?3, 'adopted', ?4, ?5, ?5, ?6, '', NULL, ?7, ?8)",
        db::params![
            &record_id,
            session_id,
            &account.decision_id,
            &account.criterion_summary,
            &account.decision_version,
            &encoded_rationale,
            NOW,
            actor,
        ],
    )
    .unwrap();
    record_id
}

fn record_legacy_decision_check_observation(
    store: &Store,
    observation: &decide::DecisionCheckObservationEvent,
    actor: &str,
) {
    let mut payload = serde_json::to_value(observation).unwrap();
    let obj = payload.as_object_mut().unwrap();
    obj.insert(
        "event_id".into(),
        serde_json::json!(format!("ev_dco_{}", decapod::core::ulid::new_ulid())),
    );
    obj.insert("ts".into(), serde_json::json!(observation.observed_at));
    obj.insert(
        "event_type".into(),
        serde_json::json!("decision.check.observed"),
    );
    obj.insert("actor".into(), serde_json::json!(actor));
    events::append(&store.root, events::VERIFICATION, &payload).unwrap();
}

fn adopt(root: &Path, store: &Store, rev: Option<&str>) -> String {
    let subject = if rev.is_some() {
        "retry.policy"
    } else {
        "retry.legacy"
    };
    let repo_id = compute_repo_id(root);
    let decision_digest =
        decide::compute_adopted_decision_digest(&repo_id, subject, "D1", "repo", "bound retries");
    let account = decide::AdoptedDecisionAccount {
        schema_version: decide::ADOPTED_DECISION_SCHEMA_VERSION.into(),
        repo_id,
        decision_id: subject.into(),
        decision_version: "D1".into(),
        decision_digest,
        scope: "repo".into(),
        status: decide::AdoptedDecisionStatus::Active,
        effective_at: NOW.into(),
        expiry: None,
        supersedes_decision_id: None,
        supersedes_version: None,
        issuer_principal: "maintainer".into(),
        authority_domain: "repository_policy".into(),
        criterion_summary: "bound retries".into(),
        visibility_policy: Default::default(),
        governance_revision: None,
        governance_meta: None,
        advisory_source: Some(decide::AdvisorySourceRef {
            source_namespace: "knowledge".into(),
            stable_id: "retry".into(),
            observation_granularity: "item".into(),
            observed_version_or_digest: rev.map(str::to_string),
            observed_digest: "digest".into(),
            scope: "repo".into(),
            observed_at: NOW.into(),
            authority_class: "advisory".into(),
            partial_observation: false,
            version_missing: rev.is_none(),
            title: None,
        }),
    };
    record_legacy_adopted_decision(store, "DS_FIXTURE", "engineer", &account)
}

fn observation(task: &str, stage: KnowledgeStage) -> ItemStageObservation {
    ItemStageObservation {
        schema_version: OUTCOME_ATTRIBUTION_SCHEMA_VERSION.into(),
        idempotency_key: format!("{task}-{stage:?}"),
        item_id: "retry".into(),
        item_revision: "r1".into(),
        task_id: task.into(),
        eligible_scope: "repo".into(),
        stage,
        polarity: ItemFeedbackPolarity::Positive,
        evidence_refs: vec!["proof_retry".into(), "file:///home/sensitive".into()],
        note: Some("sensitive note".into()),
        ts: NOW.into(),
        presentation_id: None,
    }
}

#[test]
fn exact_use_remains_historical_on_legacy_sqlite_route() {
    run_exact_use_route_fixture(false);
}

#[test]
fn exact_use_remains_historical_on_project_memoria_route() {
    run_exact_use_route_fixture(true);
}

fn run_exact_use_route_fixture(project: bool) {
    {
        let dir = repo();
        let root = dir.path();
        let (store, mem) = initialize(root, project);
        let candidate = git(root, &["rev-parse", "HEAD"]);
        let decision = adopt(root, &store, Some("r1"));
        let legacy = adopt(root, &store, None);
        for task in ["task-1", "task-2"] {
            let retrieved = observation(task, KnowledgeStage::Retrieved);
            record_item_stage_observation(root, &store, &retrieved).unwrap();
            assert!(
                record_item_application(root, &store, &retrieved, &decision, &candidate).is_err()
            );
        }
        let obs = observation("task-1", KnowledgeStage::Applied);
        let mut wrong = obs.clone();
        wrong.item_revision = "r2".into();
        assert!(record_item_application(root, &store, &wrong, &decision, &candidate).is_err());
        assert!(record_item_application(root, &store, &obs, &legacy, &candidate).is_err());
        for _ in 0..2 {
            record_item_application(root, &store, &obs, &decision, &candidate).unwrap();
        }
        record_item_stage_observation(
            root,
            &store,
            &observation("task-2", KnowledgeStage::Applied),
        )
        .unwrap();
        record_item_stage_observation(
            root,
            &store,
            &observation("task-2", KnowledgeStage::Evaluated),
        )
        .unwrap();
        let unversioned = trace(root, &["--decision-record-id", &legacy]);
        assert!(unversioned["decision_source"]["item_revision"].is_null());
        assert_eq!(unversioned["decision_source"]["item_id"], "retry");
        assert_eq!(unversioned["rows"], serde_json::json!([]));
        let page = trace(root, &[REV1, &["--limit", "1"]].concat());
        let cursor = page["next_cursor"].as_str().expect("cursor");
        let next = trace(root, &[REV1, &["--cursor", cursor]].concat());
        assert_eq!(page["snapshot"], next["snapshot"]);
        assert_eq!(next["rows"].as_array().unwrap().len(), 4);
        let by_decision = trace(root, &["--decision-record-id", &decision]);
        assert_eq!(by_decision["rows"].as_array().unwrap().len(), 1);
        let row = &by_decision["rows"][0];
        assert_eq!(row["task_id"], "task-1");
        assert_eq!(row["presentation"], "unknown");
        assert_eq!(row["application"]["candidate"], candidate);
        assert_eq!(row["application"]["task_revision"], 3);
        assert_eq!(row["independent_checks"], serde_json::json!([]));
        assert_eq!(row["evidence_refs"], serde_json::json!(["proof_retry"]));

        let conn = db::Connection::open(store.root.join(schemas::LOCAL_DB_NAME)).unwrap();
        conn.execute("UPDATE tasks SET revision=4 WHERE id='task-1'", [])
            .unwrap();
        if project {
            let mut rec = mem.materialize_state().unwrap().entries["retry"].clone();
            rec.content = "revision two".into();
            mem.write_entry_authoritative(rec, None).unwrap();
        } else {
            conn.execute(
                "UPDATE knowledge SET content='revision two' WHERE id='retry'",
                [],
            )
            .unwrap();
        }
        drop(conn);
        let mut revised = observation("task-1", KnowledgeStage::Retrieved);
        revised.item_revision = "r2".into();
        revised.idempotency_key = "r2-retrieval".into();
        record_item_stage_observation(root, &store, &revised).unwrap();
        assert_eq!(
            trace(root, &[REV1, &["--cursor", cursor]].concat())["status"],
            "stale_cursor"
        );
        let after_correction = trace(root, &[REV1, &["--limit", "1"]].concat());
        let cursor = after_correction["next_cursor"].as_str().unwrap();
        let current = trace(root, &["--item-id", "retry", "--item-revision", "r2"]);
        assert_eq!(current["rows"].as_array().unwrap().len(), 1);
        assert!(current["rows"][0]["application"].is_null());
        assert_eq!(
            trace(
                root,
                &[REV1, &["--cursor", cursor, "--repo-id", "repo_wrong"]].concat()
            )["status"],
            "scope_denied"
        );
        let rows = trace(root, REV1)["rows"].as_array().unwrap().clone();
        let applications: Vec<_> = rows
            .iter()
            .filter(|r| !r["application"].is_null())
            .collect();
        assert_eq!(applications, vec![row]);
        let receipt = row["application"]["receipt_id"].as_str().unwrap();
        let check = decide::DecisionCheckObservationEvent {
            observation_id: "check_observation".into(),
            check_id: "retry-check".into(),
            proof_id: "proof_retry".into(),
            obligation_id: "obligation".into(),
            decision_record_id: decision.clone(),
            decision_id: "retry.policy".into(),
            decision_version: "D1".into(),
            decision_digest: row["application"]["decision_digest"]
                .as_str()
                .unwrap()
                .into(),
            scope: "repo".into(),
            candidate_commit: candidate.clone(),
            candidate_tree: git(root, &["rev-parse", "HEAD^{tree}"]),
            governance_revision: None,
            passed: false,
            mismatch_details: vec!["sensitive note".into()],
            observation_digest: "digest".into(),
            verdict_hash: "verdict".into(),
            evidence_ref: receipt.into(),
            observed_at: NOW.into(),
        };
        record_legacy_decision_check_observation(&store, &check, "checker");
        assert_eq!(
            trace(root, &[REV1, &["--cursor", cursor]].concat())["status"],
            "stale_cursor"
        );
        let checked = trace(root, &["--decision-record-id", &decision]);
        assert_eq!(checked["rows"][0]["independent_checks"][0]["passed"], false);

        if project {
            mem.revoke_entry_authoritative("retry", "maintainer", "withdrawn", NOW)
                .unwrap();
        } else {
            let conn = db::Connection::open(store.root.join(schemas::LOCAL_DB_NAME)).unwrap();
            conn.execute("UPDATE knowledge SET tags='private' WHERE id='retry'", [])
                .unwrap();
        }
        for args in [
            REV1.to_vec(),
            vec!["--decision-record-id", &decision],
            [REV1, &["--cursor", cursor]].concat(),
        ] {
            let blocked = trace(root, &args);
            assert_eq!(blocked["status"], "unavailable");
            assert!(blocked.get("decision_source").is_none());
            assert_eq!(blocked["rows"], serde_json::json!([]));
        }
    }
}

#[test]
fn presentation_separation_plugin_analyzer_and_support_loss_lifecycle_2737_2788() {
    let dir = repo();
    let root = dir.path();
    let (store, mem) = initialize(root, true);
    let candidate = git(root, &["rev-parse", "HEAD"]);
    let decision = adopt(root, &store, Some("r1"));

    // 1. Separate advice revision from rendering presentation (#2788):
    //    task-1 retrieves `retry@r1` via "compact_card" (no application);
    //    task-2 applies `retry@r1` via "expanded_markdown" to `decision`.
    let mut t1_ret = observation("task-1", KnowledgeStage::Retrieved);
    t1_ret.idempotency_key = "pres-t1-ret".into();
    t1_ret.presentation_id = Some("compact_card".into());
    record_item_stage_observation(root, &store, &t1_ret).unwrap();

    // Unrelated check passing for task-1 does NOT corroborate `retry@r1` or turn retrieval into use!
    let unrelated_check = decide::DecisionCheckObservationEvent {
        observation_id: "unrelated-t1-pass".into(),
        check_id: "unrelated-check".into(),
        proof_id: "proof_unrelated".into(),
        obligation_id: "obl-unrelated".into(),
        decision_record_id: decision.clone(),
        decision_id: "retry.policy".into(),
        decision_version: "D1".into(),
        decision_digest: decide::compute_adopted_decision_digest(
            &compute_repo_id(root),
            "retry.policy",
            "D1",
            "repo",
            "bound retries",
        ),
        scope: "repo".into(),
        candidate_commit: candidate.clone(),
        candidate_tree: git(root, &["rev-parse", "HEAD^{tree}"]),
        governance_revision: None,
        passed: true,
        mismatch_details: vec![],
        observation_digest: "digest-unrel".into(),
        verdict_hash: "verdict-unrel".into(),
        evidence_ref: "receipt-unrelated-task-1".into(),
        observed_at: NOW.into(),
    };
    record_legacy_decision_check_observation(&store, &unrelated_check, "checker");

    let mut t2_app = observation("task-2", KnowledgeStage::Applied);
    t2_app.idempotency_key = "pres-t2-app".into();
    t2_app.presentation_id = Some("expanded_markdown".into());
    record_item_application(root, &store, &t2_app, &decision, &candidate).unwrap();

    let mut t2_unknown_pres = observation("task-2", KnowledgeStage::Retrieved);
    t2_unknown_pres.idempotency_key = "pres-t2-unknown".into();
    t2_unknown_pres.presentation_id = None;
    record_item_stage_observation(root, &store, &t2_unknown_pres).unwrap();

    let report = trace(root, REV1);
    let rows = report["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    let apps: Vec<_> = rows
        .iter()
        .filter(|r| !r["application"].is_null())
        .collect();
    assert_eq!(
        apps.len(),
        1,
        "must identify strictly ONE application to r1"
    );
    assert_eq!(apps[0]["task_id"], "task-2");
    assert_eq!(apps[0]["presentation"], "expanded_markdown");
    assert_eq!(apps[0]["independent_checks"], serde_json::json!([]));
    assert!(rows.iter().any(|r| r["task_id"] == "task-1"
        && r["presentation"] == "compact_card"
        && r["application"].is_null()));
    assert!(rows.iter().any(|r| r["task_id"] == "task-2"
        && r["presentation"] == "unknown"
        && r["application"].is_null()));

    // 2. Compiled plugin analyzer consumes bounded trace read-only (#2737, #2765).
    let analysis = analyze_trace_for_review(&report);
    assert_eq!(
        analysis["schema_version"],
        "decapod.knowledge-trace-review.v1"
    );
    assert_eq!(analysis["read_only"], true);
    assert_eq!(analysis["retrieved_only_skipped"], 2);
    let suggestions = analysis["review_suggestions"].as_array().unwrap();
    assert_eq!(suggestions.len(), 1);
    assert_eq!(suggestions[0]["task_id"], "task-2");
    assert_eq!(suggestions[0]["independent_checks_missing"], true);
    assert_eq!(suggestions[0]["versioned_evidence_ref"]["item_id"], "retry");
    assert_eq!(
        suggestions[0]["versioned_evidence_ref"]["item_revision"],
        "r1"
    );
    assert_eq!(
        suggestions[0]["versioned_evidence_ref"]["decision_record_id"],
        decision
    );

    // 3. Two-hop summary + independently supported alternative + withheld intermediate (#2737).
    let make_mem_rec =
        |id: &str, status: &str, deps: Vec<&str>, restricted: bool, supersedes: Option<&str>| {
            MemoriaKnowledgeRecord {
                id: id.into(),
                title: id.into(),
                content: format!("content {id}"),
                provenance: "cmd:fixture".into(),
                claim_id: None,
                tags: String::new(),
                created_at: NOW.into(),
                updated_at: Some(NOW.into()),
                dir_path: ".".into(),
                scope: "repo".into(),
                status: status.into(),
                merge_key: id.into(),
                supersedes_id: supersedes.map(str::to_string),
                ttl_policy: "persistent".into(),
                expires_ts: None,
                post_cutover_write: true,
                restricted,
                semantic: Some(KnowledgeSemanticMeta {
                    depends_on_ids: deps.into_iter().map(str::to_string).collect(),
                    revision_id: Some("r1".into()),
                    ..Default::default()
                }),
            }
        };
    mem.write_entry_authoritative(
        make_mem_rec("alt_ground", "active", vec![], false, None),
        None,
    )
    .unwrap();
    mem.write_entry_authoritative(
        make_mem_rec("hop1_sole", "active", vec!["retry"], false, None),
        None,
    )
    .unwrap();
    mem.write_entry_authoritative(
        make_mem_rec("hop2_summary", "active", vec!["hop1_sole"], false, None),
        None,
    )
    .unwrap();
    mem.write_entry_authoritative(
        make_mem_rec(
            "hop1_indep",
            "active",
            vec!["retry", "alt_ground"],
            false,
            None,
        ),
        None,
    )
    .unwrap();
    mem.write_entry_authoritative(
        make_mem_rec("withheld_mid", "active", vec!["retry"], true, None),
        None,
    )
    .unwrap();
    mem.write_entry_authoritative(
        make_mem_rec(
            "downstream_of_withheld",
            "active",
            vec!["withheld_mid"],
            false,
            None,
        ),
        None,
    )
    .unwrap();

    // 4. Support-loss lifecycle: archived -> suppressed -> restored -> corrected -> withdrawn.
    let mut rec = mem.materialize_state().unwrap().entries["retry"].clone();
    rec.status = "archived".into();
    mem.write_entry_authoritative(rec.clone(), None).unwrap();
    let archived_rep = trace(root, REV1);
    assert_eq!(archived_rep["support_state"], "archived");
    assert_eq!(archived_rep["withheld_intermediate_detected"], true);
    assert_eq!(archived_rep["coverage_incomplete"], true);
    let derived = archived_rep["derived_dependents"].as_array().unwrap();
    assert!(
        derived
            .iter()
            .any(|d| d["item_id"] == "hop2_summary" && d["hop"] == 2 && d["sole_ground"] == true)
    );
    assert!(
        derived
            .iter()
            .any(|d| d["item_id"] == "hop1_indep" && d["independently_supported"] == true)
    );

    rec.status = "suppressed".into();
    mem.write_entry_authoritative(rec.clone(), None).unwrap();
    assert_eq!(trace(root, REV1)["support_state"], "suppressed");

    rec.status = "active".into();
    mem.write_entry_authoritative(rec.clone(), None).unwrap();
    assert_eq!(trace(root, REV1)["support_state"], "active");

    // Visible correction entry (`retry_v2` superseding `retry`): `correction_paths` populated,
    // and `retry_v2` inherits ZERO applications from `retry@r1`!
    let mut corr = make_mem_rec("retry_v2", "active", vec![], false, Some("retry"));
    corr.semantic.as_mut().unwrap().revision_id = Some("r2".into());
    mem.write_entry_authoritative(corr, None).unwrap();
    let with_corr = trace(root, REV1);
    assert!(
        with_corr["correction_paths"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["direction"] == "superseded_by" && c["target_item_id"] == "retry_v2")
    );
    let corr_trace = trace(root, &["--item-id", "retry_v2", "--item-revision", "r2"]);
    assert_eq!(corr_trace["rows"], serde_json::json!([]));
}

#[test]
fn local_sidecar_route_traces_exact_advice_without_legacy_sqlite_db_2737() {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("sidecar-proj");
    let state_dir = dir.path().join("sidecar-proj.decapod");
    fs::create_dir_all(root.join(".decapod")).unwrap();
    git(&root, &["init", "-q"]);
    git(
        &root,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-qm",
            "base",
            "--allow-empty",
        ],
    );
    fs::write(
        root.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n\n[repo]\nbackend = \"local\"\n\n[state]\nbackend = \"sidecar\"\nsuffix = \".decapod\"\n",
    )
    .unwrap();
    let candidate = git(&root, &["rev-parse", "HEAD"]);
    let candidate_tree = git(&root, &["rev-parse", "HEAD^{tree}"]);
    let repo_id = compute_repo_id(&root);

    let sidecar = SidecarStateRepo::init_or_open(&state_dir, "sidecar-proj", true)
        .unwrap()
        .local_only();
    // Seed advisory knowledge entry, active task, adopted decision, and stage observations
    // strictly inside `<repo>.decapod` with ZERO `.decapod/data/decapod.db`!
    sidecar
        .capture_advisory_with_metadata(
            &AdvisoryKnowledgeInput {
                writer_id: "engineer".into(),
                title: "sensitive title".into(),
                body: "sensitive content".into(),
                source: "cmd:fixture".into(),
                tags: vec![],
                edges: vec![],
                event_time_secs: 1_798_400_000,
            },
            &AdvisoryKnowledgeMetadata {
                id: Some("retry".into()),
                scope: "repo".into(),
                status: "active".into(),
                ..Default::default()
            },
            false,
        )
        .unwrap();
    sidecar
        .add_task(FrontierTask {
            id: "task-1".into(),
            hash: "task-1".into(),
            title: "Apply retry advice".into(),
            description: String::new(),
            status: "open".into(),
            priority: "high".into(),
            category: "arch".into(),
            component: "core".into(),
            scope: "repo".into(),
            dir_path: ".".into(),
            owner: "engineer".into(),
            r#ref: String::new(),
            parent_task_id: None,
            due: None,
            one_shot: 0,
            tags: vec![],
            depends_on: vec![],
            blocks: vec![],
            assigned_to: None,
            lease_generation: 0,
            lease_expires_at: None,
            lease_authority: None,
            resource_locks: vec![],
            revision: 3,
            intent_anchor: "intent:task-1".into(),
            created_at: 1_798_400_000,
            updated_at: 1_798_400_000,
            completed_at: None,
        })
        .unwrap();

    let d1_digest = decide::compute_adopted_decision_digest(
        &repo_id,
        "retry.policy",
        "D1",
        "repo",
        "bound retries",
    );
    let d1_rec = decide::record_adopted_decision_sidecar(
        &sidecar,
        "sess-sidecar-1",
        "engineer",
        &decide::AdoptedDecisionAccount {
            schema_version: decide::ADOPTED_DECISION_SCHEMA_VERSION.into(),
            repo_id: repo_id.clone(),
            decision_id: "retry.policy".into(),
            decision_version: "D1".into(),
            decision_digest: d1_digest.clone(),
            scope: "repo".into(),
            status: decide::AdoptedDecisionStatus::Active,
            effective_at: NOW.into(),
            expiry: None,
            supersedes_decision_id: None,
            supersedes_version: None,
            issuer_principal: "maintainer".into(),
            authority_domain: "repository_policy".into(),
            criterion_summary: "bound retries".into(),
            visibility_policy: Default::default(),
            governance_revision: None,
            governance_meta: None,
            advisory_source: Some(decide::AdvisorySourceRef {
                source_namespace: "knowledge".into(),
                stable_id: "retry".into(),
                observation_granularity: "item".into(),
                observed_version_or_digest: Some("r1".into()),
                observed_digest: "digest".into(),
                scope: "repo".into(),
                observed_at: NOW.into(),
                authority_class: "advisory".into(),
                partial_observation: false,
                version_missing: false,
                title: None,
            }),
        },
    )
    .unwrap();

    let dummy_store = Store {
        kind: StoreKind::Repo,
        root: root.join(".decapod/data"),
    };
    let mut app_obs = observation("task-1", KnowledgeStage::Applied);
    app_obs.presentation_id = Some("sidecar_cli_view".into());
    record_item_application(&root, &dummy_store, &app_obs, &d1_rec.record_id, &candidate).unwrap();

    let receipt_id = trace(&root, &["--decision-record-id", &d1_rec.record_id])["rows"][0]
        ["application"]["receipt_id"]
        .as_str()
        .unwrap()
        .to_string();
    decide::record_decision_check_observation_sidecar(
        &sidecar,
        &decide::DecisionCheckObservationEvent {
            observation_id: "sidecar-chk-1".into(),
            check_id: "retry-check".into(),
            proof_id: "proof_retry".into(),
            obligation_id: "obl-1".into(),
            decision_record_id: d1_rec.record_id.clone(),
            decision_id: "retry.policy".into(),
            decision_version: "D1".into(),
            decision_digest: d1_digest,
            scope: "repo".into(),
            candidate_commit: candidate.clone(),
            candidate_tree,
            governance_revision: None,
            passed: true,
            mismatch_details: vec![],
            observation_digest: "obs-dig".into(),
            verdict_hash: "ver-dig".into(),
            evidence_ref: receipt_id,
            observed_at: NOW.into(),
        },
        "checker",
    )
    .unwrap();

    let traced = trace(&root, REV1);
    assert_eq!(traced["storage_route"], "local_sidecar");
    assert_eq!(traced["rows"].as_array().unwrap().len(), 1);
    assert_eq!(traced["rows"][0]["task_id"], "task-1");
    assert_eq!(traced["rows"][0]["presentation"], "sidecar_cli_view");
    assert_eq!(traced["rows"][0]["independent_checks"][0]["passed"], true);
    assert!(
        !root.join(".decapod/data/decapod.db").exists(),
        "local sidecar trace must operate with ZERO legacy decapod.db creation"
    );
}

#[test]
fn an_unavailable_memoria_reader_must_not_fall_back_to_legacy_data() {
    let dir = repo();
    let root = dir.path();
    let (store, mem) = initialize(root, false);
    record_item_stage_observation(
        root,
        &store,
        &observation("task-1", KnowledgeStage::Retrieved),
    )
    .unwrap();
    assert_eq!(trace(root, REV1)["rows"].as_array().unwrap().len(), 1);
    fs::write(mem.state_path(), "invalid").unwrap();
    assert_eq!(trace(root, REV1)["status"], "unavailable");
    assert_eq!(fs::read_to_string(mem.state_path()).unwrap(), "invalid");
    fs::rename(mem.state_path(), mem.dir.join("prior-manifest")).unwrap();
    assert_eq!(trace(root, REV1)["status"], "unavailable");
    assert!(!mem.state_path().exists());
    fs::write(
        root.join(".decapod/config.toml"),
        "[repo]\nbackend = \"local\"\n[state]\nbackend = \"sidecar\"\n",
    )
    .unwrap();
    assert_eq!(trace(root, REV1)["status"], "unavailable");
}
