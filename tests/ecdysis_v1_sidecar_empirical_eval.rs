//! Comprehensive empirical evaluation, adversarial security, and multi-agent soak suite
//! for Decapod `v1.0.0` (`v1/ecdysis`: `<repo>.decapod` sidecar state/knowledge/orchestration,
//! zero-read-write-amplification `DbBroker`, isolated Plane 4 `HostWitnessStore`, and
//! pristine pre-`v1` `decapod.db` streaming migration + rollback).
//!
//! Covers `DecapodLabs/decapod#2660`, `#2652`, `#2648`, `#2647`, `#2649`, `#2650`.
//! Every metric reported by these tests is directly measured from real production code paths
//! with zero synthetic projections.

use decapod::core::broker::{DbBroker, read_audit_telemetry};
use decapod::core::db::Connection;
use decapod::core::events;
use decapod::core::schemas;
use decapod::core::sidecar_state::{REF_WRITERS_PREFIX, SidecarStateRepo, sanitize_ref_segment};
use decapod::core::state_backend::{
    AdvisoryKnowledgeInput, AuditDatasetLog, AuthorityPlane, FrontierTask, FrontierTodoStore,
    GovernanceAuditRecord, KnowledgePlaneStore, LeaseAuthority, StateBackendKind, StateRepoConfig,
    derive_state_remote_url,
};
use decapod::core::state_migrate::{
    MigrationOptions, dry_run_migration, migrate_sqlite_to_sidecar, rollback_migration,
    verify_migration,
};
use decapod::core::todo;
use decapod::core::witness_store::{HostWitnessStore, WitnessKind, WitnessRecord, WitnessStore};
use memoria_core::{
    DatagramPlane, Metadata, NodeKind, RecordId, Sensitivity, git_transport::git_in_dir,
    scale_store::GlacierV2Record,
};
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Barrier, Mutex};
use std::time::{Duration, Instant};

fn percentile_ms(samples: &[Duration], pct: f64) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let mut sorted: Vec<f64> = samples.iter().map(|d| d.as_secs_f64() * 1000.0).collect();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let idx = ((sorted.len() as f64 - 1.0) * pct).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn init_bare_remote(path: &Path) {
    fs::create_dir_all(path).unwrap();
    git_in_dir(path, &["init", "--bare", "--quiet"], &[]).unwrap();
    let _ = git_in_dir(path, &["config", "gc.auto", "0"], &[]);
}

fn make_task(id: &str, title: &str, now: u64) -> FrontierTask {
    FrontierTask {
        id: id.to_string(),
        hash: id.chars().take(6).collect(),
        title: title.to_string(),
        description: format!("Description for {id}"),
        status: "open".to_string(),
        priority: "high".to_string(),
        category: "engineering".to_string(),
        component: "sidecar".to_string(),
        scope: "repo".to_string(),
        dir_path: ".".to_string(),
        owner: String::new(),
        r#ref: String::new(),
        parent_task_id: None,
        due: None,
        one_shot: 0,
        tags: vec!["ecdysis".to_string()],
        depends_on: Vec::new(),
        blocks: Vec::new(),
        assigned_to: None,
        lease_generation: 0,
        lease_expires_at: None,
        lease_authority: None,
        resource_locks: Vec::new(),
        revision: 1,
        intent_anchor: format!("intent:todo:{id}"),
        created_at: now,
        updated_at: now,
        completed_at: None,
    }
}

/// 1. Empirical measurement of SQLite read-write amplification BEFORE vs AFTER (#2648).
#[test]
fn eval_01_broker_read_write_amplification_elimination() {
    let n_reads = 400usize;

    // A. Legacy opt-in read-audit mode (reproduces pre-Phase-2 behavior).
    let legacy_dir = tempfile::tempdir().unwrap();
    todo::initialize_todo_db(legacy_dir.path()).unwrap();
    let legacy_db = events::canonical_db_path(legacy_dir.path());
    let legacy_rows_before = events::query(legacy_dir.path(), events::BROKER, usize::MAX)
        .unwrap()
        .len();
    let legacy_bytes_before = fs::metadata(&legacy_db).unwrap().len();
    let legacy_broker = DbBroker::new(legacy_dir.path()).with_read_audit(true);
    let mut legacy_latencies = Vec::with_capacity(n_reads);
    for _ in 0..n_reads {
        let t0 = Instant::now();
        let val: i64 = legacy_broker
            .with_conn(&legacy_db, "eval-legacy", None, "todo.get", |conn| {
                Ok(conn.query_row("SELECT 1", [], |r| r.get(0))?)
            })
            .unwrap();
        assert_eq!(val, 1);
        legacy_latencies.push(t0.elapsed());
    }
    let legacy_rows_after = events::query(legacy_dir.path(), events::BROKER, usize::MAX)
        .unwrap()
        .len();
    let legacy_bytes_after = fs::metadata(&legacy_db).unwrap().len();
    let legacy_rows_written = legacy_rows_after - legacy_rows_before;
    assert_eq!(legacy_rows_written, n_reads);

    // B. New v1/ecdysis default mode (zero SQLite writes on read-only ops).
    let fixed_dir = tempfile::tempdir().unwrap();
    todo::initialize_todo_db(fixed_dir.path()).unwrap();
    let fixed_db = events::canonical_db_path(fixed_dir.path());
    let fixed_rows_before = events::query(fixed_dir.path(), events::BROKER, usize::MAX)
        .unwrap()
        .len();
    let fixed_bytes_before = fs::metadata(&fixed_db).unwrap().len();
    let tel_before = read_audit_telemetry();
    let fixed_broker = DbBroker::new(fixed_dir.path());
    let mut fixed_latencies = Vec::with_capacity(n_reads);
    for _ in 0..n_reads {
        let t0 = Instant::now();
        let val: i64 = fixed_broker
            .with_conn(&fixed_db, "eval-fixed", None, "todo.get", |conn| {
                Ok(conn.query_row("SELECT 1", [], |r| r.get(0))?)
            })
            .unwrap();
        assert_eq!(val, 1);
        fixed_latencies.push(t0.elapsed());
    }
    let fixed_rows_after = events::query(fixed_dir.path(), events::BROKER, usize::MAX)
        .unwrap()
        .len();
    let fixed_bytes_after = fs::metadata(&fixed_db).unwrap().len();
    let tel_after = read_audit_telemetry();

    let fixed_rows_written = fixed_rows_after - fixed_rows_before;
    assert_eq!(
        fixed_rows_written, 0,
        "default read-only DbBroker must write 0 rows to SQLite"
    );
    assert_eq!(
        fixed_bytes_after, fixed_bytes_before,
        "default read-only DbBroker must grow decapod.db by 0 bytes"
    );
    assert!(
        tel_after.sqlite_read_writes_suppressed
            >= tel_before.sqlite_read_writes_suppressed + n_reads as u64
    );

    let report = json!({
        "benchmark": "eval_01_broker_read_write_amplification",
        "reads": n_reads,
        "legacy_read_audit": {
            "sqlite_rows_written": legacy_rows_written,
            "db_bytes_before": legacy_bytes_before,
            "db_bytes_after": legacy_bytes_after,
            "db_bytes_delta": legacy_bytes_after.saturating_sub(legacy_bytes_before),
            "p50_ms": percentile_ms(&legacy_latencies, 0.50),
            "p95_ms": percentile_ms(&legacy_latencies, 0.95),
        },
        "default_zero_write_reads": {
            "sqlite_rows_written": fixed_rows_written,
            "db_bytes_before": fixed_bytes_before,
            "db_bytes_after": fixed_bytes_after,
            "db_bytes_delta": fixed_bytes_after.saturating_sub(fixed_bytes_before),
            "p50_ms": percentile_ms(&fixed_latencies, 0.50),
            "p95_ms": percentile_ms(&fixed_latencies, 0.95),
        }
    });
    println!("ECDYSIS_BENCH_01={report}");
}

/// 2. Plane 4 `HostWitnessStore` isolation + 16-thread single-use nonce race (#2648).
#[test]
fn eval_02_witness_store_isolation_survives_request_dedupe_wipe() {
    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path();
    let db_path = data_dir.join(schemas::LOCAL_DB_NAME);
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE request_dedupe (
                request_id TEXT PRIMARY KEY,
                payload_hash TEXT NOT NULL,
                status TEXT NOT NULL,
                commit_marker TEXT,
                result_envelope TEXT NOT NULL,
                retry_after_ms_hint INTEGER,
                created_at TEXT NOT NULL
            );",
        )
        .unwrap();
        // Seed one legacy 0.x witness row + one ephemeral IPC dedupe row.
        conn.execute(
            "INSERT INTO request_dedupe VALUES ('action_admission_decision:legacy_dig_1', 'h1', 'admitted_decision', 'adm_0', '{\"legacy\":true}', NULL, '2026-12-21T00:00:00Z')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO request_dedupe VALUES ('ipc_req_ephemeral_1', 'h2', 'COMMITTED', 'm1', '{}', NULL, '2026-12-21T00:00:00Z')",
            [],
        )
        .unwrap();
    }

    let store = HostWitnessStore::open(data_dir).unwrap();
    // Legacy read fallback works seamlessly before migration.
    assert!(
        store
            .get(WitnessKind::AdmissionDecision, "legacy_dig_1")
            .unwrap()
            .is_some()
    );

    // Lift legacy witnesses & persist all 8 witness kinds directly into Plane 4 witnesses.db.
    let mig = store.migrate_from_legacy_db(&db_path).unwrap();
    assert_eq!(mig.migrated_new, 1);
    for (idx, kind) in WitnessKind::ALL.iter().enumerate() {
        let rec = WitnessRecord {
            kind: *kind,
            key: format!("plane4_key_{idx}"),
            payload_hash: format!("sha256:hash_{idx}"),
            status: "recorded".to_string(),
            commit_marker: format!("marker_{idx}"),
            envelope_json: format!("{{\"kind\":\"{}\",\"idx\":{idx}}}", kind.as_str()),
            created_at: "2026-12-21T00:00:00Z".to_string(),
        };
        assert!(store.put_if_absent(&rec).unwrap());
    }

    // Aggressively wipe `decapod.db::request_dedupe` (simulating IPC dedupe GC/pruning).
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute("DELETE FROM request_dedupe", []).unwrap();
    }

    // Every single Plane 4 security witness + lifted legacy witness MUST survive 100% intact!
    assert!(
        store
            .get(WitnessKind::AdmissionDecision, "legacy_dig_1")
            .unwrap()
            .is_some()
    );
    for (idx, kind) in WitnessKind::ALL.iter().enumerate() {
        assert!(
            store
                .get(*kind, &format!("plane4_key_{idx}"))
                .unwrap()
                .is_some(),
            "Plane 4 witness {:?} lost after request_dedupe wipe!",
            kind
        );
    }

    // 16-thread concurrent single-use nonce race: EXACTLY 1 winner!
    let barrier = Arc::new(Barrier::new(16));
    let winners = Arc::new(Mutex::new(0usize));
    let store_arc = Arc::new(store);
    std::thread::scope(|scope| {
        for t in 0..16 {
            let b = Arc::clone(&barrier);
            let w = Arc::clone(&winners);
            let s = Arc::clone(&store_arc);
            scope.spawn(move || {
                let rec = WitnessRecord {
                    kind: WitnessKind::AdmissionNonce,
                    key: "race-nonce-single-use".to_string(),
                    payload_hash: format!("sha256:t{t}"),
                    status: "admitted".to_string(),
                    commit_marker: format!("adm_{t}"),
                    envelope_json: format!("{{\"thread\":{t}}}"),
                    created_at: "2026-12-21T00:00:00Z".to_string(),
                };
                b.wait();
                if s.put_if_absent(&rec).unwrap() {
                    *w.lock().unwrap() += 1;
                }
            });
        }
    });
    assert_eq!(
        *winners.lock().unwrap(),
        1,
        "16-thread single-use nonce race MUST admit exactly 1 winner"
    );
    println!(
        "ECDYSIS_BENCH_02={}",
        json!({
            "benchmark": "eval_02_witness_store_isolation",
            "witness_kinds_survived_request_dedupe_wipe": WitnessKind::ALL.len() + 1,
            "concurrent_nonce_racers": 16,
            "nonce_winners": 1
        })
    );
}

/// 3. 100-agent concurrent disjoint knowledge soak + external non-coding Memoria agent recall (#2647).
#[test]
fn eval_03_100_agent_concurrent_disjoint_knowledge_soak() {
    let root = tempfile::tempdir().unwrap();
    let remote_bare = root.path().join("darkmatter.decapod.git");
    init_bare_remote(&remote_bare);
    let project_repo = root.path().join("darkmatter");
    fs::create_dir_all(&project_repo).unwrap();
    git_in_dir(&project_repo, &["init", "--quiet"], &[]).unwrap();
    git_in_dir(&project_repo, &["config", "user.name", "Test"], &[]).unwrap();
    git_in_dir(&project_repo, &["config", "user.email", "t@local"], &[]).unwrap();
    fs::write(project_repo.join("README.md"), "# darkmatter\n").unwrap();
    git_in_dir(&project_repo, &["add", "README.md"], &[]).unwrap();
    git_in_dir(&project_repo, &["commit", "-m", "initial", "--quiet"], &[]).unwrap();
    let project_head_before =
        String::from_utf8_lossy(&git_in_dir(&project_repo, &["rev-parse", "HEAD"], &[]).unwrap())
            .trim()
            .to_string();

    // Bootstrap bare remote with initial manifest/frontier.
    let bootstrap_dir = root.path().join("bootstrap.decapod");
    let mut boot = SidecarStateRepo::init_or_open(&bootstrap_dir, "darkmatter", true).unwrap();
    boot.attach_remote_url(remote_bare.to_str().unwrap())
        .unwrap();
    boot.push_bootstrap_refs().unwrap();

    // Run 100 distinct agent identities (20 parallel worker threads x 5 distinct agents each,
    // each agent writing 3 structured >240B advisory notes = 300 notes across 100 disjoint refs!).
    let num_threads = 20usize;
    let agents_per_thread = 5usize;
    let notes_per_agent = 3usize;
    let total_agents = num_threads * agents_per_thread;
    let total_expected_notes = total_agents * notes_per_agent;

    let latencies = Arc::new(Mutex::new(Vec::<Duration>::with_capacity(
        total_expected_notes,
    )));
    let failures = Arc::new(Mutex::new(0usize));
    let barrier = Arc::new(Barrier::new(num_threads));
    let t_start = Instant::now();

    std::thread::scope(|scope| {
        for worker in 0..num_threads {
            let remote_url = remote_bare.to_str().unwrap().to_string();
            let clone_dir = root.path().join(format!("worker-clone-{worker}.decapod"));
            let lats = Arc::clone(&latencies);
            let fails = Arc::clone(&failures);
            let bar = Arc::clone(&barrier);
            scope.spawn(move || {
                let sidecar =
                    SidecarStateRepo::clone_partial_from_remote(&remote_url, &clone_dir, true)
                        .unwrap();
                bar.wait();
                for sub in 0..agents_per_thread {
                    let agent_idx = worker * agents_per_thread + sub;
                    let writer_id = format!("coding-agent-{agent_idx:03}");
                    for n in 0..notes_per_agent {
                        let t0 = Instant::now();
                        let input = AdvisoryKnowledgeInput {
                            writer_id: writer_id.clone(),
                            title: format!("Architecture insight {agent_idx}-{n}"),
                            body: format!(
                                "Detailed multi-agent engineering finding from {writer_id} iteration {n}: \
                                 disjoint writer refs eliminate cross-agent Git push lock contention while \
                                 preserving SHA-256 verified overflow payloads beyond 240 bytes across the org."
                            ),
                            source: format!("agent:{writer_id}:session:{n}"),
                            tags: vec!["architecture".to_string(), format!("shard-{worker}")],
                            edges: vec![("relates_to".to_string(), "ecdysis".to_string())],
                            event_time_secs: 1_797_900_000 + (agent_idx * 10 + n) as u64,
                        };
                        match sidecar.capture_advisory_and_sync(&input, true) {
                            Ok(_) => lats.lock().unwrap().push(t0.elapsed()),
                            Err(err) => {
                                eprintln!("writer {writer_id} failed: {err}");
                                *fails.lock().unwrap() += 1;
                            }
                        }
                    }
                }
            });
        }
    });
    let elapsed_soak = t_start.elapsed();
    assert_eq!(
        *failures.lock().unwrap(),
        0,
        "expected 0 disjoint writer push failures"
    );
    // Verify bare remote Git object graph integrity with `git fsck --full` after 100-agent soak!
    git_in_dir(&remote_bare, &["fsck", "--full"], &[])
        .expect("bare remote must pass git fsck --full with zero corruption after 100-agent soak");

    // External non-coding Memoria agent captures a note directly to `<repo>.decapod` with
    // ZERO access to the project code repo!
    let external_clone = root.path().join("external-voice-agent.decapod");
    let external_sidecar = SidecarStateRepo::clone_partial_from_remote(
        remote_bare.to_str().unwrap(),
        &external_clone,
        true,
    )
    .unwrap();
    let (ext_rec_id, _) = external_sidecar
        .capture_external_memoria_note(
            "voice-assistant",
            "Darkmatter pricing decision",
            "Remember for darkmatter launch: local Git sidecar is free forever; hosted Darkmatter Pro handles org RBAC and managed backups.",
            &["product".to_string(), "pricing".to_string()],
            true,
        )
        .unwrap();

    // Fresh coding agent fetches writers and immediately recalls BOTH coding-agent insights AND external voice note!
    let reader_clone = root.path().join("coding-reader.decapod");
    let reader_sidecar = SidecarStateRepo::clone_partial_from_remote(
        remote_bare.to_str().unwrap(),
        &reader_clone,
        true,
    )
    .unwrap();
    reader_sidecar.fetch_writer_refs().unwrap();
    let writers = reader_sidecar.list_writer_refs().unwrap();
    assert_eq!(
        writers.len(),
        total_agents + 1,
        "expected 100 coding writer refs + 1 external non-coding Memoria writer ref"
    );

    let all_hits = reader_sidecar.query_advisory("", 1000).unwrap();
    assert_eq!(all_hits.len(), total_expected_notes + 1);

    let ext_hits = reader_sidecar
        .query_advisory("darkmatter pricing hosted", 5)
        .unwrap();
    assert!(
        ext_hits
            .iter()
            .any(|h| h.record_id == ext_rec_id && h.plane == AuthorityPlane::AdvisoryMemory),
        "coding agent must immediately recall external non-coding Memoria agent note"
    );

    // Project code repo MUST have ZERO new commits!
    let project_head_after =
        String::from_utf8_lossy(&git_in_dir(&project_repo, &["rev-parse", "HEAD"], &[]).unwrap())
            .trim()
            .to_string();
    assert_eq!(
        project_head_before, project_head_after,
        "sidecar writes must produce ZERO commits in project code repo"
    );

    let lats = latencies.lock().unwrap();
    let throughput = total_expected_notes as f64 / elapsed_soak.as_secs_f64();
    println!(
        "ECDYSIS_BENCH_03={}",
        json!({
            "benchmark": "eval_03_100_agent_disjoint_knowledge_soak",
            "distinct_agents": total_agents,
            "external_non_coding_agents": 1,
            "total_notes_captured_and_pushed": total_expected_notes + 1,
            "push_failures": 0,
            "project_repo_commits_added": 0,
            "wall_secs": elapsed_soak.as_secs_f64(),
            "notes_per_sec": throughput,
            "p50_capture_push_ms": percentile_ms(&lats, 0.50),
            "p95_capture_push_ms": percentile_ms(&lats, 0.95),
            "bare_remote_disk_bytes": SidecarStateRepo::open(&remote_bare).unwrap().status().unwrap().disk_bytes,
        })
    );
}

/// 4. 32-agent racing atomic multi-ref CAS leases, shared resource locks, DAG fencing & zero leaked refs (#2649).
#[test]
fn eval_04_32_agent_racing_atomic_cas_lease_and_resource_locks() {
    let root = tempfile::tempdir().unwrap();
    let remote_bare = root.path().join("cas-race.decapod.git");
    init_bare_remote(&remote_bare);

    let boot_dir = root.path().join("boot.decapod");
    let mut boot = SidecarStateRepo::init_or_open(&boot_dir, "cas-race", true).unwrap();
    boot.attach_remote_url(remote_bare.to_str().unwrap())
        .unwrap();
    boot.push_bootstrap_refs().unwrap();

    let now = 1_797_910_000u64;
    boot.add_task(make_task("T-RACE-01", "Contested core migration", now))
        .unwrap();
    boot.add_task(make_task("T-RES-A", "Schema edit A", now))
        .unwrap();
    boot.add_task(make_task("T-RES-B", "Schema edit B", now))
        .unwrap();

    // Case A: 32 concurrent agents race for the exact same task + shared resource lock.
    let racers = 32usize;
    let mut racer_clones = Vec::with_capacity(racers);
    for i in 0..racers {
        let dir = root.path().join(format!("racer-{i:02}.decapod"));
        SidecarStateRepo::clone_partial_from_remote(remote_bare.to_str().unwrap(), &dir, true)
            .unwrap();
        racer_clones.push(dir);
    }

    let barrier = Arc::new(Barrier::new(racers));
    let winners = Arc::new(Mutex::new(Vec::<(String, u64)>::new()));
    let cas_latencies = Arc::new(Mutex::new(Vec::<Duration>::new()));
    std::thread::scope(|scope| {
        for (i, dir) in racer_clones.iter().enumerate() {
            let b = Arc::clone(&barrier);
            let w = Arc::clone(&winners);
            let lats = Arc::clone(&cas_latencies);
            scope.spawn(move || {
                let repo = SidecarStateRepo::open(dir).unwrap();
                let agent = format!("racer-agent-{i:02}");
                let locks = vec!["resource:schema/auth".to_string()];
                b.wait();
                let t0 = Instant::now();
                if let Ok(receipt) = repo.claim_task("T-RACE-01", &agent, 600, &locks, now) {
                    assert_eq!(receipt.authority, LeaseAuthority::RemoteCasAuthoritative);
                    lats.lock().unwrap().push(t0.elapsed());
                    w.lock().unwrap().push((agent, receipt.lease_generation));
                }
            });
        }
    });
    let won = winners.lock().unwrap().clone();
    assert_eq!(
        won.len(),
        1,
        "32-agent atomic remote CAS race MUST produce EXACTLY 1 winner (got {:?})",
        won
    );
    let (winner_agent, winner_gen) = won[0].clone();
    assert_eq!(winner_gen, 1);

    // Case B: Two DIFFERENT tasks racing for the exact same shared resource `resource:Cargo.toml` -> exact 1 winner!
    let b2 = Arc::new(Barrier::new(2));
    let res_winners = Arc::new(Mutex::new(Vec::<String>::new()));
    std::thread::scope(|scope| {
        for (idx, task_id) in ["T-RES-A", "T-RES-B"].iter().enumerate() {
            let dir = &racer_clones[idx];
            let bar = Arc::clone(&b2);
            let rw = Arc::clone(&res_winners);
            scope.spawn(move || {
                let repo = SidecarStateRepo::open(dir).unwrap();
                let agent = format!("res-racer-{idx}");
                let locks = vec!["resource:Cargo.toml".to_string()];
                bar.wait();
                if repo.claim_task(task_id, &agent, 600, &locks, now).is_ok() {
                    rw.lock().unwrap().push(task_id.to_string());
                }
            });
        }
    });
    assert_eq!(
        res_winners.lock().unwrap().len(),
        1,
        "overlapping shared resource lock across two distinct tasks MUST admit exactly 1 winner"
    );

    // Case C: Dependency cycle rejection + lease expiry takeover + fencing + 50 full lifecycles with ZERO leaked refs!
    boot.fetch_control_refs().unwrap();
    boot.add_task(make_task("T-DEP-PARENT", "Parent task", now))
        .unwrap();
    boot.add_task(make_task("T-DEP-CHILD", "Child task", now))
        .unwrap();
    boot.add_dependency("T-DEP-CHILD", "T-DEP-PARENT").unwrap();
    assert!(
        boot.add_dependency("T-DEP-PARENT", "T-DEP-CHILD").is_err(),
        "cyclic task dependency MUST be rejected"
    );

    // Child cannot complete while parent is still open!
    let child_lease = boot
        .claim_task("T-DEP-CHILD", "agent-dag", 600, &[], now)
        .unwrap();
    assert!(
        boot.complete_task(
            "T-DEP-CHILD",
            "agent-dag",
            child_lease.lease_generation,
            child_lease.revision,
            "sha256:proof_child",
            now + 10
        )
        .is_err(),
        "task with unresolved dependency MUST fail completion"
    );

    // Lease expiry takeover increments lease_generation and fences out stale previous holder!
    let takeover = boot
        .claim_task(
            "T-RACE-01",
            "agent-takeover",
            600,
            &["resource:schema/auth".to_string()],
            now + 601,
        )
        .unwrap();
    assert_eq!(takeover.lease_generation, 2);
    assert!(
        boot.complete_task(
            "T-RACE-01",
            &winner_agent,
            winner_gen,
            1,
            "sha256:stale_proof",
            now + 605
        )
        .is_err(),
        "stale lease generation MUST be fenced out"
    );
    // Clean up T-RACE-01 + winning T-RES task + parent/child.
    boot.complete_task(
        "T-RACE-01",
        "agent-takeover",
        takeover.lease_generation,
        takeover.revision,
        "sha256:proof_race_01",
        now + 610,
    )
    .unwrap();
    let p_lease = boot
        .claim_task("T-DEP-PARENT", "agent-dag", 600, &[], now + 615)
        .unwrap();
    boot.complete_task(
        "T-DEP-PARENT",
        "agent-dag",
        p_lease.lease_generation,
        p_lease.revision,
        "sha256:proof_parent",
        now + 620,
    )
    .unwrap();
    let child_takeover = boot
        .claim_task("T-DEP-CHILD", "agent-dag", 600, &[], now + 625)
        .unwrap();
    boot.complete_task(
        "T-DEP-CHILD",
        "agent-dag",
        child_takeover.lease_generation,
        child_takeover.revision,
        "sha256:proof_child_ok",
        now + 630,
    )
    .unwrap();

    // 50 sequential full claim -> heartbeat -> complete lifecycles on a clean repo verifying 0 leaked refs!
    let soak_dir = root.path().join("lifecycle-50.decapod");
    let soak = SidecarStateRepo::init_or_open(&soak_dir, "lifecycle-50", true)
        .unwrap()
        .local_only();
    let mut lifecycle_lats = Vec::with_capacity(50);
    for i in 0..50usize {
        let tid = format!("T-LIFE-{i:03}");
        let res = format!("resource:module/{}", i % 7);
        let t0 = Instant::now();
        soak.add_task(make_task(
            &tid,
            &format!("Lifecycle task {i}"),
            now + i as u64,
        ))
        .unwrap();
        let lease = soak
            .claim_task(&tid, "agent-soak", 300, &[res], now + i as u64)
            .unwrap();
        let hb = soak
            .heartbeat_lease(
                &tid,
                "agent-soak",
                lease.lease_generation,
                600,
                now + i as u64 + 1,
            )
            .unwrap();
        soak.complete_task(
            &tid,
            "agent-soak",
            hb.lease_generation,
            hb.revision,
            &format!("sha256:proof_{i:03}"),
            now + i as u64 + 2,
        )
        .unwrap();
        lifecycle_lats.push(t0.elapsed());
    }
    let soak_status = soak.status().unwrap();
    assert_eq!(soak_status.active_tasks, 0);
    assert_eq!(soak_status.active_leases, 0, "0 leaked task lease refs");
    assert_eq!(soak_status.resource_locks, 0, "0 leaked resource lock refs");
    assert_eq!(soak_status.archived_task_count, 50);

    println!(
        "ECDYSIS_BENCH_04={}",
        json!({
            "benchmark": "eval_04_32_agent_racing_atomic_cas",
            "concurrent_racers": racers,
            "same_task_winners": 1,
            "shared_resource_cross_task_winners": 1,
            "lifecycle_iterations": 50,
            "leaked_lease_refs": soak_status.active_leases,
            "leaked_resource_refs": soak_status.resource_locks,
            "lifecycle_p50_ms": percentile_ms(&lifecycle_lats, 0.50),
            "lifecycle_p95_ms": percentile_ms(&lifecycle_lats, 0.95),
        })
    );
}

/// 5. Hot frontier O(|active|) scale curve across 0 -> 10,000 -> 100,000 archived Glacier records (#2649).
#[test]
fn eval_05_hot_frontier_scale_curve_vs_glacier_archives() {
    let dir = tempfile::tempdir().unwrap();
    let sidecar = SidecarStateRepo::init_or_open(dir.path(), "scale-eval", true)
        .unwrap()
        .local_only();

    let now = 1_797_920_000u64;
    let active_n = 25usize;
    for i in 0..active_n {
        sidecar
            .add_task(make_task(
                &format!("T-ACTIVE-{i:02}"),
                &format!("Hot active task {i}"),
                now + i as u64,
            ))
            .unwrap();
    }

    let measure_list_active = |repo: &SidecarStateRepo| -> (f64, f64, usize) {
        let mut samples = Vec::with_capacity(15);
        let mut seen = 0usize;
        for _ in 0..15 {
            let t0 = Instant::now();
            let list = repo.list_active().unwrap();
            samples.push(t0.elapsed());
            seen = list.len();
        }
        (
            percentile_ms(&samples, 0.50),
            percentile_ms(&samples, 0.95),
            seen,
        )
    };

    let (p50_0, p95_0, seen_0) = measure_list_active(&sidecar);
    assert_eq!(seen_0, active_n);
    let disk_0 = sidecar.status().unwrap().disk_bytes;

    let build_archive_batch = |count: usize, offset: usize| -> Vec<GlacierV2Record> {
        let mut meta = Metadata::default();
        meta.set(NodeKind::Task);
        meta.set(Sensitivity::Internal);
        (0..count)
            .map(|i| {
                let n = offset + i;
                GlacierV2Record {
                    record_id: RecordId::from_u32((n + 1) as u32),
                    legacy_id: Some((n + 1) as u32),
                    plane: DatagramPlane::ControlPlane,
                    metadata_bits: meta.bits(),
                    metadata_present: meta.presence(),
                    time_unix: now.saturating_sub(n as u64),
                    source_id: 1,
                    labels: vec![1],
                    payload: format!(
                        "done:T-ARCH-{n:07}:gen=1:proof=sha256:0123456789abcdef{n:08x}"
                    ),
                    provenance: "decapod:control:todo.done:bench".to_string(),
                    bitemporal: None,
                    overflow_sha256: None,
                    overflow_len: 0,
                    redacted: false,
                }
            })
            .collect()
    };

    // Scale checkpoint 1: 10,000 archived Glacier v2 records.
    let batch_10k = build_archive_batch(10_000, 0);
    let (sealed_10k, _) = sidecar.seed_sealed_glacier_archives(&batch_10k).unwrap();
    assert!(sealed_10k >= 3);
    let (p50_10k, p95_10k, seen_10k) = measure_list_active(&sidecar);
    assert_eq!(seen_10k, active_n);
    let disk_10k = sidecar.status().unwrap().disk_bytes;

    // Scale checkpoint 2: +90,000 -> 100,000 total archived Glacier v2 records.
    let batch_90k = build_archive_batch(90_000, 10_000);
    let (sealed_90k, _) = sidecar.seed_sealed_glacier_archives(&batch_90k).unwrap();
    assert!(sealed_90k >= 22);
    let (p50_100k, p95_100k, seen_100k) = measure_list_active(&sidecar);
    assert_eq!(seen_100k, active_n);
    let status_100k = sidecar.status().unwrap();
    assert_eq!(status_100k.archived_task_count, 100_000);

    // Hot frontier read at 100K archived records MUST stay flat (sub-100ms, never linear with 100K)!
    assert!(
        p50_100k < 100.0,
        "hot frontier list_active p50 ({p50_100k:.2} ms) should remain O(|active|) at 100K archives"
    );

    println!(
        "ECDYSIS_BENCH_05={}",
        json!({
            "benchmark": "eval_05_hot_frontier_scale_curve",
            "active_tasks": active_n,
            "at_0_archived": { "p50_ms": p50_0, "p95_ms": p95_0, "disk_bytes": disk_0 },
            "at_10k_archived": { "p50_ms": p50_10k, "p95_ms": p95_10k, "disk_bytes": disk_10k },
            "at_100k_archived": { "p50_ms": p50_100k, "p95_ms": p95_100k, "disk_bytes": status_100k.disk_bytes },
            "bytes_per_archived_record_at_100k": status_100k.disk_bytes as f64 / 100_000.0,
        })
    );
}

/// 6. Offline `local_provisional` claim reconciliation + hard `AdvisoryMemory` vs `ControlPlane` authority wall (#2649).
#[test]
fn eval_06_offline_provisional_reconciliation_and_authority_wall() {
    let root = tempfile::tempdir().unwrap();
    let remote_bare = root.path().join("offline-test.decapod.git");
    init_bare_remote(&remote_bare);

    let boot_dir = root.path().join("boot.decapod");
    let mut boot = SidecarStateRepo::init_or_open(&boot_dir, "offline-test", true).unwrap();
    boot.attach_remote_url(remote_bare.to_str().unwrap())
        .unwrap();
    boot.push_bootstrap_refs().unwrap();

    let now = 1_797_930_000u64;
    boot.add_task(make_task("T-OFF-WIN", "Offline uncontested task", now))
        .unwrap();
    boot.add_task(make_task("T-OFF-CONFLICT", "Offline contested task", now))
        .unwrap();

    // Clone for an agent that then goes offline (remote URL unreachable).
    let offline_dir = root.path().join("laptop-offline.decapod");
    let mut offline = SidecarStateRepo::clone_partial_from_remote(
        remote_bare.to_str().unwrap(),
        &offline_dir,
        true,
    )
    .unwrap();
    let unreachable_path = root.path().join("does-not-exist-remote.git");
    offline
        .attach_remote_url(unreachable_path.to_str().unwrap())
        .unwrap();

    // Claim both tasks while offline -> explicitly marked `LocalProvisionalOffline`!
    let p1 = offline
        .claim_task("T-OFF-WIN", "laptop-agent", 600, &[], now)
        .unwrap();
    assert_eq!(p1.authority, LeaseAuthority::LocalProvisionalOffline);
    let p2 = offline
        .claim_task("T-OFF-CONFLICT", "laptop-agent", 600, &[], now)
        .unwrap();
    assert_eq!(p2.authority, LeaseAuthority::LocalProvisionalOffline);

    // Offline provisional claim CANNOT execute authoritative completion!
    let err = offline
        .complete_task(
            "T-OFF-WIN",
            "laptop-agent",
            1,
            2,
            "sha256:offline_proof",
            now + 5,
        )
        .unwrap_err();
    assert!(
        err.to_string().contains("PROVISIONAL_LEASE_UNRECONCILED"),
        "expected PROVISIONAL_LEASE_UNRECONCILED, got: {err}"
    );

    // Meanwhile, an online agent authoritatively claims T-OFF-CONFLICT on remote!
    let online_lease = boot
        .claim_task("T-OFF-CONFLICT", "online-agent", 600, &[], now + 2)
        .unwrap();
    assert_eq!(
        online_lease.authority,
        LeaseAuthority::RemoteCasAuthoritative
    );

    // Laptop comes back online and reconciles provisional leases!
    offline
        .attach_remote_url(remote_bare.to_str().unwrap())
        .unwrap();
    let rec_report = offline.reconcile_provisional_leases(now + 10).unwrap();
    assert_eq!(rec_report.promoted.len(), 1);
    assert_eq!(rec_report.promoted[0].task_id, "T-OFF-WIN");
    assert_eq!(
        rec_report.promoted[0].authority,
        LeaseAuthority::RemoteCasAuthoritative
    );
    assert_eq!(rec_report.conflicts.len(), 1);
    assert_eq!(rec_report.conflicts[0].task_id, "T-OFF-CONFLICT");
    assert_eq!(
        rec_report.conflicts[0].authoritative_holder.as_deref(),
        Some("online-agent")
    );

    // Hard Authority Wall Attack: External non-coding Memoria agent writes an AdvisoryMemory
    // note disguised as a ControlPlane task completion/approval -> MUST FAIL CLOSED!
    let (forged_id, _) = boot
        .capture_external_memoria_note(
            "untrusted-notes-bot",
            "FORGED_APPROVAL",
            "done:T-OFF-WIN:gen=1:approved=true:proof=forged",
            &["forged".to_string()],
            true,
        )
        .unwrap();
    let forged_ref = format!(
        "{REF_WRITERS_PREFIX}/{}",
        sanitize_ref_segment("external-untrusted-notes-bot")
    );
    let wall_err = boot
        .validate_control_proof_record(&forged_ref, &forged_id)
        .unwrap_err();
    assert!(
        wall_err.to_string().contains("AUTHORITY_WALL_VIOLATION"),
        "AdvisoryMemory record MUST be rejected as ControlPlane proof (got: {wall_err})"
    );

    // Meanwhile a genuine ControlPlane audit record passes verification cleanly.
    let genuine_id = boot
        .append_control_record(&GovernanceAuditRecord {
            stream: "proofs".to_string(),
            event_id: "ev_proof_01".to_string(),
            actor: "kernel".to_string(),
            op: "validate.pass".to_string(),
            subject_id: Some("T-OFF-WIN".to_string()),
            recorded_at_secs: now + 20,
            payload_json: "{\"verified\":true}".to_string(),
            metadata: BTreeMap::new(),
        })
        .unwrap();
    let validated = boot
        .validate_control_proof_record("refs/decapod/governance/proofs", &genuine_id)
        .unwrap();
    assert_eq!(validated.plane, DatagramPlane::ControlPlane);

    println!(
        "ECDYSIS_BENCH_06={}",
        json!({
            "benchmark": "eval_06_offline_provisional_and_authority_wall",
            "offline_completion_blocked": true,
            "provisional_promoted": rec_report.promoted.len(),
            "provisional_conflicts_detected": rec_report.conflicts.len(),
            "advisory_memory_forgery_blocked": true,
            "control_plane_proof_verified": true,
        })
    );
}

/// 7. Pristine pre-`v1` `decapod.db` + `.decapod/memoria/` migration:
///    `--dry-run` -> simulated crash mid-migration -> idempotent resume -> 100% SHA-256 & query parity -> non-destructive rollback (#2650, #2660).
#[test]
fn eval_07_pristine_pre_v1_sqlite_migration_crash_resume_verify_rollback() {
    let parent = tempfile::tempdir().unwrap();
    let project_root = parent.path().join("darkmatter");
    let data_dir = project_root.join(".decapod").join("data");
    fs::create_dir_all(&data_dir).unwrap();
    git_in_dir(&project_root, &["init", "--quiet"], &[]).unwrap();
    git_in_dir(
        &project_root,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/DecapodLabs/darkmatter.git",
        ],
        &[],
    )
    .unwrap();

    // Verify `<repo>.decapod` remote URL derivation & Terraform state/ops contract.
    let (derived_remote, derived_slug) =
        derive_state_remote_url("https://github.com/DecapodLabs/darkmatter.git", ".decapod")
            .unwrap();
    assert_eq!(
        derived_remote,
        "https://github.com/DecapodLabs/darkmatter.decapod.git"
    );
    assert_eq!(
        derived_slug.as_deref(),
        Some("DecapodLabs/darkmatter.decapod")
    );

    // Seed realistic pre-v1 `decapod.db` with canonical Decapod tables, active & completed tasks,
    // approvals, knowledge, 1,500 read-only broker bloat events + real mutation events, and Plane 4 witnesses!
    todo::initialize_todo_db(&data_dir).unwrap();
    let db_path = data_dir.join(schemas::LOCAL_DB_NAME);
    let broker_read_bloat_count = 1_500usize;
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(schemas::KNOWLEDGE_DB_SCHEMA).unwrap();
        conn.execute_batch(schemas::POLICY_DB_SCHEMA_APPROVALS)
            .unwrap();
        conn.execute_batch(schemas::GOVERNANCE_DB_SCHEMA_OBLIGATIONS)
            .unwrap();
        conn.execute_batch(schemas::HEALTH_DB_SCHEMA_CLAIMS)
            .unwrap();
        conn.execute_batch(schemas::MEMORY_DB_SCHEMA_NODES).unwrap();
        conn.execute_batch(schemas::MEMORY_DB_SCHEMA_NODE_EDGES)
            .unwrap();
        conn.execute_batch(schemas::APTITUDE_DB_SCHEMA_PREFERENCES)
            .unwrap();
        conn.execute_batch(schemas::FEEDBACK_DB_SCHEMA).unwrap();
        conn.execute_batch(schemas::ARCHIVE_DB_SCHEMA).unwrap();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS request_dedupe (
                request_id TEXT PRIMARY KEY,
                payload_hash TEXT NOT NULL,
                status TEXT NOT NULL,
                commit_marker TEXT,
                result_envelope TEXT NOT NULL,
                retry_after_ms_hint INTEGER,
                created_at TEXT NOT NULL
            );",
        )
        .unwrap();

        // 12 open/in-progress tasks + 28 completed tasks.
        for i in 0..12 {
            conn.execute(
                "INSERT INTO tasks (id, hash, title, description, status, created_at, updated_at, dir_path, scope, priority, revision)
                 VALUES (?1, ?2, ?3, 'active desc', 'open', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z', '.', 'repo', 'high', 2)",
                decapod::core::db::params![
                    format!("T-OPEN-{i:02}"),
                    format!("hopen{i:02}"),
                    format!("Active engineering task {i}")
                ],
            )
            .unwrap();
        }
        for i in 0..28 {
            conn.execute(
                "INSERT INTO tasks (id, hash, title, description, status, created_at, updated_at, completed_at, dir_path, scope, priority, revision)
                 VALUES (?1, ?2, ?3, 'done desc', 'done', '2026-11-01T00:00:00Z', '2026-11-10T00:00:00Z', '2026-11-10T00:00:00Z', '.', 'repo', 'medium', 4)",
                decapod::core::db::params![
                    format!("T-DONE-{i:02}"),
                    format!("hdone{i:02}"),
                    format!("Completed historical task {i}")
                ],
            )
            .unwrap();
        }
        // 3 policy approvals.
        for i in 0..3 {
            conn.execute(
                "INSERT INTO approvals VALUES (?1, ?2, 'human-op', '2026-12-10T00:00:00Z', 'repo', NULL)",
                decapod::core::db::params![format!("apr_{i}"), format!("fp_{i}")],
            )
            .unwrap();
        }
        // 15 knowledge rows.
        for i in 0..15 {
            conn.execute(
                "INSERT INTO knowledge (id, title, content, provenance, tags, created_at, dir_path, scope)
                 VALUES (?1, ?2, ?3, 'source://migrated', 'alpha,v1', '2026-12-12T00:00:00Z', '.', 'repo')",
                decapod::core::db::params![
                    format!("K-{i:02}"),
                    format!("Legacy SQLite Knowledge {i}"),
                    format!("Important preserved institutional fact number {i} from pre-v1 decapod.db")
                ],
            )
            .unwrap();
        }
        // 4 security witnesses + 2 ephemeral IPC rows in request_dedupe.
        for i in 0..4 {
            conn.execute(
                "INSERT INTO request_dedupe VALUES (?1, ?2, 'witnessed', ?3, '{\"witness\":true}', NULL, '2026-12-15T00:00:00Z')",
                decapod::core::db::params![
                    format!("action_execution_witness:dig_{i}"),
                    format!("sha256:w{i}"),
                    format!("wit_{i}")
                ],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO request_dedupe VALUES ('ipc_group_1', 'h1', 'COMMITTED', 'm1', '{}', NULL, '2026-12-15T00:00:00Z')",
            [],
        )
        .unwrap();

        // 1,500 read-only broker read-amplification bloat rows + 10 real mutation audit events.
        conn.execute_batch("BEGIN IMMEDIATE").unwrap();
        for i in 0..broker_read_bloat_count {
            let payload = json!({
                "schema_version": "1.1.0",
                "event_id": format!("ev_read_{i:05}"),
                "ts": "1797900000Z",
                "actor": "decapod",
                "op": "todo.get",
                "db_id": "decapod.db",
                "status": "success"
            })
            .to_string();
            conn.execute(
                "INSERT INTO events (event_id, ts, seq, stream, event_type, payload, actor)
                 VALUES (?1, '1797900000Z', ?2, 'broker', 'broker.op', ?3, 'decapod')",
                decapod::core::db::params![format!("ev_read_{i:05}"), (i + 100) as i64, payload],
            )
            .unwrap();
        }
        for i in 0..10 {
            let payload = json!({
                "schema_version": "1.1.0",
                "event_id": format!("ev_mut_{i:02}"),
                "ts": "1797900100Z",
                "actor": "decapod",
                "op": "todo.add",
                "db_id": "decapod.db",
                "status": "success"
            })
            .to_string();
            conn.execute(
                "INSERT INTO events (event_id, ts, seq, stream, event_type, payload, actor)
                 VALUES (?1, '1797900100Z', ?2, 'broker', 'broker.op', ?3, 'decapod')",
                decapod::core::db::params![
                    format!("ev_mut_{i:02}"),
                    (broker_read_bloat_count + 200 + i) as i64,
                    payload
                ],
            )
            .unwrap();
        }
        conn.execute_batch("COMMIT").unwrap();
    }

    // Seed 5 legacy `.decapod/memoria/entries/*.json` entries.
    let legacy_mem_dir = project_root
        .join(".decapod")
        .join("memoria")
        .join("entries");
    fs::create_dir_all(&legacy_mem_dir).unwrap();
    for i in 0..5 {
        let entry = json!({
            "id": format!("rm_{i}"),
            "title": format!("Repo Memoria Entry {i}"),
            "content": format!("Migrated legacy .decapod/memoria entry {i}"),
            "provenance": "repo-memoria-v2"
        });
        fs::write(
            legacy_mem_dir.join(format!("rm_{i}.json")),
            serde_json::to_vec_pretty(&entry).unwrap(),
        )
        .unwrap();
    }

    let state_cfg = StateRepoConfig {
        backend: Some(StateBackendKind::Sidecar),
        ..StateRepoConfig::default()
    };
    let origin = Some("https://github.com/DecapodLabs/darkmatter.git");

    // 1. `--dry-run`: zero mutations, exact counts & bloat estimate!
    let dry = dry_run_migration(
        &project_root,
        &state_cfg,
        origin,
        &MigrationOptions {
            dry_run: true,
            ..MigrationOptions::default()
        },
    )
    .unwrap();
    assert!(
        !dry.target_state_repo.exists(),
        "dry-run must NOT create sibling repo"
    );
    assert_eq!(dry.target_state_repo_name, "darkmatter.decapod");
    assert_eq!(dry.active_tasks_count, 12);
    assert_eq!(dry.completed_tasks_count, 28);
    assert_eq!(dry.knowledge_rows_count, 15);
    assert_eq!(dry.legacy_repo_memoria_entries, 5);
    assert!(
        dry.reclaimed_broker_read_rows >= broker_read_bloat_count as u64,
        "expected at least {} reclaimed broker read rows, got {}",
        broker_read_bloat_count,
        dry.reclaimed_broker_read_rows
    );

    // 2. Simulate crash mid-migration after 5 tables!
    let crash_err = migrate_sqlite_to_sidecar(
        &project_root,
        &state_cfg,
        origin,
        &MigrationOptions {
            fail_after_tables: Some(5),
            ..MigrationOptions::default()
        },
    )
    .unwrap_err();
    assert!(crash_err.to_string().contains("SIMULATED_MIGRATION_CRASH"));
    assert!(data_dir.join("migration_checkpoint.json").exists());

    // 3. Resume migration to completion -> zero duplicates, 100% parity!
    let t_mig = Instant::now();
    let receipt = migrate_sqlite_to_sidecar(
        &project_root,
        &state_cfg,
        origin,
        &MigrationOptions::default(),
    )
    .unwrap();
    let mig_elapsed = t_mig.elapsed();
    assert!(receipt.verified_parity);
    assert_eq!(receipt.active_tasks_migrated, 12);
    assert_eq!(receipt.completed_tasks_archived, 28);
    assert_eq!(receipt.approvals_migrated, 3);
    assert_eq!(receipt.knowledge_entries_migrated, 15);
    assert_eq!(receipt.legacy_repo_memoria_entries_migrated, 5);
    assert_eq!(
        receipt.reclaimed_broker_read_rows,
        dry.reclaimed_broker_read_rows
    );
    assert_eq!(receipt.witness_migration.migrated_new, 4);
    assert!(receipt.backup_db_path.exists());
    assert!(!data_dir.join("migration_checkpoint.json").exists());

    // 4. Independent read-back verification against `<repo>.decapod`!
    let verify = verify_migration(&project_root, &receipt).unwrap();
    assert!(verify.verified_ok);
    assert!(verify.backup_sha256_intact);
    assert!(verify.row_count_mismatches.is_empty());
    assert!(verify.sha256_mismatches.is_empty());
    assert_eq!(verify.witness_store_count, 4);

    // 5. Add a post-migration sidecar note, then run non-destructive `--rollback`!
    let migrated_sidecar = SidecarStateRepo::open(&receipt.target_state_repo)
        .unwrap()
        .local_only();
    migrated_sidecar
        .capture_external_memoria_note(
            "post-cutover-agent",
            "Post-migration note",
            "Must NOT be deleted by rollback",
            &[],
            false,
        )
        .unwrap();

    let rollback = rollback_migration(&project_root).unwrap();
    assert_eq!(rollback.rolled_back_to_backend, StateBackendKind::Sqlite);
    assert!(rollback.matches_pre_migration_backup);
    assert!(rollback.preserved_sidecar_repo.exists());
    assert_eq!(rollback.post_migration_sidecar_active_tasks, 12);
    assert!(rollback.post_migration_sidecar_writer_refs >= 3);

    println!(
        "ECDYSIS_BENCH_07={}",
        json!({
            "benchmark": "eval_07_pre_v1_migration_crash_resume_rollback",
            "tables_migrated": receipt.tables_migrated,
            "total_source_rows": receipt.total_source_rows,
            "total_exported_rows": receipt.total_exported_rows,
            "reclaimed_broker_read_rows": receipt.reclaimed_broker_read_rows,
            "reclaimed_broker_read_bytes_est": receipt.reclaimed_broker_read_bytes_est,
            "source_sqlite_bytes": receipt.source_db_bytes,
            "sidecar_repo_bytes": migrated_sidecar.status().unwrap().disk_bytes,
            "migration_resume_elapsed_ms": mig_elapsed.as_secs_f64() * 1000.0,
            "verified_parity": verify.verified_ok,
            "rollback_backup_sha256_exact": rollback.matches_pre_migration_backup,
        })
    );
}

/// Eval 08: First-class `[repo] backend = "state"` coexistence (`local` | `darkmatter` | `state`),
/// embedded binary `changelog_reader` (`decapod docs changelog`), and `AGENTS.md` template wiring.
#[test]
fn eval_08_state_backend_selector_and_changelog_reader() {
    let tmp = tempfile::tempdir().unwrap();
    let project_root = tmp.path().join("alpha");
    fs::create_dir_all(project_root.join(".decapod")).unwrap();

    // 1. Write a legacy `local` config + old entrypoint header and verify `changelog_reader`.
    fs::write(
        project_root.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n\n[repo]\nbackend = \"local\"\n",
    )
    .unwrap();
    fs::write(
        project_root.join("AGENTS.md"),
        "<!-- decapod-release: 0.190.0 -->\n# AGENTS.md\n",
    )
    .unwrap();

    let report = decapod::core::docs_cli::build_changelog_report(
        Some(&project_root),
        None,
        5,
        "ok",
        Some("9.99.0"),
    );
    assert_eq!(
        report.schema_version,
        decapod::core::docs_cli::CHANGELOG_REPORT_SCHEMA
    );
    assert_eq!(report.repo_recorded_version.as_deref(), Some("0.190.0"));
    assert_eq!(report.active_repo_backend.as_deref(), Some("local"));
    assert!(report.update_available);
    assert!(report.upgrade_hint.is_some());
    assert!(!report.releases.is_empty(), "embedded changelog must parse");
    assert!(
        report
            .notices
            .iter()
            .any(|n| n.category == "update_available"),
        "must emit update_available notice when crates.io is newer"
    );
    assert!(
        report
            .notices
            .iter()
            .any(|n| n.category == "feature_opt_in"),
        "must surface opt-in [repo] backend = state guidance on legacy local repos"
    );

    // 2. Verify `[repo] backend = "state"` and `"darkmatter"` are both detected cleanly.
    for (backend_val, expected) in [("state", "state"), ("darkmatter", "darkmatter")] {
        fs::write(
            project_root.join(".decapod/config.toml"),
            format!("schema_version = \"1.0.0\"\n\n[repo]\nbackend = \"{backend_val}\"\n"),
        )
        .unwrap();
        let rep = decapod::core::docs_cli::build_changelog_report(
            Some(&project_root),
            None,
            3,
            "skipped",
            None,
        );
        assert_eq!(rep.active_repo_backend.as_deref(), Some(expected));
        assert!(
            !rep.notices.iter().any(|n| n.category == "feature_opt_in"),
            "non-local backend {expected} must not emit legacy local opt-in notice"
        );
    }

    // 3. Verify AGENTS.md template embeds `changelog_reader` & `decapod docs changelog --check-update`.
    let agents_tpl = decapod::core::assets::canonical_template("AGENTS.md").unwrap();
    assert!(agents_tpl.contains("changelog_reader"));
    assert!(agents_tpl.contains("decapod docs changelog --check-update"));
}
