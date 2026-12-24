#[path = "../crash_durability_1934.rs"]
mod crash_durability_1934;
#[path = "../datastore_contract.rs"]
mod datastore_contract;
#[path = "../datastore_encoding_compat_1937.rs"]
mod datastore_encoding_compat_1937;
#[path = "../datastore_relational_compaction.rs"]
mod datastore_relational_compaction;
#[path = "../datastore_scope.rs"]
mod datastore_scope;
#[path = "../derived_replay_1936.rs"]
mod derived_replay_1936;
#[path = "../kernel_workload_1938.rs"]
mod kernel_workload_1938;
#[path = "../lease_fencing_consistency_1935.rs"]
mod lease_fencing_consistency_1935;

use decapod::core::assets;
use decapod::core::broker::{self, BrokerEvent, DbBroker};
use decapod::core::db;
use decapod::core::db::params;
use decapod::core::docs_cli::{self, DocsCli, DocsCommand};
use decapod::core::error::DecapodError;
use decapod::core::external_action::{self, ExternalCapability};
use decapod::core::migration;
use decapod::core::repomap;
use decapod::core::scaffold::{
    DiagramStyle, ScaffoldOptions, SpecsSeed, blend_overrides, refresh_project_specs,
    scaffold_project_entrypoints,
};
use decapod::core::schemas;
use decapod::core::store::{Store, StoreKind};
use decapod::core::validate;
use decapod::core::workspace;
use std::fs;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tempfile::tempdir;

#[test]
fn assets_docs_and_templates_resolve() {
    let docs = assets::list_docs();
    assert!(docs.contains(&"core/DECAPOD".to_string()));

    for doc in docs {
        let content = assets::get_doc(&doc).expect("listed doc should be readable");
        assert!(!content.trim().is_empty());
    }

    let template_names = [
        "AGENTS.md",
        "CLAUDE.md",
        "GEMINI.md",
        "README.md",
        "OVERRIDE.md",
    ];

    for template in template_names {
        let content = assets::get_template(template).expect("template should exist");
        assert!(!content.trim().is_empty());
    }

    assert!(assets::get_doc("core/DOES_NOT_EXIST").is_none());
    assert!(assets::get_template("plugins/DOES_NOT_EXIST").is_none());
}

#[test]
fn scaffold_specs_are_fresh_project_only() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir_all(root.join(".decapod")).expect("create project config dir");
    fs::write(
        root.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n\n[init]\nspecs = true\ndiagram_style = \"mermaid\"\nentrypoints = []\n\n[repo]\nproduct_name = \"fixture\"\n",
    )
    .expect("write project config");
    fs::create_dir_all(root.join(".decapod/managed/specs")).expect("create specs dir");

    let initial_seed = SpecsSeed {
        product_name: Some("old-product".to_string()),
        product_summary: Some("Old summary that should be replaced.".to_string()),
        architecture_direction: Some("cli".to_string()),
        product_type: Some("cli".to_string()),
        primary_languages: vec!["Rust".to_string()],
        detected_surfaces: vec!["cargo".to_string()],
        done_criteria: Some("old validation".to_string()),
        capabilities: vec![],
    };
    refresh_project_specs(root, DiagramStyle::Mermaid, Some(&initial_seed))
        .expect("initial refresh");

    let intent_path = root.join(".decapod/managed/specs/INTENT.md");
    fs::write(
        &intent_path,
        "# Intent\n\n## Product Outcome\nStale generated product claim.\n",
    )
    .expect("write stale intent");

    let updated_seed = SpecsSeed {
        product_name: Some("decapod".to_string()),
        product_summary: Some("Fresh generated summary from current repo context.".to_string()),
        architecture_direction: Some("cli".to_string()),
        product_type: Some("cli".to_string()),
        primary_languages: vec!["Rust".to_string()],
        detected_surfaces: vec!["cargo".to_string(), "bazel".to_string()],
        done_criteria: Some("Decapod validate passes with trajectory artifacts.".to_string()),
        capabilities: vec![],
    };
    let refresh = refresh_project_specs(root, DiagramStyle::Mermaid, Some(&updated_seed));
    assert!(
        refresh.is_err(),
        "scaffold refresh must refuse to replace an existing living spec"
    );

    let intent = fs::read_to_string(intent_path).expect("read intent");
    assert!(
        intent.contains("Stale generated product claim."),
        "existing spec content must remain untouched by scaffold refresh, got:\n{intent}"
    );
    assert!(
        !intent.contains("Fresh generated summary from current repo context."),
        "scaffold refresh must not replace authored spec content"
    );
}

#[test]
fn db_and_broker_round_trip_and_audit() {
    let tmp = tempdir().expect("tempdir");
    let root = tmp.path();

    db::initialize_knowledge_db(root).expect("knowledge init");
    let db_path = db::knowledge_db_path(root);
    assert!(db_path.exists());

    let conn = db::db_connect(&db_path.to_string_lossy()).expect("db connect");
    assert!(conn.has_table("knowledge").expect("schema inspection"));

    let broker = DbBroker::new(root);
    broker
        .with_conn(&db_path, "tester", Some("intent-1"), "knowledge.insert", |conn| {
            conn.execute(
                "INSERT INTO knowledge (id, title, content, provenance, claim_id, tags, created_at, updated_at, dir_path, scope) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    "k1",
                    "Title",
                    "Body",
                    "source://test",
                    Option::<String>::None,
                    "",
                    "2026-01-01T00:00:00Z",
                    Option::<String>::None,
                    ".",
                    "repo"
                ],
            )
            .map_err(DecapodError::StorageError)?;
            Ok(())
        })
        .expect("broker success path");

    let result: Result<(), DecapodError> =
        broker.with_conn(&db_path, "tester", None, "knowledge.fail", |_| {
            Err(DecapodError::ValidationError("intentional".to_string()))
        });
    assert!(result.is_err());

    let audit_conn = db::db_connect(&db_path.to_string_lossy()).expect("connect audit db");
    let events: Vec<BrokerEvent> =
        decapod::core::events::query_all_on_conn(&audit_conn, decapod::core::events::BROKER)
            .expect("read audit rows")
            .into_iter()
            .rev()
            .map(|ev| serde_json::from_value(ev.payload).expect("valid broker event json"))
            .collect();
    assert!(events.iter().any(|ev| ev.status == "success"));
    assert!(events.iter().any(|ev| ev.status == "error"));
    assert!(events.iter().all(|ev| ev.schema_version == "1.1.0"
        && !ev.request_id.is_empty()
        && !ev.caller_agent_id.is_empty()));
    assert!(events.iter().all(|ev| ev.actor == ev.actor_id));

    let schema = broker::schema();
    assert_eq!(schema["name"], "broker");
    assert_eq!(schema["envelope"]["schema_version"], "1.1.0");
}

#[test]
fn broker_allows_parallel_ops_on_different_databases() {
    struct AbortableGate {
        target: usize,
        state: Mutex<(usize, bool)>,
        cv: Condvar,
    }

    impl AbortableGate {
        fn new(target: usize) -> Self {
            Self {
                target,
                state: Mutex::new((0, false)),
                cv: Condvar::new(),
            }
        }

        fn wait_timeout(&self, timeout: Duration) -> bool {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.1 {
                return false;
            }
            guard.0 += 1;
            if guard.0 >= self.target {
                self.cv.notify_all();
                return true;
            }
            let deadline = Instant::now() + timeout;
            while guard.0 < self.target && !guard.1 {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return false;
                }
                let (next, res) = self
                    .cv
                    .wait_timeout(guard, remaining)
                    .unwrap_or_else(|e| e.into_inner());
                guard = next;
                if res.timed_out() {
                    break;
                }
            }
            guard.0 >= self.target && !guard.1
        }

        fn abort(&self) {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.1 = true;
            self.cv.notify_all();
        }
    }

    struct AbortOnDrop {
        enter: Arc<AbortableGate>,
        exit: Arc<AbortableGate>,
        armed: bool,
    }

    impl Drop for AbortOnDrop {
        fn drop(&mut self) {
            if self.armed {
                self.enter.abort();
                self.exit.abort();
            }
        }
    }

    let tmp = tempdir().expect("tempdir");
    let root = tmp.path();
    let broker = Arc::new(DbBroker::new(root));

    let db_a = root.join("a.db");
    let db_b = root.join("b.db");

    let gate_timeout = Duration::from_secs(10);
    let enter_gate = Arc::new(AbortableGate::new(3));
    let exit_gate = Arc::new(AbortableGate::new(2));
    let in_flight = Arc::new(AtomicUsize::new(0));
    let max_concurrent = Arc::new(AtomicUsize::new(0));

    let b1 = Arc::clone(&broker);
    let enter1 = Arc::clone(&enter_gate);
    let exit1 = Arc::clone(&exit_gate);
    let in_flight1 = Arc::clone(&in_flight);
    let max_concurrent1 = Arc::clone(&max_concurrent);
    let h1 = std::thread::spawn(move || {
        let mut abort_guard = AbortOnDrop {
            enter: Arc::clone(&enter1),
            exit: Arc::clone(&exit1),
            armed: true,
        };
        let res = b1.with_conn(&db_a, "tester", None, "parallel.a", |conn| {
            let active = in_flight1.fetch_add(1, Ordering::SeqCst) + 1;
            max_concurrent1.fetch_max(active, Ordering::SeqCst);
            let ddl = conn
                .execute("CREATE TABLE IF NOT EXISTS t (id INTEGER)", [])
                .map_err(DecapodError::StorageError);
            let entered = ddl.is_ok() && enter1.wait_timeout(gate_timeout);
            let exited = entered && exit1.wait_timeout(gate_timeout);
            in_flight1.fetch_sub(1, Ordering::SeqCst);
            ddl?;
            if !entered || !exited {
                return Err(DecapodError::ValidationError(
                    "per-db concurrency gate aborted or timed out".to_string(),
                ));
            }
            Ok(())
        });
        if res.is_ok() {
            abort_guard.armed = false;
        }
        res
    });

    let b2 = Arc::clone(&broker);
    let enter2 = Arc::clone(&enter_gate);
    let exit2 = Arc::clone(&exit_gate);
    let in_flight2 = Arc::clone(&in_flight);
    let max_concurrent2 = Arc::clone(&max_concurrent);
    let h2 = std::thread::spawn(move || {
        let mut abort_guard = AbortOnDrop {
            enter: Arc::clone(&enter2),
            exit: Arc::clone(&exit2),
            armed: true,
        };
        let res = b2.with_conn(&db_b, "tester", None, "parallel.b", |conn| {
            let active = in_flight2.fetch_add(1, Ordering::SeqCst) + 1;
            max_concurrent2.fetch_max(active, Ordering::SeqCst);
            let ddl = conn
                .execute("CREATE TABLE IF NOT EXISTS t (id INTEGER)", [])
                .map_err(DecapodError::StorageError);
            let entered = ddl.is_ok() && enter2.wait_timeout(gate_timeout);
            let exited = entered && exit2.wait_timeout(gate_timeout);
            in_flight2.fetch_sub(1, Ordering::SeqCst);
            ddl?;
            if !entered || !exited {
                return Err(DecapodError::ValidationError(
                    "per-db concurrency gate aborted or timed out".to_string(),
                ));
            }
            Ok(())
        });
        if res.is_ok() {
            abort_guard.armed = false;
        }
        res
    });

    let started = Instant::now();
    let entered = enter_gate.wait_timeout(gate_timeout);
    if !entered {
        enter_gate.abort();
        exit_gate.abort();
    }
    let res1 = h1.join().expect("thread a joined");
    let res2 = h2.join().expect("thread b joined");
    let elapsed = started.elapsed();

    res1.expect("thread a ok");
    res2.expect("thread b ok");
    assert!(
        entered,
        "expected both per-db broker operations to synchronize inside with_conn"
    );
    assert_eq!(
        max_concurrent.load(Ordering::SeqCst),
        2,
        "expected both per-db broker operations to overlap inside with_conn"
    );
    assert_eq!(
        in_flight.load(Ordering::SeqCst),
        0,
        "expected all in-flight broker operations to complete cleanly"
    );
    assert!(
        elapsed < Duration::from_secs(10),
        "expected per-db concurrency without deadlock/serialization (<10s), got {elapsed:?}"
    );
}

#[test]
fn external_action_broker_enforces_capability_allowlist() {
    let tmp = tempdir().expect("tempdir");
    let root = tmp.path();
    std::fs::create_dir_all(root.join("data")).expect("store root");

    let denied = external_action::execute(
        &root.join("data"),
        ExternalCapability::VcsRead,
        "test.scope",
        "echo",
        &["hello"],
        root,
    );
    assert!(denied.is_err(), "unexpected allow for disallowed binary");

    let allowed = external_action::execute(
        &root.join("data"),
        ExternalCapability::VcsRead,
        "test.scope",
        "git",
        &["status", "--porcelain"],
        root,
    );
    assert!(allowed.is_ok(), "git status should be allowed for vcs_read");
}

#[test]
fn broker_policy_enforces_trust_tier_on_high_risk_mutator_ops() {
    let tmp = tempdir().expect("tempdir");
    let root = tmp.path();
    let broker = DbBroker::new(root);
    let db_path = root.join("policy-test.db");

    let denied = broker.with_conn(
        &db_path,
        "agent-basic",
        None,
        "federation.rebuild",
        |conn| {
            conn.execute("CREATE TABLE IF NOT EXISTS t (id INTEGER)", [])
                .map_err(DecapodError::StorageError)?;
            Ok(())
        },
    );
    assert!(
        denied.is_err(),
        "expected trust-tier denial for high-risk op"
    );

    let allowed = broker.with_conn(&db_path, "decapod", None, "federation.rebuild", |conn| {
        conn.execute("CREATE TABLE IF NOT EXISTS t2 (id INTEGER)", [])
            .map_err(DecapodError::StorageError)?;
        Ok(())
    });
    assert!(allowed.is_ok(), "core actor should pass policy gate");
}

fn init_git_repo(path: &std::path::Path) {
    let init = Command::new("git")
        .current_dir(path)
        .args(["init", "-b", "master"])
        .output()
        .expect("git init");
    assert!(init.status.success(), "git init failed");

    let email = Command::new("git")
        .current_dir(path)
        .args(["config", "user.email", "alexhraber@gmail.com"])
        .output()
        .expect("git config email");
    assert!(email.status.success());

    let name = Command::new("git")
        .current_dir(path)
        .args(["config", "user.name", "Alex H. Raber"])
        .output()
        .expect("git config name");
    assert!(name.status.success());

    fs::write(path.join("README.md"), "# test\n").expect("write readme");
    let add = Command::new("git")
        .current_dir(path)
        .args(["add", "README.md"])
        .output()
        .expect("git add");
    assert!(add.status.success());

    let commit = Command::new("git")
        .current_dir(path)
        .args(["commit", "-m", "init"])
        .output()
        .expect("git commit");
    assert!(commit.status.success());
}

#[test]
fn worktree_config_prune_removes_stale_section() {
    let tmp = tempdir().expect("tempdir");
    let root = tmp.path();
    init_git_repo(root);

    let config_path = root.join(".git").join("config");
    let stale_path = root.join(".decapod").join("workspaces").join("stale-wt");
    let set = Command::new("git")
        .current_dir(root)
        .args([
            "config",
            "--file",
            config_path.to_str().expect("config path"),
            "worktree.stale.path",
            stale_path.to_str().expect("stale path"),
        ])
        .output()
        .expect("write stale worktree key");
    assert!(set.status.success(), "set stale section failed");
    assert!(!stale_path.exists(), "stale worktree path must not exist");

    let removed = workspace::prune_stale_worktree_config(root).expect("prune config");
    assert_eq!(removed, 1, "expected one stale section removed");

    let get = Command::new("git")
        .current_dir(root)
        .args([
            "config",
            "--file",
            config_path.to_str().expect("config path"),
            "--get",
            "worktree.stale.path",
        ])
        .output()
        .expect("check stale key removed");
    assert!(!get.status.success(), "stale section should be removed");
}

#[test]
fn worktree_config_prune_preserves_live_section() {
    let tmp = tempdir().expect("tempdir");
    let root = tmp.path();
    init_git_repo(root);

    let live_path = root.join("live-worktree");
    fs::create_dir_all(&live_path).expect("create live path");

    let add_wt = Command::new("git")
        .current_dir(root)
        .args([
            "worktree",
            "add",
            "-b",
            "agent/test/live",
            live_path.to_str().expect("live worktree path"),
        ])
        .output()
        .expect("create live worktree");
    assert!(
        add_wt.status.success(),
        "create live worktree failed: {}",
        String::from_utf8_lossy(&add_wt.stderr)
    );

    let config_path = root.join(".git").join("config");
    let set = Command::new("git")
        .current_dir(root)
        .args([
            "config",
            "--file",
            config_path.to_str().expect("config path"),
            "worktree.live.path",
            live_path.to_str().expect("live path"),
        ])
        .output()
        .expect("write live worktree key");
    assert!(set.status.success(), "set live section failed");

    let removed = workspace::prune_stale_worktree_config(root).expect("prune config");
    assert_eq!(removed, 0, "live section must not be removed");

    let get = Command::new("git")
        .current_dir(root)
        .args([
            "config",
            "--file",
            config_path.to_str().expect("config path"),
            "--get",
            "worktree.live.path",
        ])
        .output()
        .expect("check live key present");
    assert!(get.status.success(), "live section should remain");
}

#[test]
#[ignore = "run in PR migration-script gate when migration scripts change"]
fn migration_reconstructs_legacy_events_from_fixture() {
    let tmp = tempdir().expect("tempdir");
    let decapod_root = tmp.path();
    let data_dir = decapod_root.join("data");
    fs::create_dir_all(&data_dir).expect("data dir");

    let fixture_sql = fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/migration/legacy_tasks.sql"),
    )
    .expect("read sql fixture");
    let conn = decapod::core::db::Connection::open(data_dir.join("decapod.db")).expect("open db");
    conn.execute_batch(&fixture_sql)
        .expect("apply fixture schema");

    migration::check_and_migrate(decapod_root).expect("migration");

    let expected_lines = fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/migration/expected_todo_events.jsonl"),
    )
    .expect("read expected fixture");
    let actual_lines =
        fs::read_to_string(data_dir.join("todo.events.jsonl")).expect("read migrated events");

    let expected: Vec<serde_json::Value> = expected_lines
        .lines()
        .map(|line| serde_json::from_str(line).expect("expected fixture json"))
        .collect();
    let actual: Vec<serde_json::Value> = actual_lines
        .lines()
        .map(|line| serde_json::from_str(line).expect("actual event json"))
        .collect();

    assert_eq!(actual, expected);
}

#[test]
#[ignore = "run in PR migration-script gate when migration scripts change"]
fn migration_preserves_existing_event_log() {
    let tmp = tempdir().expect("tempdir");
    let decapod_root = tmp.path();
    let data_dir = decapod_root.join("data");
    fs::create_dir_all(&data_dir).expect("data dir");

    // Legacy DB exists but events file is already populated: migration should no-op.
    let conn = decapod::core::db::Connection::open(data_dir.join("decapod.db")).expect("open db");
    conn.execute_batch(
        "CREATE TABLE tasks (id TEXT PRIMARY KEY, title TEXT, status TEXT, created_at TEXT);",
    )
    .expect("create tasks table");
    let sentinel = "{\"event_type\":\"task.add\",\"task_id\":\"SENTINEL\"}\n";
    fs::write(data_dir.join("todo.events.jsonl"), sentinel).expect("write sentinel events");

    let generated = decapod_root.join("managed");
    fs::create_dir_all(&generated).expect("managed dir");
    fs::write(generated.join("decapod.version"), "0.8.0").expect("write old version");

    migration::check_and_migrate(decapod_root).expect("migration");

    let after = fs::read_to_string(data_dir.join("todo.events.jsonl")).expect("read events");
    assert_eq!(after, sentinel);
}

#[test]
#[ignore = "run in PR migration-script gate when migration scripts change"]
fn migration_rewrites_legacy_todo_ids_and_references() {
    let tmp = tempdir().expect("tempdir");
    let decapod_root = tmp.path();
    let data_dir = decapod_root.join("data");
    fs::create_dir_all(&data_dir).expect("data dir");

    let conn = decapod::core::db::Connection::open(data_dir.join("decapod.db")).expect("open db");
    conn.execute_batch(
        r#"
        CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
        INSERT INTO meta(namespace, key, value) VALUES ('todo', 'schema_version', '14');
        CREATE TABLE tasks (
            id TEXT PRIMARY KEY,
            hash TEXT NOT NULL DEFAULT '',
            title TEXT NOT NULL,
            category TEXT DEFAULT '',
            parent_task_id TEXT,
            depends_on TEXT DEFAULT '',
            blocks TEXT DEFAULT '',
            created_at TEXT NOT NULL
        );
        CREATE TABLE events (
            event_id TEXT PRIMARY KEY,
            ts TEXT NOT NULL,
            seq INTEGER NOT NULL DEFAULT 0,
            stream TEXT NOT NULL,
            subject_kind TEXT,
            subject_id TEXT,
            event_type TEXT NOT NULL DEFAULT '',
            payload TEXT NOT NULL,
            actor TEXT NOT NULL DEFAULT 'decapod'
        );
        CREATE TABLE task_dependencies (
            id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL,
            depends_on_task_id TEXT NOT NULL,
            created_at TEXT NOT NULL
        );
        CREATE TABLE task_verification (
            todo_id TEXT PRIMARY KEY,
            proof_plan TEXT NOT NULL DEFAULT '[]',
            updated_at TEXT NOT NULL
        );
        CREATE TABLE task_owners (
            id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL,
            agent_id TEXT NOT NULL,
            claimed_at TEXT NOT NULL,
            claim_type TEXT NOT NULL DEFAULT 'primary'
        );
        INSERT INTO tasks(id, hash, title, category, parent_task_id, depends_on, blocks, created_at)
        VALUES
            ('R_LEGACY_A', '', 'Fix race in broker', 'bugs', NULL, '', '', '2026-02-25T00:00:00Z'),
            ('R_LEGACY_B', '', 'Add docs for bootstrap', 'docs', 'R_LEGACY_A', 'R_LEGACY_A', '', '2026-02-25T00:01:00Z');
        INSERT INTO task_dependencies(id, task_id, depends_on_task_id, created_at)
        VALUES ('dep1', 'R_LEGACY_B', 'R_LEGACY_A', '2026-02-25T00:02:00Z');
        INSERT INTO task_verification(todo_id, proof_plan, updated_at)
        VALUES ('R_LEGACY_B', '[]', '2026-02-25T00:03:00Z');
        INSERT INTO task_owners(id, task_id, agent_id, claimed_at, claim_type)
        VALUES ('owner1', 'R_LEGACY_B', 'agent-x', '2026-02-25T00:04:00Z', 'primary');
        INSERT INTO events(event_id, ts, seq, stream, subject_kind, subject_id, event_type, payload, actor)
        VALUES
            ('evt1', '2026-02-25T00:00:00Z', 1, 'todo', 'task', 'R_LEGACY_A', 'task.add', '{"title":"Fix race in broker"}', 'tester'),
            ('evt2', '2026-02-25T00:01:00Z', 2, 'todo', 'task', 'R_LEGACY_B', 'task.add', '{"title":"Add docs","depends_on":"R_LEGACY_A","parent_task_id":"R_LEGACY_A"}', 'tester');
        "#,
    )
    .expect("seed schema");

    fs::write(
        data_dir.join("todo.events.jsonl"),
        "{\"event_id\":\"evt1\",\"event_type\":\"task.add\",\"task_id\":\"R_LEGACY_A\",\"payload\":{\"title\":\"Fix race\"}}\n{\"event_id\":\"evt2\",\"event_type\":\"task.add\",\"task_id\":\"R_LEGACY_B\",\"payload\":{\"depends_on\":\"R_LEGACY_A\",\"parent_task_id\":\"R_LEGACY_A\"}}\n",
    )
    .expect("write events jsonl");

    migration::check_and_migrate(decapod_root).expect("migration");

    let conn = decapod::core::db::Connection::open(data_dir.join("decapod.db")).expect("reopen db");
    let ids: Vec<String> = {
        let mut stmt = conn
            .prepare("SELECT id FROM tasks ORDER BY created_at")
            .expect("prepare ids");
        stmt.query_map([], |row| row.get::<_, String>(0))
            .expect("query ids")
            .map(|r| r.expect("id row"))
            .collect()
    };
    assert_eq!(ids.len(), 2);
    for id in &ids {
        let parts: Vec<&str> = id.split('_').collect();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].len(), 4);
        assert_eq!(parts[1].len(), 16);
    }
    let legacy_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM tasks WHERE id LIKE 'R_LEGACY_%'",
            [],
            |row| row.get(0),
        )
        .expect("legacy count");
    assert_eq!(legacy_count, 0);

    let csv_refs: Vec<(String, String)> = {
        let mut stmt = conn
            .prepare(
                "SELECT depends_on, COALESCE(parent_task_id, '') FROM tasks ORDER BY created_at",
            )
            .expect("prepare refs");
        stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .expect("query refs")
            .map(|r| r.expect("ref row"))
            .collect()
    };
    assert!(
        !csv_refs
            .iter()
            .any(|(a, b)| a.contains("R_LEGACY_") || b.contains("R_LEGACY_"))
    );

    let events_content = fs::read_to_string(data_dir.join("todo.events.jsonl")).expect("events");
    assert!(!events_content.contains("R_LEGACY_"));
    for line in events_content.lines() {
        let parsed: serde_json::Value = serde_json::from_str(line).expect("event json");
        if let Some(task_id) = parsed.get("task_id").and_then(|v| v.as_str()) {
            let parts: Vec<&str> = task_id.split('_').collect();
            assert_eq!(parts.len(), 2);
            assert_eq!(parts[0].len(), 4);
            assert_eq!(parts[1].len(), 16);
        }
    }

    let version_counter = fs::read_to_string(decapod_root.join("managed/version_counter.json"))
        .expect("read version counter");
    let version_counter: serde_json::Value =
        serde_json::from_str(&version_counter).expect("version counter json");
    assert_eq!(version_counter["version_count"], 1);
    assert_eq!(
        version_counter["last_seen_version"],
        migration::DECAPOD_VERSION
    );

    let applied = fs::read_to_string(decapod_root.join("managed/migrations/applied.json"))
        .expect("read applied migration ledger");
    let applied: serde_json::Value = serde_json::from_str(&applied).expect("applied json");
    let ids: Vec<String> = applied["entries"]
        .as_array()
        .expect("entries array")
        .iter()
        .filter_map(|v| v["id"].as_str().map(|s| s.to_string()))
        .collect();
    assert!(
        ids.iter().any(|id| id == "todo.ids.typed.v015"),
        "applied ledger must include todo typed-id migration"
    );

    let catalog = fs::read_to_string(decapod_root.join("managed/migrations/catalog.json"))
        .expect("read migration catalog");
    let catalog: serde_json::Value = serde_json::from_str(&catalog).expect("catalog json");
    assert!(catalog["count"].as_u64().unwrap_or(0) >= 3);
    assert_eq!(catalog["latest_sequence"], 400);
    let sequences: Vec<u64> = catalog["migrations"]
        .as_array()
        .expect("catalog migrations")
        .iter()
        .filter_map(|v| v["sequence"].as_u64())
        .collect();
    let mut sorted = sequences.clone();
    sorted.sort_unstable();
    assert_eq!(
        sequences, sorted,
        "migration catalog must be sequence-sorted"
    );
}

#[test]
fn repomap_detects_manifests_entrypoints_and_docs() {
    let tmp = tempdir().expect("tempdir");
    let root = tmp.path();

    fs::create_dir_all(root.join("src")).expect("mkdir src");
    fs::create_dir_all(root.join("docs")).expect("mkdir docs");
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='x'\nversion='0.1.0'\n",
    )
    .expect("write Cargo.toml");
    fs::write(root.join("Makefile"), "all:\n\techo ok\n").expect("write Makefile");
    fs::write(root.join("src/main.rs"), "fn main() {}\n").expect("write main.rs");

    fs::write(
        root.join("docs/a.md"),
        "Link: [B](b.md)\nMention docs/c.md\n",
    )
    .expect("write a.md");
    fs::write(root.join("docs/b.md"), "Backlink ../docs/a.md\n").expect("write b.md");
    fs::write(root.join("docs/c.md"), "Leaf\n").expect("write c.md");

    let map = repomap::generate_map(root);
    assert_eq!(map.manifests.get("Cargo.toml"), Some(&"rust".to_string()));
    assert_eq!(map.manifests.get("Makefile"), Some(&"make".to_string()));
    assert!(map.entry_points.contains(&"src/main.rs".to_string()));
    assert!(map.build_hints.contains(&"cargo build".to_string()));
    assert!(map.build_hints.contains(&"make".to_string()));
    assert!(map.skill_hints.contains(&"rust".to_string()));

    let graph = map.doc_graph.expect("doc graph");
    assert!(graph.nodes.iter().any(|n| n == "docs/a.md"));
    assert!(graph.nodes.iter().any(|n| n == "docs/b.md"));
    assert!(
        graph
            .edges
            .iter()
            .any(|(src, dst)| src == "docs/a.md" && dst == "docs/b.md")
    );

    let schema = repomap::schema();
    assert_eq!(schema["name"], "repomap");
}

#[test]
fn scaffold_store_and_docs_cli_behaviors() {
    let tmp = tempdir().expect("tempdir");

    let dry_run_target = tmp.path().join("dry");
    let dry_run_opts = ScaffoldOptions {
        target_dir: dry_run_target.clone(),
        force: false,
        dry_run: true,
        agent_files: vec![],
        created_backups: false,
        all: false,
        preserved_agent_content: vec![],
        generate_specs: true,
        generate_ci: true,
        diagram_style: decapod::core::scaffold::DiagramStyle::Ascii,
        specs_seed: None,
        capabilities: vec![],
    };
    scaffold_project_entrypoints(&dry_run_opts).expect("dry run scaffold");
    assert!(!dry_run_target.join("AGENTS.md").exists());

    let live_target = tmp.path().join("live");
    let live_opts = ScaffoldOptions {
        target_dir: live_target.clone(),
        force: false,
        dry_run: false,
        agent_files: vec![],
        created_backups: false,
        all: false,
        preserved_agent_content: vec![],
        generate_specs: true,
        generate_ci: true,
        diagram_style: decapod::core::scaffold::DiagramStyle::Ascii,
        specs_seed: None,
        capabilities: vec![],
    };
    fs::create_dir_all(&live_target).expect("create live target");
    fs::write(live_target.join(".gitignore"), "target/\n")
        .expect("seed existing project gitignore");
    scaffold_project_entrypoints(&live_opts).expect("live scaffold");
    assert!(live_target.join("AGENTS.md").exists());
    assert!(live_target.join(".decapod/OVERRIDE.md").exists());
    let gitignore = fs::read_to_string(live_target.join(".gitignore")).expect("read .gitignore");
    assert!(
        gitignore.contains(".decapod/managed/*"),
        "decapod init must enforce generated wildcard ignore in .gitignore"
    );
    assert!(
        gitignore.contains("!.decapod/managed/Dockerfile.decapod"),
        "decapod init must allowlist generated Dockerfile in .gitignore"
    );
    assert!(
        !gitignore.contains("!.decapod/managed/validation-epoch.json"),
        "decapod init must keep validation epoch receipts ignored as volatile local state"
    );
    assert!(
        !gitignore.contains("!.decapod/managed/context/"),
        "decapod init must not allowlist generated context capsule artifacts"
    );
    assert!(
        !gitignore.contains("!.decapod/managed/policy/"),
        "decapod init must not allowlist generated policy artifacts"
    );
    assert!(
        !gitignore.contains("!.decapod/managed/artifacts/"),
        "decapod init must not allowlist generated artifact sprawl"
    );
    assert!(
        gitignore.contains(".decapod/data/*")
            && !gitignore.contains(".decapod/governance/workunits/"),
        "decapod init must ignore runtime workunits through data rules and retire the legacy governance directory"
    );
    assert!(
        gitignore.contains("!.decapod/managed/specs/*.md"),
        "decapod init must allowlist generated project specs artifacts in .gitignore"
    );
    assert!(
        !gitignore.contains("!.decapod/data/knowledge.promotions.jsonl"),
        "decapod init must not allowlist retired knowledge promotions JSONL (authority is decapod.db)"
    );
    assert!(
        gitignore.lines().any(|line| line.trim() == "target/"),
        "decapod init must preserve existing gitignore rules"
    );

    // Existing projects may already have committed runtime state. Verify init
    // reports exact paths because adding .gitignore rules cannot untrack them.
    init_git_repo(&live_target);
    fs::create_dir_all(live_target.join(".decapod/data")).expect("create runtime data");
    fs::write(live_target.join(".decapod/data/decapod.db"), "runtime\n")
        .expect("write tracked runtime data");
    let add_runtime = Command::new("git")
        .current_dir(&live_target)
        .args(["add", "-f", ".decapod/data/decapod.db"])
        .output()
        .expect("git add runtime data");
    assert!(add_runtime.status.success());
    let tracked_runtime = scaffold_project_entrypoints(&live_opts)
        .expect("refresh scaffold with tracked runtime data")
        .tracked_runtime_paths;
    assert_eq!(tracked_runtime, vec![".decapod/data/decapod.db"]);
    fs::write(live_target.join(".decapod/data/untracked.db"), "runtime\n")
        .expect("write untracked runtime data");
    let ignored = Command::new("git")
        .current_dir(&live_target)
        .args(["check-ignore", "--quiet", ".decapod/data/untracked.db"])
        .status()
        .expect("git check-ignore runtime data");
    assert!(ignored.success(), "fresh runtime data must be ignored");

    let generated_dockerfile = live_target.join(".decapod/managed/Dockerfile.decapod");
    assert!(
        generated_dockerfile.exists(),
        "decapod init must generate .decapod/managed/Dockerfile.decapod"
    );
    let dockerfile_content = fs::read_to_string(&generated_dockerfile).expect("read Dockerfile");
    assert!(
        dockerfile_content.contains("Generated by decapod container profile"),
        "generated Dockerfile must come from Rust template component"
    );
    assert!(
        live_target
            .join(".decapod/managed/specs/ARCHITECTURE.md")
            .exists(),
        "decapod init must scaffold .decapod/managed/specs/ARCHITECTURE.md"
    );
    assert!(
        live_target
            .join(".decapod/managed/specs/INTENT.md")
            .exists(),
        "decapod init must scaffold .decapod/managed/specs/INTENT.md"
    );
    assert!(
        live_target
            .join(".decapod/managed/specs/INTERFACES.md")
            .exists(),
        "decapod init must scaffold .decapod/managed/specs/INTERFACES.md"
    );
    assert!(
        live_target
            .join(".decapod/managed/specs/VALIDATION.md")
            .exists(),
        "decapod init must scaffold .decapod/managed/specs/VALIDATION.md"
    );
    let architecture =
        fs::read_to_string(live_target.join(".decapod/managed/specs/ARCHITECTURE.md"))
            .expect("read .decapod/managed/specs/ARCHITECTURE.md");
    assert!(
        architecture.contains("```text"),
        "default diagram style should scaffold ascii topology block"
    );

    for (file, section) in [
        ("README.md", "## Per-Change Maintenance Loop"),
        ("INTENT.md", "## User and Actor Contract"),
        ("ARCHITECTURE.md", "## Component Responsibility Matrix"),
        ("INTERFACES.md", "## Compatibility Matrix"),
        ("VALIDATION.md", "## Evidence Matrix"),
        ("SEMANTICS.md", "## Transition Contract"),
        ("OPERATIONS.md", "## Release and Migration Readiness"),
        ("SECURITY.md", "## Trust-Boundary Inventory"),
    ] {
        let body = fs::read_to_string(live_target.join(".decapod/managed/specs").join(file))
            .expect("read verbose living spec");
        assert!(
            body.contains(section),
            "{file} must include the expanded living-spec section {section}"
        );
    }

    let gitignore_path = live_target.join(".gitignore");
    let mut stale_gitignore = fs::read_to_string(&gitignore_path).expect("read .gitignore");
    stale_gitignore.push_str("!.decapod/managed/validation-epoch.json\n");
    fs::write(&gitignore_path, stale_gitignore).expect("seed stale validation epoch allowlist");

    let manifest_path = live_target.join(".decapod/managed/.manifest.json");
    let mut legacy_manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&manifest_path).expect("read specs manifest"))
            .expect("parse specs manifest");
    legacy_manifest["template_version"] = serde_json::Value::String("scaffold-v3".to_string());
    for file in legacy_manifest["files"]
        .as_array_mut()
        .expect("manifest files")
    {
        file["template_hash"] = serde_json::Value::String("legacy-template-hash".to_string());
    }
    fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&legacy_manifest).expect("serialize legacy manifest"),
    )
    .expect("write legacy specs manifest");

    // Second run should succeed with checksum verification and prune deprecated ignore rules.
    scaffold_project_entrypoints(&live_opts).expect("second scaffold succeeds when files match");
    let gitignore = fs::read_to_string(&gitignore_path).expect("read refreshed .gitignore");
    assert!(
        !gitignore.contains("!.decapod/managed/validation-epoch.json"),
        "decapod init must remove stale validation epoch allowlist rules from existing projects"
    );
    let preserved_manifest: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("read preserved specs manifest"),
    )
    .expect("parse preserved specs manifest");
    assert_eq!(
        preserved_manifest["template_version"],
        serde_json::Value::String("scaffold-v3".to_string()),
        "non-forced recovery must preserve an existing specs template version"
    );
    assert!(
        preserved_manifest["files"]
            .as_array()
            .expect("preserved manifest files")
            .iter()
            .all(|file| file["template_hash"] == "legacy-template-hash"),
        "non-forced recovery must preserve existing per-spec template hashes"
    );

    let force_opts = ScaffoldOptions {
        target_dir: live_target.clone(),
        force: true,
        dry_run: false,
        agent_files: vec![],
        created_backups: false,
        all: false,
        preserved_agent_content: vec![],
        generate_specs: true,
        generate_ci: true,
        diagram_style: decapod::core::scaffold::DiagramStyle::Ascii,
        specs_seed: None,
        capabilities: vec![],
    };
    scaffold_project_entrypoints(&force_opts).expect("force scaffold");

    let intent_path = live_target.join(".decapod/managed/specs/INTENT.md");
    let mut authored_intent = fs::read_to_string(&intent_path).expect("read generated intent");
    authored_intent.push_str("\n## Human Decision\n\nPreserve this authored contract.\n");
    fs::write(&intent_path, authored_intent).expect("author intent");
    scaffold_project_entrypoints(&force_opts).expect("force scaffold preserves authored intent");
    scaffold_project_entrypoints(&force_opts).expect("repeated force scaffold preserves intent");
    let preserved_intent = fs::read_to_string(&intent_path).expect("read preserved intent");
    assert!(
        preserved_intent.contains("Preserve this authored contract."),
        "repeated --force scaffolding must not overwrite authored living-spec content"
    );

    let mermaid_target = tmp.path().join("mermaid");
    let mermaid_opts = ScaffoldOptions {
        target_dir: mermaid_target.clone(),
        force: false,
        dry_run: false,
        agent_files: vec![],
        created_backups: false,
        all: false,
        preserved_agent_content: vec![],
        generate_specs: true,
        generate_ci: true,
        diagram_style: decapod::core::scaffold::DiagramStyle::Mermaid,
        specs_seed: None,
        capabilities: vec![],
    };
    scaffold_project_entrypoints(&mermaid_opts).expect("mermaid scaffold");
    let mermaid_arch =
        fs::read_to_string(mermaid_target.join(".decapod/managed/specs/ARCHITECTURE.md"))
            .expect("read mermaid architecture");
    assert!(
        mermaid_arch.contains("```mermaid"),
        "mermaid diagram style should scaffold mermaid topology block"
    );

    let store = Store {
        kind: StoreKind::Repo,
        root: live_target,
    };
    let cloned = store.clone();
    assert_eq!(cloned.kind, StoreKind::Repo);
    assert!(cloned.root.exists());

    let docs_schema = docs_cli::schema();
    assert_eq!(docs_schema["name"], "docs");
    docs_cli::run_docs_cli(DocsCli {
        command: DocsCommand::List,
    })
    .expect("docs list");

    // Change to the scaffolded directory for Show commands (which need find_repo_root)
    let original_dir = std::env::current_dir().expect("get current dir");
    std::env::set_current_dir(&store.root).expect("change to scaffolded dir");

    docs_cli::run_docs_cli(DocsCli {
        command: DocsCommand::Show {
            path: "docs/agent/api-index.md".to_string(),
            source: docs_cli::DocumentSource::Merged,
        },
    })
    .expect("docs show existing");
    let missing = docs_cli::run_docs_cli(DocsCli {
        command: DocsCommand::Show {
            path: "docs/agent/NOPE.md".to_string(),
            source: docs_cli::DocumentSource::Merged,
        },
    });
    assert!(matches!(missing, Err(DecapodError::NotFound(_))));

    // Restore original directory
    std::env::set_current_dir(original_dir).expect("restore original dir");
}

#[test]
fn schemas_errors_and_validate_entrypoint_are_exercised() {
    assert_eq!(schemas::LOCAL_DB_NAME, "decapod.db");
    assert_eq!(schemas::TODO_EVENTS_NAME, "todo.events.jsonl");
    assert!(!schemas::TODO_DB_SCHEMA_META.trim().is_empty());
    assert!(!schemas::TODO_DB_SCHEMA_TASKS.trim().is_empty());
    assert!(!schemas::EVENTS_TABLE_SCHEMA.trim().is_empty());
    assert!(!schemas::AGENTS_TABLE_SCHEMA.trim().is_empty());
    assert!(!schemas::TODO_DB_SCHEMA_TASK_TAGS.trim().is_empty());
    assert!(!schemas::MEMORY_DB_SCHEMA_NODE_EDGES.trim().is_empty());
    assert!(!schemas::TODO_DB_SCHEMA_INDEX_STATUS.trim().is_empty());
    assert!(!schemas::TODO_DB_SCHEMA_INDEX_SCOPE.trim().is_empty());
    assert!(!schemas::TODO_DB_SCHEMA_INDEX_DIR.trim().is_empty());
    assert_eq!(schemas::CRON_DB_NAME, "cron.db");
    assert!(!schemas::CRON_DB_SCHEMA.trim().is_empty());
    assert_eq!(schemas::REFLEX_DB_NAME, "reflex.db");
    assert!(!schemas::REFLEX_DB_SCHEMA.trim().is_empty());
    assert_eq!(schemas::HEALTH_DB_NAME, "health.db");
    assert!(!schemas::HEALTH_DB_SCHEMA_CLAIMS.trim().is_empty());
    assert!(!schemas::HEALTH_DB_SCHEMA_PROOF_EVENTS.trim().is_empty());
    assert!(!schemas::HEALTH_DB_SCHEMA_HEALTH_CACHE.trim().is_empty());
    assert_eq!(schemas::POLICY_DB_NAME, "policy.db");
    assert!(!schemas::POLICY_DB_SCHEMA_APPROVALS.trim().is_empty());
    assert!(!schemas::POLICY_DB_SCHEMA_INDEX.trim().is_empty());
    assert_eq!(schemas::ARCHIVE_DB_NAME, "archive.db");
    assert!(!schemas::ARCHIVE_DB_SCHEMA.trim().is_empty());
    assert_eq!(schemas::FEEDBACK_DB_NAME, "feedback.db");
    assert!(!schemas::FEEDBACK_DB_SCHEMA.trim().is_empty());

    let io_err = std::io::Error::other("io boom");
    let from_io: DecapodError = io_err.into();
    assert!(matches!(from_io, DecapodError::IoError(_)));

    let env_err = std::env::var("__DECAPOD_MISSING_ENV_FOR_TEST__").unwrap_err();
    let from_env: DecapodError = env_err.into();
    assert!(matches!(from_env, DecapodError::EnvVarError(_)));

    let tmp = tempdir().expect("tempdir");
    let sqlite_err =
        decapod::core::db::Connection::open(tmp.path()).expect_err("opening a directory fails");
    let from_sqlite: DecapodError = sqlite_err.into();
    assert!(matches!(from_sqlite, DecapodError::StorageError(_)));

    let repo = tempdir().expect("tempdir");
    fs::create_dir_all(repo.path().join(".decapod/managed/specs")).expect("mkdir specs");
    fs::write(repo.path().join("AGENTS.md"), "entrypoint\n").expect("write agents");
    fs::write(repo.path().join("CLAUDE.md"), "entrypoint\n").expect("write claude");
    fs::write(repo.path().join("GEMINI.md"), "entrypoint\n").expect("write gemini");
    fs::create_dir_all(repo.path().join(".decapod")).expect("mkdir .decapod");
    fs::write(repo.path().join(".decapod/README.md"), "decapod readme\n").expect("write readme");
    fs::write(
        repo.path().join(".decapod/managed/specs/INTENT.md"),
        "**Version:** 0.0.1\n",
    )
    .expect("write intent");
    fs::write(
        repo.path().join(".decapod/managed/specs/ARCHITECTURE.md"),
        "architecture\n",
    )
    .expect("write architecture");
    fs::write(
        repo.path().join(".decapod/managed/specs/SYSTEM.md"),
        "system\n",
    )
    .expect("write system");

    let store_root = tempdir().expect("store root");
    let store = Store {
        kind: StoreKind::User,
        root: store_root.path().to_path_buf(),
    };

    let result = validate::run_validation(&store, repo.path(), repo.path(), false, false, false)
        .expect("validation report");
    assert!(result.fail_count > 0);
}

#[test]
fn override_md_extraction_and_merging() {
    let tmp = tempdir().expect("tempdir");
    let root = tmp.path();

    // Create .decapod directory
    fs::create_dir_all(root.join(".decapod")).expect("mkdir .decapod");

    // Create OVERRIDE.md with test overrides
    let override_content = r#"# OVERRIDE.md - Project-Specific Decapod Overrides

---

<!-- CHANGES ARE NOT PERMITTED ABOVE THIS LINE -->

## Core Overrides

### core/DECAPOD

## Custom Navigation

This is a test override for core/DECAPOD

### core/INTERFACES

## Custom Control Plane

This is a test override for core/INTERFACES

---

## Plugin Overrides

### plugins/TODO

## Custom TODO Priorities

- critical
- high
- medium
"#;

    fs::write(root.join(".decapod/OVERRIDE.md"), override_content).expect("write OVERRIDE.md");

    // Test override extraction for specific components
    let decapod_override = assets::get_override_doc(root, "core/DECAPOD");
    assert!(decapod_override.is_some());
    assert!(decapod_override.unwrap().contains("Custom Navigation"));

    let control_plane_override = assets::get_override_doc(root, "core/INTERFACES");
    assert!(control_plane_override.is_some());
    assert!(
        control_plane_override
            .unwrap()
            .contains("Custom Control Plane")
    );

    let todo_override = assets::get_override_doc(root, "plugins/TODO");
    assert!(todo_override.is_some());
    assert!(todo_override.unwrap().contains("Custom TODO Priorities"));

    // Test that non-existent override returns None
    let missing_override = assets::get_override_doc(root, "plugins/NONEXISTENT");
    assert!(missing_override.is_none());

    // Test merged document (embedded + override)
    let merged_todo = assets::get_merged_doc(root, "plugins/TODO");
    assert!(merged_todo.is_some());
    let merged_content = merged_todo.unwrap();
    // Should contain both embedded content and override
    assert!(merged_content.contains("## Project Overrides"));
    assert!(merged_content.contains("Custom TODO Priorities"));

    let override_sections = assets::list_override_sections(root);
    assert_eq!(
        override_sections,
        vec!["core/DECAPOD", "core/INTERFACES", "plugins/TODO"]
    );
}

#[test]
#[ignore = "Project override sections were removed from docs list in PR #648"]
fn docs_list_outputs_project_override_sections() {
    let tmp = tempdir().expect("tempdir");
    let root = tmp.path();

    fs::create_dir_all(root.join(".decapod")).expect("mkdir .decapod");
    fs::write(
        root.join(".decapod/OVERRIDE.md"),
        r#"# OVERRIDE.md

```markdown
### core/EXAMPLE
```

<!-- CHANGES ARE NOT PERMITTED ABOVE THIS LINE -->

## Core Overrides

### core/DECAPOD

Project override.
"#,
    )
    .expect("write OVERRIDE.md");

    let decapod_bin = std::env::var("RUNFILES_DIR")
        .ok()
        .map(|dir| std::path::Path::new(&dir).join("_main").join("decapod"))
        .filter(|path| path.is_file())
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(|p| p.join("decapod")))
                .filter(|path| path.is_file())
        })
        .unwrap_or_else(|| {
            let cargo_bin = env!("CARGO_BIN_EXE_decapod");
            std::path::Path::new(cargo_bin)
                .canonicalize()
                .unwrap_or_else(|_| std::path::PathBuf::from(cargo_bin))
        });
    let output = Command::new(decapod_bin)
        .arg("docs")
        .arg("list")
        .current_dir(root)
        .output()
        .expect("run docs list");

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("utf8 stdout");
    println!("STDOUT:\n{}", stdout);
    assert!(stdout.contains("Project Override Sections:"));
    assert!(stdout.contains("- core/DECAPOD"));
    assert!(!stdout.contains("core/EXAMPLE"));
}

#[test]
fn override_md_checksum_caching() {
    let tmp = tempdir().expect("tempdir");
    let root = tmp.path();

    // Create .decapod/managed directory
    fs::create_dir_all(root.join(".decapod/managed")).expect("mkdir generated");

    // Create OVERRIDE.md
    let override_content_v1 = "# Test OVERRIDE.md v1\n\nContent version 1";
    fs::write(root.join(".decapod/OVERRIDE.md"), override_content_v1)
        .expect("write OVERRIDE.md v1");

    // Calculate checksum manually
    use sha2::{Digest, Sha256};
    let hash_v1 = Sha256::digest(override_content_v1.as_bytes());
    let checksum_v1 = format!("{hash_v1:x}");

    // Cache the checksum
    fs::write(
        root.join(".decapod/managed/override.checksum"),
        &checksum_v1,
    )
    .expect("write checksum v1");

    // Read cached checksum
    let cached = fs::read_to_string(root.join(".decapod/managed/override.checksum"))
        .expect("read cached checksum");
    assert_eq!(cached, checksum_v1);

    // Modify OVERRIDE.md
    let override_content_v2 = "# Test OVERRIDE.md v2\n\nContent version 2 (changed)";
    fs::write(root.join(".decapod/OVERRIDE.md"), override_content_v2)
        .expect("write OVERRIDE.md v2");

    // Calculate new checksum
    let hash_v2 = Sha256::digest(override_content_v2.as_bytes());
    let checksum_v2 = format!("{hash_v2:x}");

    // Verify checksums are different
    assert_ne!(checksum_v1, checksum_v2);

    // Update cache
    fs::write(
        root.join(".decapod/managed/override.checksum"),
        &checksum_v2,
    )
    .expect("write checksum v2");

    // Verify cache updated
    let cached_v2 = fs::read_to_string(root.join(".decapod/managed/override.checksum"))
        .expect("read cached checksum v2");
    assert_eq!(cached_v2, checksum_v2);
}

#[test]
fn override_md_empty_sections_return_none() {
    let tmp = tempdir().expect("tempdir");
    let root = tmp.path();

    fs::create_dir_all(root.join(".decapod")).expect("mkdir .decapod");

    // Create OVERRIDE.md with empty sections
    let override_content = r#"# OVERRIDE.md

<!-- CHANGES ARE NOT PERMITTED ABOVE THIS LINE -->

## Core Overrides

### core/DECAPOD

### core/INTERFACES

Some content here

### core/PLUGINS
"#;

    fs::write(root.join(".decapod/OVERRIDE.md"), override_content).expect("write OVERRIDE.md");

    // Empty section should return None
    let empty_override = assets::get_override_doc(root, "core/DECAPOD");
    assert!(empty_override.is_none());

    // Non-empty section should return Some
    let non_empty_override = assets::get_override_doc(root, "core/INTERFACES");
    assert!(non_empty_override.is_some());
    assert!(non_empty_override.unwrap().contains("Some content here"));

    // Empty section at end should return None
    let end_empty_override = assets::get_override_doc(root, "core/PLUGINS");
    assert!(end_empty_override.is_none());
}

#[test]
fn override_md_ignores_template_examples() {
    let tmp = tempdir().expect("tempdir");
    let root = tmp.path();

    fs::create_dir_all(root.join(".decapod")).expect("mkdir .decapod");

    // Create OVERRIDE.md with examples in the header (before the marker)
    let override_content = r#"# OVERRIDE.md

## How to Use

Example:

```markdown
### plugins/TODO

This is just an example in the instructions
```

<!-- CHANGES ARE NOT PERMITTED ABOVE THIS LINE -->

## Plugin Overrides

### plugins/TODO

This is the ACTUAL override content
"#;

    fs::write(root.join(".decapod/OVERRIDE.md"), override_content).expect("write OVERRIDE.md");

    // Should extract the actual override, not the example
    let override_doc = assets::get_override_doc(root, "plugins/TODO");
    assert!(override_doc.is_some());
    let content = override_doc.unwrap();
    assert!(content.contains("ACTUAL override content"));
    assert!(!content.contains("just an example"));
}

#[test]
fn override_md_preserves_nested_h3_and_reports_resolved_authority() {
    let tmp = tempdir().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join(".decapod")).expect("mkdir .decapod");
    fs::write(
        root.join(".decapod/OVERRIDE.md"),
        r#"# OVERRIDE.md
<!-- CHANGES ARE NOT PERMITTED ABOVE THIS LINE -->
### core/DEMANDS

### Permission Model

Agents may never create notes without approval.

## CORE Overrides

This category-looking heading is authored policy, not template chrome.
"#,
    )
    .expect("write override");

    let resolved = assets::get_override_doc(root, "core/DEMANDS").expect("resolved override");
    assert!(resolved.contains("### Permission Model"));
    assert!(resolved.contains("Agents may never create notes without approval."));
    assert!(resolved.contains("## CORE Overrides"));
    assert!(resolved.contains("category-looking heading is authored policy"));

    let evidence = assets::resolved_override_evidence(root).expect("override evidence");
    assert_eq!(evidence.len(), 1);
    assert_eq!(evidence[0].directive_id, "core/DEMANDS");
    assert_eq!(evidence[0].source, ".decapod/OVERRIDE.md");
    assert_eq!(evidence[0].byte_count, resolved.len());
    assert_eq!(evidence[0].source_hash.len(), 64);
    assert_eq!(evidence[0].body_hash.len(), 64);
    assert_eq!(evidence[0].precedence, "repository_project_override");
}

#[test]
fn override_md_duplicate_and_malformed_directives_fail_closed() {
    let tmp = tempdir().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join(".decapod")).expect("mkdir .decapod");

    fs::write(
        root.join(".decapod/OVERRIDE.md"),
        "<!-- CHANGES ARE NOT PERMITTED ABOVE THIS LINE -->\n### core/DEMANDS\none\n### core/DEMANDS\ntwo\n",
    )
    .expect("write duplicate override");
    let duplicate = assets::resolved_override_evidence(root).expect_err("duplicate must fail");
    assert!(
        duplicate
            .to_string()
            .contains("OVERRIDE_DUPLICATE_DIRECTIVE")
    );
    assert!(assets::get_override_doc(root, "core/DEMANDS").is_none());

    fs::write(
        root.join(".decapod/OVERRIDE.md"),
        "<!-- CHANGES ARE NOT PERMITTED ABOVE THIS LINE -->\n### core/NOT_A_DIRECTIVE\ncontent\n",
    )
    .expect("write malformed override");
    let malformed = assets::resolved_override_evidence(root).expect_err("malformed must fail");
    assert!(
        malformed
            .to_string()
            .contains("OVERRIDE_MALFORMED_DIRECTIVE")
    );
    assert!(assets::get_override_doc(root, "core/DEMANDS").is_none());
}

#[test]
fn override_template_gives_each_directive_an_inert_markdown_body_cue() {
    let template = assets::get_template("OVERRIDE.md").expect("override template");
    let lines = template.lines().collect::<Vec<_>>();
    for (index, line) in lines.iter().enumerate() {
        if line.starts_with("### ") {
            assert_eq!(lines.get(index + 1).copied(), Some("````markdown"));
            assert_eq!(
                lines.get(index + 2).copied(),
                Some(
                    "Replace this line with this directive's override. Use Markdown or any documentation style you prefer."
                )
            );
            assert_eq!(lines.get(index + 3).copied(), Some("````"));
        }
    }

    let tmp = tempdir().expect("tempdir");
    fs::create_dir_all(tmp.path().join(".decapod")).expect("mkdir .decapod");
    fs::write(tmp.path().join(".decapod/OVERRIDE.md"), template).expect("write template");
    assert!(
        assets::resolved_override_evidence(tmp.path())
            .expect("empty generated template is valid")
            .is_empty()
    );
}

#[test]
fn override_blend_adds_markdown_body_cues_without_changing_authored_body() {
    let tmp = tempdir().expect("tempdir");
    fs::create_dir_all(tmp.path().join(".decapod")).expect("mkdir .decapod");
    fs::write(
        tmp.path().join(".decapod/OVERRIDE.md"),
        "<!-- CHANGES ARE NOT PERMITTED ABOVE THIS LINE -->\n### core/DEMANDS\n### Permission Model\nKeep this exact Markdown body.\n",
    )
    .expect("write existing override");

    blend_overrides(tmp.path(), false).expect("blend override template");
    let updated =
        fs::read_to_string(tmp.path().join(".decapod/OVERRIDE.md")).expect("read blended override");
    assert!(updated.contains(
        "### core/DEMANDS\n````markdown\n### Permission Model\nKeep this exact Markdown body.\n````"
    ));
    assets::resolved_override_evidence(tmp.path())
        .expect("upgraded scaffold is structurally valid");
    let resolved = assets::get_override_doc(tmp.path(), "core/DEMANDS")
        .expect("authored body remains binding");
    assert_eq!(
        resolved,
        "### Permission Model\nKeep this exact Markdown body."
    );
}

#[test]
fn fenced_override_body_extracts_markdown_without_rendering_it_as_structure() {
    let tmp = tempdir().expect("tempdir");
    fs::create_dir_all(tmp.path().join(".decapod")).expect("mkdir .decapod");
    fs::write(
        tmp.path().join(".decapod/OVERRIDE.md"),
        r#"<!-- CHANGES ARE NOT PERMITTED ABOVE THIS LINE -->
### core/DEMANDS
````markdown
### Permission Model
Use this binding rule.
```rust
fn nested_fence_is_safe() {}
```
### core/PLUGINS
````
"#,
    )
    .expect("write fenced override");

    let resolved =
        assets::get_override_doc(tmp.path(), "core/DEMANDS").expect("fenced body resolves");
    assert!(resolved.contains("### Permission Model"));
    assert!(resolved.contains("```rust"));
    assert!(resolved.contains("### core/PLUGINS"));
    assert!(!resolved.contains("````markdown"));
}

#[test]
fn override_upgrade_uses_a_longer_fence_than_authored_examples() {
    let legacy = "<!-- CHANGES ARE NOT PERMITTED ABOVE THIS LINE -->\n### core/DEMANDS\n````text\nexample\n````\n";
    let upgraded = assets::render_fenced_override_upgrade(legacy).expect("render upgrade");
    assert!(upgraded.contains("### core/DEMANDS\n`````markdown\n````text\nexample\n````\n`````"));

    let tmp = tempdir().expect("tempdir");
    fs::create_dir_all(tmp.path().join(".decapod")).expect("mkdir .decapod");
    fs::write(tmp.path().join(".decapod/OVERRIDE.md"), upgraded).expect("write upgrade");
    assert_eq!(
        assets::get_override_doc(tmp.path(), "core/DEMANDS").unwrap(),
        "````text\nexample\n````"
    );
}

#[test]
fn legacy_empty_spec_alias_sections_do_not_create_duplicate_authority() {
    let tmp = tempdir().expect("tempdir");
    fs::create_dir_all(tmp.path().join(".decapod")).expect("mkdir .decapod");
    fs::write(
        tmp.path().join(".decapod/OVERRIDE.md"),
        "<!-- CHANGES ARE NOT PERMITTED ABOVE THIS LINE -->\n### specs/INTENT\n\n### specs/INTENT.md\n\n### docs/book/src/RETIRED.md\n\n---\n",
    )
    .expect("write legacy generated aliases");
    assert!(
        assets::resolved_override_evidence(tmp.path())
            .expect("empty legacy aliases are compatible")
            .is_empty()
    );
}

#[test]
fn override_blend_preserves_custom_comments_and_omits_unselected_directives() {
    let input = r#"<!-- CHANGES ARE NOT PERMITTED ABOVE THIS LINE -->
## CORE Overrides

<!-- Custom Comment Here -->
### core/DEMANDS
````markdown
Custom override body.
````

---
"#;
    let upgraded = assets::render_fenced_override_upgrade(input).expect("render upgrade");

    // Assert custom comment is preserved
    assert!(upgraded.contains("<!-- Custom Comment Here -->"));

    // Assert existing override body is preserved
    assert!(upgraded.contains("Custom override body."));

    // A hand-trimmed override is a supported minimal scaffold. Init upgrades
    // selected legacy sections but does not silently re-expand the template.
    assert!(!upgraded.contains("### core/DECAPOD"));
}

#[test]
fn override_blend_is_idempotent_for_a_hand_trimmed_scaffold() {
    let tmp = tempdir().expect("tempdir");
    fs::create_dir_all(tmp.path().join(".decapod")).expect("mkdir .decapod");
    let input = r#"# OVERRIDE.md

<!-- CHANGES ARE NOT PERMITTED ABOVE THIS LINE -->
## CORE Overrides

### core/DEMANDS
````markdown
Keep this selected policy.
````

---
"#;
    fs::write(tmp.path().join(".decapod/OVERRIDE.md"), input).expect("write override");

    blend_overrides(tmp.path(), false).expect("first blend");
    let first =
        fs::read_to_string(tmp.path().join(".decapod/OVERRIDE.md")).expect("read first blend");
    blend_overrides(tmp.path(), false).expect("second blend");
    let second =
        fs::read_to_string(tmp.path().join(".decapod/OVERRIDE.md")).expect("read second blend");

    assert_eq!(first, second);
    assert_eq!(first.matches("### ").count(), 1);
    assert!(assets::resolved_override_evidence(tmp.path()).is_ok());
}
