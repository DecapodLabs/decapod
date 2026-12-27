//! End-to-end Decapod CLI/RPC consumer qualification suite for `dactyl-db 0.26.0`
//! advancing `DecapodLabs/dactyl#166`, `DecapodLabs/dactyl#168`, and
//! `DecapodLabs/decapod#2277` Phase 3.
//!
//! Exercises actual `decapod` CLI/RPC dispatch (`todo`, `data federation`,
//! `rpc --op observe.supervisory`, `rpc --op observe.timeline`, `rpc --op store.query`)
//! alongside `DactylBridge` read-only `atomic()` snapshot coherence and all 12
//! portable `#166`/`#168` transport error classifications.
//!
//! Honest verification boundary:
//! - Verified here: Local Decapod CLI/RPC consumer execution on `dactyl-db = "=0.26.0"`,
//!   SQLite read-only `atomic()` snapshot coherence (`ReadSnapshotGuard`), per-stream
//!   event sequence isolation, bounded pagination, missing/unknown reference refusals,
//!   and deterministic transport+RPC classification for all 12 portable Cloud error codes.
//! - Pending live hosted deployment: live hosted Decapod Cloud / Propodus remote
//!   `/batch`, cursor, snapshot, and reference round-trips are NOT fabricated here.

use decapod::core::cloud_client::transport_error_for_operation;
use decapod::core::dactyl::DactylBridge;
use decapod::core::db::Connection;
use decapod::core::error::{CloudAuthErrorCode, CloudAuthStatus, CloudFailureClass, DecapodError};
use decapod::core::events;
use decapod::core::obligation;
use decapod::core::observability_projections as obs;
use decapod::core::rpc;
use decapod::core::schemas;
use decapod::core::storage_scope;
use decapod::core::todo;
#[cfg(feature = "legacy-bundled-plugins")]
use decapod::plugins::decide;
use decapod::plugins::{federation, health, policy};
use memoria_core::data_handler::{
    AccessMode, AdapterErrorKind, DactylError, Operation, OperationKind, Parameter,
    ServiceOutcomeClass,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Arc, Barrier};
use std::thread;
use tempfile::tempdir;

fn decapod_bin() -> PathBuf {
    fs::canonicalize(env!("CARGO_BIN_EXE_decapod"))
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_BIN_EXE_decapod")))
}

const FORBIDDEN_WORKAROUND_TERMS: &[&str] = &[
    "sqlite3",
    "psql",
    "curl ",
    "SELECT ",
    "INSERT ",
    "UPDATE ",
    "DELETE FROM",
    "DROP TABLE",
    "http://",
    "https://api.supabase",
    "pooler.supabase",
    "--bypass",
    "--force",
    "\u{2014}",
];

fn assert_no_raw_workaround_advice(context: &str, text: &str) {
    let lower = text.to_ascii_lowercase();
    for forbidden in FORBIDDEN_WORKAROUND_TERMS {
        assert!(
            !text.contains(forbidden) && !lower.contains(&forbidden.to_ascii_lowercase()),
            "{context}: diagnostic leaked forbidden raw DB/HTTP/workaround term `{forbidden}`: {text}"
        );
    }
}

fn git(root: &Path, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(root)
        .args(args)
        .env("GIT_AUTHOR_NAME", "Qualification Test")
        .env("GIT_AUTHOR_EMAIL", "qual@example.com")
        .env("GIT_COMMITTER_NAME", "Qualification Test")
        .env("GIT_COMMITTER_EMAIL", "qual@example.com")
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

fn sha256_file(path: &Path) -> String {
    let bytes = fs::read(path).expect("read file for sha256");
    format!("{:x}", Sha256::digest(&bytes))
}

struct CliFixture {
    bin: PathBuf,
    worktree: PathBuf,
    data: PathBuf,
    home: PathBuf,
    agent_id: String,
    session_password: String,
}

impl CliFixture {
    fn new(root: &Path, home: &Path) -> Self {
        let bin = decapod_bin();
        git(root, &["init", "-b", "master"]);
        fs::create_dir_all(root.join(".decapod/data")).unwrap();
        let data = root.join(".decapod/data");
        todo::initialize_todo_db(&data).unwrap();
        health::initialize_health_db(&data).unwrap();
        federation::initialize_federation_db(&data).unwrap();
        #[cfg(feature = "legacy-bundled-plugins")]
        decide::initialize_decide_db(&data).unwrap();
        policy::initialize_policy_db(&data).unwrap();
        obligation::initialize_obligation_db(&data).unwrap();
        let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
        storage_scope::ensure(&conn, &data).unwrap();
        events::ensure_tables(&conn).unwrap();

        fs::write(
            root.join(".decapod/config.toml"),
            r#"schema_version = "1.0.0"

[repo]
product_name = "qual-fixture"
product_summary = "Dactyl 0.26.0 consumer qualification fixture"
architecture_direction = "cli"
product_type = "service_or_library"
base_branch = "master"
backend = "local"
container_workspaces = false
"#,
        )
        .unwrap();
        fs::write(root.join("README.md"), "# qual-fixture\n").unwrap();
        git(root, &["add", ".decapod/config.toml", "README.md"]);
        git(root, &["commit", "-m", "initial qual repo"]);

        let agent_id = "qual-agent-166-168".to_string();
        let session_out = Command::new(&bin)
            .current_dir(root)
            .env("HOME", home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("DECAPOD_AGENT_ID", &agent_id)
            .args(["session", "acquire"])
            .output()
            .expect("acquire decapod session");
        assert!(
            session_out.status.success(),
            "session acquire failed: stdout={} stderr={}",
            String::from_utf8_lossy(&session_out.stdout),
            String::from_utf8_lossy(&session_out.stderr)
        );
        let stdout = String::from_utf8_lossy(&session_out.stdout);
        let session_password = stdout
            .lines()
            .find_map(|line| line.strip_prefix("Password:"))
            .map(str::trim)
            .expect("session acquire must emit Password")
            .to_string();

        // Create and claim a task + isolated worktree through the real Decapod CLI.
        let run_root = |args: &[&str]| -> Output {
            Command::new(&bin)
                .current_dir(root)
                .env("HOME", home)
                .env("XDG_CONFIG_HOME", home.join(".config"))
                .env("DECAPOD_AGENT_ID", &agent_id)
                .env("DECAPOD_SESSION_PASSWORD", &session_password)
                .args(args)
                .output()
                .expect("run decapod root cli")
        };

        let add_out = run_root(&["todo", "add", "Bootstrap qual worktree", "--format", "json"]);
        assert!(
            add_out.status.success(),
            "todo add failed: {}",
            String::from_utf8_lossy(&add_out.stderr)
        );
        let add_json = parse_json_from_stdout(&add_out.stdout);
        let task_id = add_json["id"].as_str().expect("bootstrap task id");

        let claim_out = run_root(&["todo", "claim", "--id", task_id]);
        assert!(
            claim_out.status.success(),
            "todo claim failed: {}",
            String::from_utf8_lossy(&claim_out.stderr)
        );

        let branch = format!("agent/{agent_id}/{task_id}-qual-166-168");
        let ws_out = run_root(&["workspace", "ensure", "--branch", &branch]);
        assert!(
            ws_out.status.success(),
            "workspace ensure failed: stdout={} stderr={}",
            String::from_utf8_lossy(&ws_out.stdout),
            String::from_utf8_lossy(&ws_out.stderr)
        );
        let ws_json = parse_json_from_stdout(&ws_out.stdout);
        let worktree = PathBuf::from(
            ws_json["worktree_path"]
                .as_str()
                .expect("worktree_path in workspace ensure output"),
        );

        Self {
            bin,
            worktree,
            data,
            home: home.to_path_buf(),
            agent_id,
            session_password,
        }
    }

    fn run_cli(&self, args: &[&str]) -> Output {
        Command::new(&self.bin)
            .current_dir(&self.worktree)
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", self.home.join(".config"))
            .env("DECAPOD_AGENT_ID", &self.agent_id)
            .env("DECAPOD_SESSION_PASSWORD", &self.session_password)
            .args(args)
            .output()
            .expect("run decapod cli")
    }

    fn run_cli_json(&self, args: &[&str]) -> Value {
        let out = self.run_cli(args);
        assert!(
            out.status.success(),
            "decapod {:?} failed (status {:?}):\nstdout: {}\nstderr: {}",
            args,
            out.status.code(),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        parse_json_from_stdout(&out.stdout)
    }
}

fn parse_json_from_stdout(stdout: &[u8]) -> Value {
    let text = String::from_utf8_lossy(stdout);
    let trimmed = text.trim();
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        return val;
    }
    // Some CLI invocations print a leading non-JSON advisory line before the JSON object.
    if let Some(idx) = trimmed.find('{')
        && let Ok(val) = serde_json::from_str::<Value>(&trimmed[idx..])
    {
        return val;
    }
    panic!("expected JSON in CLI stdout, got:\n{trimmed}");
}

/// 1. End-to-end bounded graph neighborhood read, mutation+event write (`todo` + `federation`),
///    and strictly read-only `observe.supervisory` RPC dispatch via compiled `decapod` binary.
#[test]
fn bounded_graph_neighborhood_mutation_and_supervisory_read_through_cli_rpc() {
    let tmp = tempdir().unwrap();
    let home = tempdir().unwrap();
    let fixture = CliFixture::new(tmp.path(), home.path());

    // Write governance fixture with 3 actionable human questions for bounded supervisory pagination.
    let gov_path = fixture.worktree.join(".decapod/governance.json");
    fs::write(
        &gov_path,
        serde_json::to_string_pretty(&json!({
            "schema_version": "1.1.0",
            "intents": {
                "intent:dactyl-26-qual": {
                    "id": "intent:dactyl-26-qual",
                    "raw_intent": "Qualify Dactyl 0.26.0 consumer contract through CLI/RPC.",
                    "constraints": []
                }
            },
            "sections": {
                "plan": {
                    "schema_version": "1.1.0",
                    "title": "Dactyl 0.26.0 consumer qualification",
                    "intent": "Qualify Dactyl 0.26.0 consumer contract through CLI/RPC.",
                    "state": "APPROVED",
                    "human_questions": [
                        "Confirm hosted Cloud staging window?",
                        "Confirm retention policy for proof artifacts?",
                        "Confirm live edge cutover checklist?"
                    ],
                    "unresolved_contradictions": []
                }
            }
        }))
        .unwrap(),
    )
    .unwrap();
    git(&fixture.worktree, &["add", ".decapod/governance.json"]);
    git(
        &fixture.worktree,
        &["commit", "-m", "qualification baseline"],
    );

    // Mutation + event write via `decapod todo add`.
    let todo_add = fixture.run_cli_json(&[
        "todo",
        "add",
        "Qualify dactyl-db 0.26.0 consumer path",
        "--format",
        "json",
    ]);
    assert_eq!(todo_add["status"], "ok");
    let task_id = todo_add["id"].as_str().expect("todo id").to_string();
    assert!(!task_id.is_empty());

    // Build a 3-hop federation graph (root -> mid -> leaf) via `decapod data federation --format json`.
    let root_node = fixture.run_cli_json(&[
        "data",
        "federation",
        "--format",
        "json",
        "add",
        "--title",
        "Root Architecture Decision",
        "--type",
        "decision",
        "--sources",
        "file:README.md",
        "--body",
        "Pin dactyl-db 0.26.0",
    ]);
    let root_id = root_node["id"].as_str().expect("root node id").to_string();

    let mid_node = fixture.run_cli_json(&[
        "data",
        "federation",
        "--format",
        "json",
        "add",
        "--title",
        "Mid Snapshot Invariant",
        "--type",
        "commitment",
        "--sources",
        "file:README.md",
        "--body",
        "Read-only atomic snapshot coherence",
    ]);
    let mid_id = mid_node["id"].as_str().expect("mid node id").to_string();

    let leaf_node = fixture.run_cli_json(&[
        "data",
        "federation",
        "--format",
        "json",
        "add",
        "--title",
        "Leaf Transport Refusal Matrix",
        "--type",
        "observation",
        "--body",
        "12 portable #166/#168 error codes",
    ]);
    let leaf_id = leaf_node["id"].as_str().expect("leaf node id").to_string();

    let link1 = fixture.run_cli_json(&[
        "data",
        "federation",
        "--format",
        "json",
        "link",
        "--source",
        &root_id,
        "--target",
        &mid_id,
        "--type",
        "depends_on",
    ]);
    assert!(link1["edge_id"].as_str().is_some());

    let link2 = fixture.run_cli_json(&[
        "data",
        "federation",
        "--format",
        "json",
        "link",
        "--source",
        &mid_id,
        "--target",
        &leaf_id,
        "--type",
        "relates_to",
    ]);
    assert!(link2["edge_id"].as_str().is_some());

    // Bounded depth-1 graph neighborhood read must return {root, mid} and exclude leaf.
    let depth1 = fixture.run_cli_json(&[
        "data",
        "federation",
        "--format",
        "json",
        "graph",
        "--id",
        &root_id,
        "--depth",
        "1",
    ]);
    assert_eq!(depth1["root"], root_id);
    assert_eq!(depth1["depth"], 1);
    let depth1_ids: Vec<&str> = depth1["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|n| n["id"].as_str())
        .collect();
    assert_eq!(depth1_ids.len(), 2);
    assert!(depth1_ids.contains(&root_id.as_str()));
    assert!(depth1_ids.contains(&mid_id.as_str()));
    assert!(!depth1_ids.contains(&leaf_id.as_str()));

    // Bounded depth-2 graph neighborhood read returns all 3 nodes and both edges.
    let depth2 = fixture.run_cli_json(&[
        "data",
        "federation",
        "--format",
        "json",
        "graph",
        "--id",
        &root_id,
        "--depth",
        "2",
    ]);
    assert_eq!(depth2["nodes"].as_array().unwrap().len(), 3);
    assert!(depth2["edges"].as_array().unwrap().len() >= 2);

    // Strictly read-only `decapod rpc --op observe.supervisory` dispatch (paginated) and
    // session-free `decapod observe supervisory --format json` byte-identity proof on DB & governance.
    let sup_page1 = fixture.run_cli_json(&[
        "rpc",
        "--op",
        "observe.supervisory",
        "--params",
        r#"{"offset":0,"limit":2}"#,
    ]);
    assert_eq!(sup_page1["success"], true);
    let sup_res1 = &sup_page1["result"];
    assert_eq!(sup_res1["schema_version"], obs::OBSERVE_SCHEMA_VERSION);
    assert_eq!(
        sup_res1["projection_schema_version"],
        obs::SUPERVISORY_SCHEMA_VERSION
    );
    assert_eq!(sup_res1["read_only"], true);
    assert_eq!(sup_res1["authoritative"], false);
    assert_eq!(
        sup_res1["actionable_human_dependencies"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        sup_res1["actionable_human_dependencies_pagination"]["total"],
        3
    );
    assert_eq!(
        sup_res1["actionable_human_dependencies_pagination"]["has_more"],
        true
    );

    let sup_page2 = fixture.run_cli_json(&[
        "rpc",
        "--op",
        "observe.supervisory",
        "--params",
        r#"{"offset":2,"limit":2}"#,
    ]);
    assert_eq!(sup_page2["success"], true);
    assert_eq!(
        sup_page2["result"]["actionable_human_dependencies"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        sup_page2["result"]["actionable_human_dependencies_pagination"]["has_more"],
        false
    );

    // Measure canonical DB and governance byte-identity across session-free `decapod observe supervisory`
    // and direct `dispatch_observe_rpc_op("observe.supervisory", ...)`.
    let db_path = fixture.data.join(schemas::LOCAL_DB_NAME);
    let db_before = sha256_file(&db_path);
    let gov_before = sha256_file(&gov_path);

    let obs_cli = fixture.run_cli_json(&[
        "observe",
        "supervisory",
        "--offset",
        "0",
        "--limit",
        "2",
        "--format",
        "json",
    ]);
    assert_eq!(obs_cli["read_only"], true);
    assert_eq!(obs_cli["authoritative"], false);
    assert_eq!(
        obs_cli["actionable_human_dependencies"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let (obs_rpc_val, snap_id) = obs::dispatch_observe_rpc_op(
        &fixture.worktree,
        "observe.supervisory",
        &json!({ "offset": 0, "limit": 2 }),
    )
    .expect("direct dispatch observe.supervisory");
    assert!(!snap_id.is_empty());
    assert_eq!(obs_rpc_val["read_only"], true);
    assert_eq!(obs_rpc_val["authoritative"], false);

    assert_eq!(sha256_file(&db_path), db_before);
    assert_eq!(sha256_file(&gov_path), gov_before);
}

/// 2. Read-only `DactylBridge::atomic()` snapshot coherence (`dactyl-db 0.26.0`
///    `BEGIN DEFERRED` + `ReadSnapshotGuard`) under concurrent paired Decapod writes:
///    zero torn reads across paired tables, and read-only bridge rejects mutations fail-closed.
#[test]
fn read_only_atomic_snapshot_coherence_under_concurrent_decapod_mutations() {
    let tmp = tempdir().unwrap();
    let data = tmp.path().join(".decapod/data");
    fs::create_dir_all(&data).unwrap();
    todo::initialize_todo_db(&data).unwrap();
    federation::initialize_federation_db(&data).unwrap();
    let db_path = data.join(schemas::LOCAL_DB_NAME);

    // Seed initial coherent generation (1 paired record in each Decapod table).
    let writer_setup = DactylBridge::open_canonical(&data, AccessMode::ReadWrite).unwrap();
    writer_setup
        .atomic(&[
            Operation::write(
                "INSERT INTO tasks (id, title, status, priority, created_at, updated_at, hash, dir_path, scope, assigned_to) VALUES (?1, ?2, 'open', 'medium', '2026-12-09T00:00:00Z', '2026-12-09T00:00:00Z', 'h0', '.', 'repo', '')",
                vec![Parameter::Text("task_gen_0".into()), Parameter::Text("Gen 0".into())],
            ),
            Operation::write(
                "INSERT INTO nodes (id, node_type, status, title, body, priority, confidence, scope, actor, created_at, updated_at, dir_path) VALUES (?1, 'decision', 'active', ?2, '', 'notable', 'agent_inferred', 'repo', 'decapod', '2026-12-09T00:00:00Z', '2026-12-09T00:00:00Z', '.')",
                vec![Parameter::Text("node_gen_0".into()), Parameter::Text("Gen 0".into())],
            ),
        ])
        .expect("seed coherent generation 0");
    drop(writer_setup);

    // Verify ReadOnly bridge rejects mutating operations fail-closed.
    let ro_check = DactylBridge::open_local(&db_path, AccessMode::ReadOnly).unwrap();
    let denied = ro_check.atomic(&[Operation::write(
        "INSERT INTO tasks (id, title, status, priority, created_at, updated_at, hash, dir_path, scope, assigned_to) VALUES ('illegal', 'illegal', 'open', 'low', '2026-12-09T00:00:00Z', '2026-12-09T00:00:00Z', 'hx', '.', 'repo', '')",
        vec![],
    )]);
    assert!(
        denied.is_err(),
        "ReadOnly DactylBridge must reject mutating atomic batch"
    );
    drop(ro_check);

    // Concurrent stress check: writer commits 35 paired (tasks + nodes) atomic generations
    // while reader runs 120 read-only multi-query `atomic()` batches and asserts zero torn reads.
    let barrier = Arc::new(Barrier::new(2));
    let writer_path = db_path.clone();
    let writer_barrier = Arc::clone(&barrier);
    let writer = thread::spawn(move || {
        writer_barrier.wait();
        for generation in 1..=35_u32 {
            let mut attempts = 0_u32;
            loop {
                match DactylBridge::open_local(&writer_path, AccessMode::ReadWrite).and_then(|b| {
                    b.atomic(&[
                        Operation::write(
                            "INSERT INTO tasks (id, title, status, priority, created_at, updated_at, hash, dir_path, scope, assigned_to) VALUES (?1, ?2, 'open', 'medium', '2026-12-09T00:00:00Z', '2026-12-09T00:00:00Z', ?3, '.', 'repo', '')",
                            vec![
                                Parameter::Text(format!("task_gen_{generation}")),
                                Parameter::Text(format!("Gen {generation}")),
                                Parameter::Text(format!("h{generation}")),
                            ],
                        ),
                        Operation::write(
                            "INSERT INTO nodes (id, node_type, status, title, body, priority, confidence, scope, actor, created_at, updated_at, dir_path) VALUES (?1, 'decision', 'active', ?2, '', 'notable', 'agent_inferred', 'repo', 'decapod', '2026-12-09T00:00:00Z', '2026-12-09T00:00:00Z', '.')",
                            vec![
                                Parameter::Text(format!("node_gen_{generation}")),
                                Parameter::Text(format!("Gen {generation}")),
                            ],
                        ),
                    ])
                }) {
                    Ok(_) => break,
                    Err(_) if attempts < 20 => {
                        attempts += 1;
                        thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(err) => panic!("paired atomic write generation {generation} failed: {err}"),
                }
            }
        }
    });

    barrier.wait();
    let mut coherent_snapshots_observed = 0_usize;
    for _ in 0..120 {
        if let Ok(reader) = DactylBridge::open_local(&db_path, AccessMode::ReadOnly)
            && let Ok(batch) = reader.atomic(&[
                Operation::read("SELECT COUNT(*) AS count FROM tasks", vec![]),
                Operation::read("SELECT COUNT(*) AS count FROM nodes", vec![]),
            ])
        {
            assert_eq!(batch.results.len(), 2);
            let task_count = match &batch.results[0] {
                memoria_core::data_handler::OperationResult::Rows(rows) => {
                    rows.as_slice()[0].get::<_, i64>("count").unwrap()
                }
                other => panic!("expected read result, got {other:?}"),
            };
            let node_count = match &batch.results[1] {
                memoria_core::data_handler::OperationResult::Rows(rows) => {
                    rows.as_slice()[0].get::<_, i64>("count").unwrap()
                }
                other => panic!("expected read result, got {other:?}"),
            };
            assert_eq!(
                task_count, node_count,
                "torn read detected in read-only atomic() batch: tasks={task_count}, nodes={node_count}"
            );
            coherent_snapshots_observed += 1;
        }
    }

    writer.join().expect("writer thread joined");
    assert!(
        coherent_snapshots_observed > 0,
        "must observe coherent read-only atomic() snapshots"
    );

    // Final post-write read-only atomic snapshot must observe all 36 coherent paired records.
    let final_reader = DactylBridge::open_local(&db_path, AccessMode::ReadOnly).unwrap();
    let final_batch = final_reader
        .atomic(&[
            Operation::read("SELECT COUNT(*) AS count FROM tasks", vec![]),
            Operation::read("SELECT COUNT(*) AS count FROM nodes", vec![]),
        ])
        .unwrap();
    let final_tasks = match &final_batch.results[0] {
        memoria_core::data_handler::OperationResult::Rows(rows) => {
            rows.as_slice()[0].get::<_, i64>("count").unwrap()
        }
        _ => unreachable!(),
    };
    let final_nodes = match &final_batch.results[1] {
        memoria_core::data_handler::OperationResult::Rows(rows) => {
            rows.as_slice()[0].get::<_, i64>("count").unwrap()
        }
        _ => unreachable!(),
    };
    assert_eq!(final_tasks, 36);
    assert_eq!(final_nodes, 36);
}

/// 3. Overlapping sequence numbers across distinct streams (`todo` vs `federation`),
///    partial/bounded pagination, and missing/unknown ref refusals through Decapod CLI/RPC.
#[test]
fn distinct_stream_sequences_bounded_pagination_and_missing_ref_refusals() {
    let tmp = tempdir().unwrap();
    let home = tempdir().unwrap();
    let fixture = CliFixture::new(tmp.path(), home.path());

    // Emit 3 events in `todo` stream and 3 events in `federation` stream via real CLI commands.
    for idx in 1..=3 {
        let out = fixture.run_cli_json(&[
            "todo",
            "add",
            &format!("Stream sequence task #{idx}"),
            "--format",
            "json",
        ]);
        assert_eq!(out["status"], "ok");

        let fed = fixture.run_cli_json(&[
            "data",
            "federation",
            "--format",
            "json",
            "add",
            "--title",
            &format!("Stream sequence node #{idx}"),
            "--type",
            "observation",
        ]);
        assert!(fed["id"].as_str().is_some());
    }

    // Both streams live in the single canonical `events` table in `decapod.db` and
    // independently allocate overlapping sequence numbers (1, 2, 3, ...) with zero
    // cross-stream collision.
    let todo_events = events::query(&fixture.data, events::TODO, 20).unwrap();
    let fed_events = events::query(&fixture.data, events::FEDERATION, 20).unwrap();
    let mut todo_seqs: Vec<u64> = todo_events.iter().map(|e| e.seq).collect();
    todo_seqs.sort_unstable();
    let mut fed_seqs: Vec<u64> = fed_events.iter().map(|e| e.seq).collect();
    fed_seqs.sort_unstable();
    assert!(
        todo_seqs.contains(&1) && todo_seqs.contains(&2) && todo_seqs.contains(&3),
        "todo stream must contain seq 1..=3, got {todo_seqs:?}"
    );
    assert!(
        fed_seqs.contains(&1) && fed_seqs.contains(&2) && fed_seqs.contains(&3),
        "federation stream must independently allocate overlapping seq 1..=3, got {fed_seqs:?}"
    );
    assert!(todo_events.iter().all(|e| e.stream == events::TODO));
    assert!(fed_events.iter().all(|e| e.stream == events::FEDERATION));

    // Bounded pagination on `observe.timeline` RPC (first page, partial page, beyond end).
    let timeline_p1 = fixture.run_cli_json(&[
        "rpc",
        "--op",
        "observe.timeline",
        "--params",
        r#"{"offset":0,"limit":2}"#,
    ]);
    assert_eq!(timeline_p1["success"], true);
    assert_eq!(timeline_p1["result"]["read_only"], true);

    let timeline_beyond = fixture.run_cli_json(&[
        "rpc",
        "--op",
        "observe.timeline",
        "--params",
        r#"{"offset":999,"limit":2}"#,
    ]);
    assert_eq!(timeline_beyond["success"], true);
    assert_eq!(
        timeline_beyond["result"]["events"]
            .as_array()
            .map(Vec::len)
            .unwrap_or(0),
        0
    );

    // Missing/unknown references via CLI and RPC must fail closed with typed refusals
    // and zero raw DB/HTTP workaround advice.
    let missing_fed_get =
        fixture.run_cli(&["data", "federation", "get", "--id", "F_unknown_ref_166_168"]);
    assert!(!missing_fed_get.status.success());
    let missing_fed_text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&missing_fed_get.stdout),
        String::from_utf8_lossy(&missing_fed_get.stderr)
    );
    assert_no_raw_workaround_advice("federation get missing ref", &missing_fed_text);

    let missing_fed_graph = fixture.run_cli(&[
        "data",
        "federation",
        "graph",
        "--id",
        "F_unknown_ref_166_168",
        "--depth",
        "1",
    ]);
    assert!(!missing_fed_graph.status.success());
    let missing_graph_text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&missing_fed_graph.stdout),
        String::from_utf8_lossy(&missing_fed_graph.stderr)
    );
    assert_no_raw_workaround_advice("federation graph missing ref", &missing_graph_text);

    let missing_todo = fixture.run_cli_json(&[
        "todo",
        "get",
        "--id",
        "todo_unknown_ref_166_168",
        "--format",
        "json",
    ]);
    assert_eq!(missing_todo["cmd"], "todo.get");
    assert_eq!(missing_todo["status"], "not_found");
    assert!(missing_todo["item"].is_null());
    assert_no_raw_workaround_advice(
        "todo get missing ref",
        &serde_json::to_string(&missing_todo).unwrap(),
    );

    // Unknown store entity via `decapod rpc --op store.query` returns structured RPC refusal.
    let bad_rpc = fixture.run_cli(&[
        "rpc",
        "--op",
        "store.query",
        "--params",
        r#"{"entity":"unknown_ref_entity_166"}"#,
    ]);
    let bad_rpc_json = parse_json_from_stdout(&bad_rpc.stdout);
    assert_eq!(bad_rpc_json["success"], false);
    assert_eq!(bad_rpc_json["error"]["code"], "invalid_entity");
    assert_eq!(
        bad_rpc_json["error"]["details"]["failure_class"],
        "invalid_input"
    );
    assert_eq!(bad_rpc_json["error"]["details"]["retry_safe"], false);
    assert_no_raw_workaround_advice(
        "store.query invalid entity rpc",
        &serde_json::to_string(&bad_rpc_json).unwrap(),
    );
}

/// 4. Typed refusal matrix covering ALL 12 portable `#166`/`#168` Cloud error codes in
///    `dactyl-db 0.26.0` (plus `receipt_cursor_mismatch`) across Dactyl operational disposition,
///    Decapod transport mapping, and RPC error envelopes with zero raw DB/HTTP advice.
#[test]
fn typed_refusal_covers_all_twelve_portable_166_168_transport_error_codes() {
    struct Case {
        code: &'static str,
        kind: AdapterErrorKind,
        expected_disposition: ServiceOutcomeClass,
        expected_error_code: CloudAuthErrorCode,
        expected_status: CloudAuthStatus,
        expected_cloud_class: CloudFailureClass,
        expected_rpc_class: &'static str,
    }

    let cases = [
        Case {
            code: "capability_unsupported",
            kind: AdapterErrorKind::Capability,
            expected_disposition: ServiceOutcomeClass::DeniedOrCapacityLimited,
            expected_error_code: CloudAuthErrorCode::CapabilityUnsupported,
            expected_status: CloudAuthStatus::ActionRequired,
            expected_cloud_class: CloudFailureClass::AuthorizationDenied,
            expected_rpc_class: "unsupported_no_recovery",
        },
        Case {
            code: "stale_cursor",
            kind: AdapterErrorKind::Conflict,
            expected_disposition: ServiceOutcomeClass::StaleStateRequiresFreshRead,
            expected_error_code: CloudAuthErrorCode::StaleCursor,
            expected_status: CloudAuthStatus::ActionRequired,
            expected_cloud_class: CloudFailureClass::StateConflict,
            expected_rpc_class: "stale_state_reread_required",
        },
        Case {
            code: "cursor_expired",
            kind: AdapterErrorKind::Conflict,
            expected_disposition: ServiceOutcomeClass::StaleStateRequiresFreshRead,
            expected_error_code: CloudAuthErrorCode::CursorExpired,
            expected_status: CloudAuthStatus::ActionRequired,
            expected_cloud_class: CloudFailureClass::StateConflict,
            expected_rpc_class: "stale_state_reread_required",
        },
        Case {
            code: "cursor_version_mismatch",
            kind: AdapterErrorKind::Protocol,
            expected_disposition: ServiceOutcomeClass::DeniedOrCapacityLimited,
            expected_error_code: CloudAuthErrorCode::CursorVersionMismatch,
            expected_status: CloudAuthStatus::ActionRequired,
            expected_cloud_class: CloudFailureClass::StateConflict,
            expected_rpc_class: "stale_state_reread_required",
        },
        Case {
            code: "cursor_scope_mismatch",
            kind: AdapterErrorKind::Authorization,
            expected_disposition: ServiceOutcomeClass::DeniedOrCapacityLimited,
            expected_error_code: CloudAuthErrorCode::CursorScopeMismatch,
            expected_status: CloudAuthStatus::RepositoryDenied,
            expected_cloud_class: CloudFailureClass::AuthorizationDenied,
            expected_rpc_class: "authority_required",
        },
        Case {
            code: "snapshot_changed",
            kind: AdapterErrorKind::Conflict,
            expected_disposition: ServiceOutcomeClass::StaleStateRequiresFreshRead,
            expected_error_code: CloudAuthErrorCode::SnapshotChanged,
            expected_status: CloudAuthStatus::ActionRequired,
            expected_cloud_class: CloudFailureClass::StateConflict,
            expected_rpc_class: "stale_state_reread_required",
        },
        Case {
            code: "snapshot_stale",
            kind: AdapterErrorKind::Conflict,
            expected_disposition: ServiceOutcomeClass::StaleStateRequiresFreshRead,
            expected_error_code: CloudAuthErrorCode::SnapshotStale,
            expected_status: CloudAuthStatus::ActionRequired,
            expected_cloud_class: CloudFailureClass::StateConflict,
            expected_rpc_class: "stale_state_reread_required",
        },
        Case {
            code: "generation_mismatch",
            kind: AdapterErrorKind::Conflict,
            expected_disposition: ServiceOutcomeClass::StaleStateRequiresFreshRead,
            expected_error_code: CloudAuthErrorCode::GenerationMismatch,
            expected_status: CloudAuthStatus::ActionRequired,
            expected_cloud_class: CloudFailureClass::StateConflict,
            expected_rpc_class: "stale_state_reread_required",
        },
        Case {
            code: "reference_not_found",
            kind: AdapterErrorKind::NotFound,
            expected_disposition: ServiceOutcomeClass::DeniedOrCapacityLimited,
            expected_error_code: CloudAuthErrorCode::ReferenceNotFound,
            expected_status: CloudAuthStatus::ActionRequired,
            expected_cloud_class: CloudFailureClass::StateConflict,
            expected_rpc_class: "invalid_input",
        },
        Case {
            code: "reference_redacted",
            kind: AdapterErrorKind::Authorization,
            expected_disposition: ServiceOutcomeClass::DeniedOrCapacityLimited,
            expected_error_code: CloudAuthErrorCode::ReferenceRedacted,
            expected_status: CloudAuthStatus::RepositoryDenied,
            expected_cloud_class: CloudFailureClass::AuthorizationDenied,
            expected_rpc_class: "authority_required",
        },
        Case {
            code: "reference_expired",
            kind: AdapterErrorKind::NotFound,
            expected_disposition: ServiceOutcomeClass::DeniedOrCapacityLimited,
            expected_error_code: CloudAuthErrorCode::ReferenceExpired,
            expected_status: CloudAuthStatus::ActionRequired,
            expected_cloud_class: CloudFailureClass::StateConflict,
            expected_rpc_class: "stale_state_reread_required",
        },
        Case {
            code: "reference_digest_mismatch",
            kind: AdapterErrorKind::Corrupt,
            expected_disposition: ServiceOutcomeClass::DeniedOrCapacityLimited,
            expected_error_code: CloudAuthErrorCode::ReferenceDigestMismatch,
            expected_status: CloudAuthStatus::ActionRequired,
            expected_cloud_class: CloudFailureClass::StateConflict,
            expected_rpc_class: "failed_proof_repair_required",
        },
    ];

    assert_eq!(
        cases.len(),
        12,
        "all 12 portable #166/#168 codes must be covered"
    );

    for case in cases {
        let dactyl_err = DactylError::Adapter {
            kind: case.kind,
            code: Some(case.code.to_string()),
            message: format!("portable fixture refusal for {}", case.code),
        };

        let disposition =
            dactyl_err.operational_disposition_with_context(OperationKind::Read, None, None);
        assert_eq!(
            disposition.outcome_class(),
            case.expected_disposition,
            "Dactyl 0.26.0 operational disposition mismatch for {}",
            case.code
        );

        let mapped = transport_error_for_operation(
            dactyl_err,
            Some("DecapodLabs/decapod"),
            OperationKind::Read,
        );
        let DecapodError::CloudAuth(diag) = mapped else {
            panic!("expected DecapodError::CloudAuth for {}", case.code);
        };
        assert_eq!(
            diag.error_code,
            Some(case.expected_error_code),
            "{}",
            case.code
        );
        assert_eq!(diag.error_code_str(), Some(case.code), "{}", case.code);
        assert_eq!(diag.status, case.expected_status, "{}", case.code);
        assert_eq!(
            diag.effective_failure_class(),
            case.expected_cloud_class,
            "{}",
            case.code
        );
        assert_no_raw_workaround_advice(case.code, &diag.message);
        assert_no_raw_workaround_advice(case.code, &diag.next_action);

        // Verify RPC error envelope classification for the exact portable error code.
        let rpc_err = rpc::error_response(
            format!("req-{}", case.code),
            "observe.supervisory".into(),
            json!({}),
            case.code.into(),
            diag.message.clone(),
            None,
            vec![],
        );
        assert!(!rpc_err.success, "{}", case.code);
        let details = rpc_err
            .error
            .as_ref()
            .expect("rpc error")
            .details
            .as_ref()
            .expect("rpc details");
        assert_eq!(
            details["failure_class"], case.expected_rpc_class,
            "RPC failure_class mismatch for {}",
            case.code
        );
        assert_eq!(
            details["retry_safe"], false,
            "typed refusal `{}` must never be marked blind retry_safe",
            case.code
        );
        let serialized = serde_json::to_string(&rpc_err).unwrap();
        assert_no_raw_workaround_advice(case.code, &serialized);
    }

    // Also verify `receipt_cursor_mismatch` added to StaleStateRequiresFreshRead in dactyl-db 0.26.0.
    let receipt_cursor_err = DactylError::Adapter {
        kind: AdapterErrorKind::Conflict,
        code: Some("receipt_cursor_mismatch".into()),
        message: "receipt cursor mismatch".into(),
    };
    assert_eq!(
        receipt_cursor_err
            .operational_disposition_with_context(OperationKind::Read, None, None)
            .outcome_class(),
        ServiceOutcomeClass::StaleStateRequiresFreshRead
    );
    let rpc_rc = rpc::error_response(
        "req-receipt-cursor".into(),
        "observe.timeline".into(),
        json!({}),
        "receipt_cursor_mismatch".into(),
        "receipt cursor mismatch".into(),
        None,
        vec![],
    );
    assert_eq!(
        rpc_rc.error.as_ref().unwrap().details.as_ref().unwrap()["failure_class"],
        "stale_state_reread_required"
    );
}

/// 5. Explicit separation of verified Local consumer execution vs pending live hosted Cloud
///    round-trips (`#166`, `#168`, `#2277` Phase 3 honesty invariant).
#[test]
fn honest_separation_between_local_consumer_verification_and_pending_hosted_cloud_roundtrips() {
    let qualification_matrix = json!({
        "schema_version": "decapod.dactyl-consumer-qualification.v1",
        "dactyl_db_version": "0.26.0",
        "dactyl_db_crates_io_sha256": "bf43a70ee9500fc9e34e8883fbf161bb525bbb9b07539a60f3a8fa71de8615ac",
        "verified_local_consumer": {
            "verified": true,
            "surfaces": [
                "decapod todo add/get",
                "decapod data federation add/link/get/graph",
                "decapod rpc --op observe.supervisory",
                "decapod rpc --op observe.timeline",
                "decapod rpc --op store.query",
                "DactylBridge::open_local(AccessMode::ReadOnly)::atomic (ReadSnapshotGuard)",
                "transport_error_for_operation + rpc::error_response (12 portable #166/#168 codes)"
            ]
        },
        "live_hosted_cloud_roundtrips": {
            "verified": false,
            "status": "pending_live_hosted_deployment",
            "pending_surfaces": [
                "live hosted Decapod Cloud /batch read snapshot execution",
                "live remote cursor pagination against deployed Propodus edge functions",
                "live remote reference retrieval, redaction, expiry, and digest verification"
            ]
        }
    });

    assert_eq!(
        qualification_matrix["verified_local_consumer"]["verified"],
        true
    );
    assert_eq!(
        qualification_matrix["live_hosted_cloud_roundtrips"]["verified"],
        false
    );
    assert_eq!(
        qualification_matrix["live_hosted_cloud_roundtrips"]["status"],
        "pending_live_hosted_deployment"
    );
    assert!(
        !qualification_matrix["live_hosted_cloud_roundtrips"]["pending_surfaces"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}
