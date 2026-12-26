use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

fn run_decapod(dir: &Path, args: &[&str], envs: &[(&str, &str)]) -> std::process::Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_decapod"));
    cmd.current_dir(dir).args(args);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.output().expect("run decapod")
}

fn setup_repo() -> (TempDir, PathBuf, String) {
    let tmp = TempDir::new().expect("tmpdir");
    let dir = tmp.path().to_path_buf();

    let git_init = Command::new("git")
        .current_dir(&dir)
        .args(["init", "-b", "master"])
        .output()
        .expect("git init");
    assert!(git_init.status.success(), "git init failed");

    let init = run_decapod(&dir, &["init", "--force"], &[]);
    assert!(
        init.status.success(),
        "decapod init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    let acquire = run_decapod(
        &dir,
        &["session", "acquire"],
        &[("DECAPOD_AGENT_ID", "unknown")],
    );
    assert!(
        acquire.status.success(),
        "session acquire failed: {}",
        String::from_utf8_lossy(&acquire.stderr)
    );
    let password = String::from_utf8_lossy(&acquire.stdout)
        .lines()
        .find_map(|line| {
            line.strip_prefix("Password: ")
                .map(|s| s.trim().to_string())
        })
        .expect("password in session acquire output");

    (tmp, dir, password)
}

#[test]
fn knowledge_promote_writes_append_only_database_event() {
    let (_tmp, dir, password) = setup_repo();

    let out = run_decapod(
        &dir,
        &[
            "data",
            "knowledge",
            "promote",
            "--source-entry-id",
            "K_001",
            "--evidence-ref",
            "commit:abc123",
            "--evidence-ref",
            "file:docs/spec.md#L10",
            "--approved-by",
            "human/reviewer-1",
            "--reason",
            "convert episodic finding into procedural norm",
        ],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        out.status.success(),
        "knowledge promote failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let payload: Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(payload["source_entry_id"], "K_001");
    assert_eq!(payload["target_class"], "procedural");
    assert_eq!(payload["approved_by"], "human/reviewer-1");

    let db_path = dir.join(".decapod").join("data").join("decapod.db");
    let conn = decapod::core::db::Connection::open(db_path).expect("open canonical datastore");
    let raw: String = conn
        .query_row(
            "SELECT payload FROM events WHERE stream = 'knowledge' AND event_id = ?1",
            [payload["event_id"].as_str().expect("event id")],
            |row| row.get(0),
        )
        .expect("promotion event in canonical datastore");
    let event: Value = serde_json::from_str(&raw).expect("valid event payload");
    assert_eq!(event["source_entry_id"], "K_001");
    assert_eq!(event["target_class"], "procedural");
}

#[test]
fn knowledge_promote_rejects_missing_evidence_refs() {
    let (_tmp, dir, password) = setup_repo();

    let out = run_decapod(
        &dir,
        &[
            "data",
            "knowledge",
            "promote",
            "--source-entry-id",
            "K_002",
            "--approved-by",
            "human/reviewer-2",
            "--reason",
            "insufficient evidence should fail",
        ],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        !out.status.success(),
        "promote should fail without evidence refs"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("at least one --evidence-ref is required"),
        "unexpected error: {stderr}"
    );
}

#[test]
fn procedural_knowledge_add_requires_promotion_event_provenance() {
    let (_tmp, dir, password) = setup_repo();

    let out = run_decapod(
        &dir,
        &[
            "data",
            "knowledge",
            "add",
            "--id",
            "procedural/commit_norms/no-event",
            "--title",
            "Commit norms",
            "--text",
            "Must include tests",
            "--provenance",
            "commit:abc123",
        ],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        !out.status.success(),
        "procedural add should fail without event-backed provenance"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("procedural knowledge entries require provenance"),
        "unexpected error: {stderr}"
    );
}

#[test]
fn procedural_knowledge_add_accepts_valid_promotion_event_provenance() {
    let (_tmp, dir, password) = setup_repo();

    let promote = run_decapod(
        &dir,
        &[
            "data",
            "knowledge",
            "promote",
            "--source-entry-id",
            "K_source",
            "--evidence-ref",
            "commit:abc123",
            "--approved-by",
            "human/reviewer-3",
            "--reason",
            "promote proven workflow guidance",
        ],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        promote.status.success(),
        "knowledge promote failed: {}",
        String::from_utf8_lossy(&promote.stderr)
    );
    let promote_payload: Value = serde_json::from_slice(&promote.stdout).expect("promotion json");
    let event_id = promote_payload["event_id"]
        .as_str()
        .expect("event_id from promotion output");
    let provenance = format!("event:{event_id}");

    let add = run_decapod(
        &dir,
        &[
            "data",
            "knowledge",
            "add",
            "--id",
            "procedural/commit_norms/with-event",
            "--title",
            "Commit norms",
            "--text",
            "Run tests before publish",
            "--provenance",
            &provenance,
        ],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        add.status.success(),
        "procedural add should succeed with valid event-backed provenance: {}",
        String::from_utf8_lossy(&add.stderr)
    );
}

#[test]
fn knowledge_write_attestation_supersession_and_outcome_feedback_end_to_end() {
    let temp = TempDir::new().unwrap();
    let repo_root = temp.path();
    let data_dir = repo_root.join(".decapod/data");
    std::fs::create_dir_all(&data_dir).unwrap();
    decapod::core::todo::initialize_todo_db(&data_dir).unwrap();
    decapod::core::db::initialize_knowledge_db(&data_dir).unwrap();
    let store = decapod::core::store::Store {
        kind: decapod::core::store::StoreKind::Repo,
        root: data_dir,
    };

    let guide = repo_root.join("ARCHITECTURE_NOTE.md");
    std::fs::write(&guide, "Use option A for storage transactions.\n").unwrap();

    // 1. Seed rejected choice B repeated 20 times, then supersede with attested A.
    let repeated_b = "Prefer legacy option B. ".repeat(20);
    decapod::plugins::knowledge::add_attested_knowledge(
        &store,
        repo_root,
        decapod::plugins::knowledge::AddKnowledgeParams {
            id: "K_B",
            title: "Storage choice B",
            content: &repeated_b,
            provenance: "file:ARCHITECTURE_NOTE.md#L1",
            claim_id: None,
            merge_key: Some("storage-tx-choice"),
            conflict_policy: decapod::plugins::knowledge::KnowledgeConflictPolicy::Supersede,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "root",
    )
    .unwrap();

    let res = decapod::plugins::knowledge::add_attested_knowledge(
        &store,
        repo_root,
        decapod::plugins::knowledge::AddKnowledgeParams {
            id: "K_A",
            title: "Storage choice A",
            content: "Human accepted option A over B for transactional safety.",
            provenance: "file:ARCHITECTURE_NOTE.md#L1",
            claim_id: None,
            merge_key: Some("storage-tx-choice"),
            conflict_policy: decapod::plugins::knowledge::KnowledgeConflictPolicy::Supersede,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "root",
    )
    .unwrap();
    assert_eq!(res.action, "superseded");
    assert_eq!(res.superseded_ids, vec!["K_B".to_string()]);

    // Fresh operative packet must contain ONLY A, with write-time attestation & supersedes_id = K_B.
    let pkt1 = decapod::plugins::knowledge::resolve_context(
        &store,
        repo_root,
        Some("storage option"),
        None,
        &[],
        None,
    )
    .unwrap();
    assert_eq!(pkt1.status, "advisory_knowledge_selected");
    assert_eq!(pkt1.records.len(), 1);
    let rec = &pkt1.records[0];
    assert_eq!(rec.id, "K_A");
    assert_eq!(rec.supersedes_id.as_deref(), Some("K_B"));
    assert_eq!(rec.provenance_class, "write_time_source_attested");
    assert_eq!(rec.freshness, "source_attested_current");
    assert!(!rec.excerpt.contains("Prefer legacy option B"));

    // Historical B remains explicitly auditable by ID and history event.
    let hist_b = decapod::plugins::knowledge::get_knowledge(&store, "K_B")
        .unwrap()
        .expect("superseded B retained for audit");
    assert_eq!(hist_b.status, "superseded");
    assert!(hist_b.content.contains("Prefer legacy option B"));
    let audit = decapod::plugins::knowledge::knowledge_history(&store, "K_B").unwrap();
    assert_eq!(audit.len(), 1);

    // 2. Mutating the attested source file must surface `source_changed_since_write`.
    std::fs::write(&guide, "Updated note after write.\n").unwrap();
    let pkt2 = decapod::plugins::knowledge::resolve_context(
        &store,
        repo_root,
        Some("storage option"),
        None,
        &[],
        None,
    )
    .unwrap();
    assert_eq!(pkt2.records[0].freshness, "source_changed_since_write");
    assert!(
        pkt2.records[0]
            .reasons
            .iter()
            .any(|r| r == "source_file_modified_since_attestation")
    );

    // 3. Add a second independent entry K_C, mark K_A with `hurt` outcome feedback:
    // K_A must carry visible caution and sort behind K_C without self-promoting K_C.
    decapod::plugins::knowledge::add_attested_knowledge(
        &store,
        repo_root,
        decapod::plugins::knowledge::AddKnowledgeParams {
            id: "K_C",
            title: "Storage checklist",
            content: "Always check storage option invariants.",
            provenance: "file:ARCHITECTURE_NOTE.md#L1",
            claim_id: None,
            merge_key: Some("storage-checklist"),
            conflict_policy: decapod::plugins::knowledge::KnowledgeConflictPolicy::Supersede,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "root",
    )
    .unwrap();
    decapod::plugins::knowledge::log_retrieval_feedback(
        &store,
        "storage option",
        &["K_A".to_string(), "K_C".to_string()],
        &["K_A".to_string()],
        "hurt",
        "manual_feedback",
    )
    .unwrap();

    let pkt3 = decapod::plugins::knowledge::resolve_context(
        &store,
        repo_root,
        Some("storage option"),
        None,
        &[],
        None,
    )
    .unwrap();
    assert_eq!(pkt3.records.len(), 2);
    assert_eq!(pkt3.records[0].id, "K_C");
    assert_eq!(pkt3.records[1].id, "K_A");
    assert_eq!(
        pkt3.records[1].feedback_summary.as_ref().map(|f| f.hurt),
        Some(1)
    );
    assert!(
        pkt3.records[1]
            .reasons
            .iter()
            .any(|r| r == "prior_retrieval_outcome_hurt")
    );
    assert_eq!(
        pkt3.records[0].authority,
        "advisory_below_current_intent_and_policy"
    );
}

#[test]
fn cli_knowledge_add_supersedes_links_correction_and_updates_context() {
    let (_tmp, dir, password) = setup_repo();
    let envs = [
        ("DECAPOD_AGENT_ID", "unknown"),
        ("DECAPOD_SESSION_PASSWORD", password.as_str()),
        ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
    ];

    let add_old = run_decapod(
        &dir,
        &[
            "data",
            "knowledge",
            "add",
            "--id",
            "K_CLI_OLD",
            "--title",
            "CLI retry norm",
            "--text",
            "Use unlimited retries",
            "--provenance",
            "cmd:fixture",
        ],
        &envs,
    );
    assert!(
        add_old.status.success(),
        "cli add old failed: {}",
        String::from_utf8_lossy(&add_old.stderr)
    );

    let add_new = run_decapod(
        &dir,
        &[
            "data",
            "knowledge",
            "add",
            "--id",
            "K_CLI_NEW",
            "--title",
            "CLI retry norm",
            "--text",
            "Bound retries to 3 attempts",
            "--provenance",
            "cmd:fixture",
            "--supersedes",
            "K_CLI_OLD",
        ],
        &envs,
    );
    assert!(
        add_new.status.success(),
        "cli supersede add failed: {}",
        String::from_utf8_lossy(&add_new.stderr)
    );
    assert!(String::from_utf8_lossy(&add_new.stdout).contains("action: superseded"));

    let store = decapod::core::store::Store {
        kind: decapod::core::store::StoreKind::Repo,
        root: dir.join(".decapod").join("data"),
    };
    let pkt =
        decapod::plugins::knowledge::resolve_context(&store, &dir, Some("retry"), None, &[], None)
            .unwrap();
    assert_eq!(pkt.records.len(), 1);
    assert_eq!(pkt.records[0].id, "K_CLI_NEW");
    assert_eq!(pkt.records[0].supersedes_id.as_deref(), Some("K_CLI_OLD"));
}

#[test]
fn cli_issue_2493_repro_empty_used_ids() {
    use decapod::plugins::knowledge::{
        AddKnowledgeParams, KnowledgeConflictPolicy, add_knowledge, log_retrieval_feedback,
        resolve_context,
    };

    let temp = TempDir::new().unwrap();
    let dir = temp.path().to_path_buf();
    let data_dir = dir.join(".decapod").join("data");
    std::fs::create_dir_all(&data_dir).unwrap();
    decapod::core::todo::initialize_todo_db(&data_dir).unwrap();
    decapod::core::db::initialize_knowledge_db(&data_dir).unwrap();
    let store = decapod::core::store::Store {
        kind: decapod::core::store::StoreKind::Repo,
        root: data_dir,
    };

    for (id, title, content) in [
        ("K_HELPFUL", "WAL guidance", "Helpful WAL guidance"),
        ("K_HARMFUL", "Legacy WAL shortcut", "Harmful WAL guidance"),
    ] {
        add_knowledge(
            &store,
            AddKnowledgeParams {
                id,
                title,
                content,
                provenance: "cmd:fixture",
                claim_id: None,
                merge_key: None,
                conflict_policy: KnowledgeConflictPolicy::Merge,
                status: "active",
                ttl_policy: "persistent",
                expires_ts: None,
            },
        )
        .unwrap();
    }

    let shown = vec!["K_HELPFUL".to_string(), "K_HARMFUL".to_string()];
    for _ in 0..2 {
        log_retrieval_feedback(&store, "WAL", &shown, &[], "hurt", "invocation").unwrap();
    }
    let ctx = resolve_context(&store, &dir, Some("WAL"), None, &[], None).unwrap();
    assert_eq!(
        ctx.records.len(),
        2,
        "empty used_ids must not exclude shown records; excluded={:?}",
        ctx.excluded
    );
    assert!(!ctx.excluded.contains_key("negative_retrieval_bias"));
}

#[test]
fn cli_issue_2493_repro_duplicate_and_out_of_result_used_ids() {
    use decapod::plugins::knowledge::{
        AddKnowledgeParams, KnowledgeConflictPolicy, add_knowledge, log_retrieval_feedback,
        resolve_context,
    };

    let temp = TempDir::new().unwrap();
    let dir = temp.path().to_path_buf();
    let data_dir = dir.join(".decapod").join("data");
    std::fs::create_dir_all(&data_dir).unwrap();
    decapod::core::todo::initialize_todo_db(&data_dir).unwrap();
    decapod::core::db::initialize_knowledge_db(&data_dir).unwrap();
    let store = decapod::core::store::Store {
        kind: decapod::core::store::StoreKind::Repo,
        root: data_dir,
    };

    for (id, title, content) in [
        ("K_HELPFUL", "WAL guidance", "Helpful WAL guidance"),
        ("K_HARMFUL", "Legacy WAL shortcut", "Harmful WAL guidance"),
    ] {
        add_knowledge(
            &store,
            AddKnowledgeParams {
                id,
                title,
                content,
                provenance: "cmd:fixture",
                claim_id: None,
                merge_key: None,
                conflict_policy: KnowledgeConflictPolicy::Merge,
                status: "active",
                ttl_policy: "persistent",
                expires_ts: None,
            },
        )
        .unwrap();
    }

    log_retrieval_feedback(
        &store,
        "WAL",
        &["K_HARMFUL".to_string()],
        &["K_HARMFUL".to_string(), "K_HARMFUL".to_string()],
        "hurt",
        "manual_feedback",
    )
    .unwrap();
    for _ in 0..2 {
        log_retrieval_feedback(
            &store,
            "WAL",
            &["K_HELPFUL".to_string()],
            &["K_HARMFUL".to_string()],
            "hurt",
            "manual_feedback",
        )
        .unwrap();
    }
    let ctx = resolve_context(&store, &dir, Some("WAL"), None, &[], None).unwrap();
    assert_eq!(ctx.records.len(), 2, "excluded={:?}", ctx.excluded);
    let rec_harmful = ctx.records.iter().find(|r| r.id == "K_HARMFUL").unwrap();
    assert_eq!(
        rec_harmful.feedback_summary.as_ref().map(|f| f.hurt),
        Some(1)
    );
}

#[test]
fn cli_issue_2493_repro_small_budget_conflicts_and_repeated_scope() {
    use decapod::plugins::knowledge::{
        EngineeringLessonRecord, KnowledgeConflictPolicy, LESSON_SCHEMA_VERSION,
        LessonProvenanceClass, LessonQuery, add_engineering_lesson, resolve_applicable_lessons,
    };

    let temp = TempDir::new().unwrap();
    let dir = temp.path().to_path_buf();
    let data_dir = dir.join(".decapod").join("data");
    std::fs::create_dir_all(&data_dir).unwrap();
    decapod::core::todo::initialize_todo_db(&data_dir).unwrap();
    decapod::core::db::initialize_knowledge_db(&data_dir).unwrap();
    let store = decapod::core::store::Store {
        kind: decapod::core::store::StoreKind::Repo,
        root: data_dir,
    };

    let lesson_s1 = EngineeringLessonRecord {
        schema_version: LESSON_SCHEMA_VERSION.to_string(),
        provenance_class: LessonProvenanceClass::MeasuredOutcome,
        symptom_or_requirement:
            "SQLite busy lock when parallel todo claim and workspace attach contend on decapod.db"
                .to_string(),
        applicability_scope: vec![
            "src/decapod/core/workspace.rs".to_string(),
            "sqlite_claim_attach".to_string(),
        ],
        negative_scope: vec!["cloud_backend_only".to_string()],
        failed_alternatives: vec![],
        accepted_resolution:
            "Serialize local SQLite todo claim and workspace attach calls per host".to_string(),
        verification_recipe: None,
        source_revision: "rev-session-1".to_string(),
        claim_or_evidence_refs: vec!["claim:sqlite-claim-serialization".to_string()],
        limits: vec!["Local SQLite only".to_string()],
        advisory_only: true,
        old_proof_applies_to_new_candidate: false,
    };
    add_engineering_lesson(
        &store,
        "L_SQLITE_BUSY_1",
        "Serialize Local SQLite claim and workspace attach",
        "commit:a1b2c3d4e5f6",
        Some("claim:sqlite-claim-serialization"),
        Some("lesson:sqlite-claim-attach"),
        "path:src/decapod/core/workspace.rs",
        "persistent",
        None,
        KnowledgeConflictPolicy::Merge,
        &lesson_s1,
    )
    .unwrap();

    let repeated_ext = EngineeringLessonRecord {
        schema_version: LESSON_SCHEMA_VERSION.to_string(),
        provenance_class: LessonProvenanceClass::ExternalReference,
        symptom_or_requirement: "SQLite WAL busy_timeout behavior under write contention"
            .to_string(),
        applicability_scope: vec![
            "src/decapod/core/workspace.rs".to_string(),
            "  src/decapod/core/workspace.rs  ".to_string(),
            "SRC/DECAPOD/CORE/WORKSPACE.RS".to_string(),
            "src/decapod/core/workspace.rs".to_string(),
            "Src/Decapod/Core/Workspace.rs".to_string(),
            "src/decapod/core/workspace.rs ".to_string(),
            " src/decapod/core/workspace.rs".to_string(),
            "src/decapod/core/workspace.rs".to_string(),
        ],
        negative_scope: vec![],
        failed_alternatives: vec![],
        accepted_resolution:
            "SQLite WAL still allows only one concurrent writer; coordinate write bursts outside busy_timeout"
                .to_string(),
        verification_recipe: None,
        source_revision: "ext:sqlite-wal-docs-3.45".to_string(),
        claim_or_evidence_refs: vec!["url:https://www.sqlite.org/wal.html".to_string()],
        limits: vec!["External documentation only".to_string()],
        advisory_only: true,
        old_proof_applies_to_new_candidate: false,
    };
    add_engineering_lesson(
        &store,
        "L_EXT_SQLITE_WAL",
        "SQLite WAL single-writer reference",
        "url:https://www.sqlite.org/wal.html",
        None,
        None,
        "repo",
        "persistent",
        None,
        KnowledgeConflictPolicy::Merge,
        &repeated_ext,
    )
    .unwrap();

    let res_8 = resolve_applicable_lessons(
        &store,
        &LessonQuery {
            symptom_or_query: "sqlite busy lock concurrent workspace attach".to_string(),
            target_scopes: vec!["src/decapod/core/workspace.rs".to_string()],
            current_revision: Some("rev-session-2".to_string()),
            as_of_epoch_z: Some("2000000000Z".to_string()),
            max_results: 8,
            max_capsule_bytes: 8_192,
            include_external_advisory: true,
        },
    )
    .unwrap();
    assert_eq!(
        res_8.selected[0].entry_id,
        "L_SQLITE_BUSY_1",
        "got top={} score={}, second={} score={}, conflict_ids={:?}",
        res_8.selected[0].entry_id,
        res_8.selected[0].relevance_score,
        res_8.selected[1].entry_id,
        res_8.selected[1].relevance_score,
        res_8.conflicts[0].entry_ids
    );
    assert_eq!(res_8.selected[0].relevance_score, 33);
    assert_eq!(res_8.selected[1].entry_id, "L_EXT_SQLITE_WAL");
    assert_eq!(res_8.selected[1].relevance_score, 18);
    assert_eq!(res_8.conflicts[0].entry_ids.len(), 2);

    let res_1 = resolve_applicable_lessons(
        &store,
        &LessonQuery {
            symptom_or_query: "sqlite busy lock concurrent workspace attach".to_string(),
            target_scopes: vec!["src/decapod/core/workspace.rs".to_string()],
            current_revision: Some("rev-session-2".to_string()),
            as_of_epoch_z: Some("2000000000Z".to_string()),
            max_results: 1,
            max_capsule_bytes: 8_192,
            include_external_advisory: true,
        },
    )
    .unwrap();
    assert_eq!(res_1.selected.len(), 1);
    assert!(
        res_1
            .conflicts
            .iter()
            .any(|c| c.shared_scope == "src/decapod/core/workspace.rs"),
        "max_results=1 conflicts={:?}",
        res_1.conflicts
    );
}

#[test]
fn cli_issue_2493_rpc_context_resolve_respects_attribution_rules_end_to_end() {
    let (_tmp, dir, password) = setup_repo();
    let envs = [
        ("DECAPOD_AGENT_ID", "unknown"),
        ("DECAPOD_SESSION_PASSWORD", password.as_str()),
        ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
    ];

    for (id, title, text) in [
        ("K_RPC_GOOD", "WAL guidance", "Serialize SQLite WAL writes"),
        ("K_RPC_BAD", "Legacy WAL note", "Disable WAL busy timeout"),
    ] {
        let out = run_decapod(
            &dir,
            &[
                "data",
                "knowledge",
                "add",
                "--id",
                id,
                "--title",
                title,
                "--text",
                text,
                "--provenance",
                "cmd:fixture",
            ],
            &envs,
        );
        assert!(
            out.status.success(),
            "knowledge add {id} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    let store = decapod::core::store::Store {
        kind: decapod::core::store::StoreKind::Repo,
        root: dir.join(".decapod").join("data"),
    };
    let shown = vec!["K_RPC_GOOD".to_string(), "K_RPC_BAD".to_string()];
    // Two unattributed (empty used_ids) hurt events must NOT exclude either entry over context.resolve RPC.
    for _ in 0..2 {
        decapod::plugins::knowledge::log_retrieval_feedback(
            &store,
            "WAL",
            &shown,
            &[],
            "hurt",
            "invocation",
        )
        .unwrap();
    }

    let rpc_before = run_decapod(
        &dir,
        &[
            "rpc",
            "--op",
            "context.resolve",
            "--params",
            r#"{"query":"WAL"}"#,
        ],
        &envs,
    );
    assert!(
        rpc_before.status.success(),
        "context.resolve failed: {}",
        String::from_utf8_lossy(&rpc_before.stderr)
    );
    let before_json: serde_json::Value = serde_json::from_slice(&rpc_before.stdout).unwrap();
    let before_knowledge = &before_json["result"]["knowledge"];
    let before_ids: Vec<&str> = before_knowledge["records"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["id"].as_str())
        .collect();
    assert!(
        before_ids.contains(&"K_RPC_GOOD") && before_ids.contains(&"K_RPC_BAD"),
        "empty used_ids must not exclude records via context.resolve RPC: {before_knowledge}"
    );
    assert_eq!(
        before_knowledge["unattributed_feedback"]["hurt"].as_u64(),
        Some(2)
    );

    // Positive control: two distinct explicitly attributed hurt events on K_RPC_BAD exclude only K_RPC_BAD.
    for _ in 0..2 {
        decapod::plugins::knowledge::log_retrieval_feedback(
            &store,
            "WAL",
            &shown,
            &["K_RPC_BAD".to_string()],
            "hurt",
            "manual_feedback",
        )
        .unwrap();
    }
    let rpc_after = run_decapod(
        &dir,
        &[
            "rpc",
            "--op",
            "context.resolve",
            "--params",
            r#"{"query":"WAL"}"#,
        ],
        &envs,
    );
    assert!(
        rpc_after.status.success(),
        "context.resolve after hurt failed: {}",
        String::from_utf8_lossy(&rpc_after.stderr)
    );
    let after_json: serde_json::Value = serde_json::from_slice(&rpc_after.stdout).unwrap();
    let after_knowledge = &after_json["result"]["knowledge"];
    let after_ids: Vec<&str> = after_knowledge["records"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["id"].as_str())
        .collect();
    assert!(after_ids.contains(&"K_RPC_GOOD"));
    assert!(!after_ids.contains(&"K_RPC_BAD"));
    assert_eq!(
        after_knowledge["excluded"]["negative_retrieval_bias"].as_u64(),
        Some(1)
    );
}

#[test]
fn knowledge_promote_rejects_self_promotion_on_default_sqlite_backend() {
    let (_tmp, dir, password) = setup_repo();

    let out = run_decapod(
        &dir,
        &[
            "data",
            "knowledge",
            "promote",
            "--source-entry-id",
            "K_SELF_001",
            "--evidence-ref",
            "file:src/lib.rs",
            "--approved-by",
            "unknown",
            "--reason",
            "attempting self-promotion with approved_by == actor",
        ],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        !out.status.success(),
        "self-promotion on default SQLite backend must fail closed"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("PROMOTION_SEPARATE_AUTHORIZATION_REQUIRED"),
        "expected PROMOTION_SEPARATE_AUTHORIZATION_REQUIRED, got: {stderr}"
    );
}
