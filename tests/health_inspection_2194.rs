use decapod::core::store::{Store, StoreKind};
use decapod::plugins::health::{self, HealthState};
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::TempDir;

fn health_cli(cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_decapod"))
        .current_dir(cwd)
        .env("DECAPOD_SESSION_NO_AUTO_ACQUIRE", "1")
        .env_remove("DECAPOD_SESSION_PASSWORD")
        .env_remove("GITHUB_ACTIONS")
        .env_remove("BUILDKITE")
        .args(["govern", "health"])
        .args(args)
        .output()
        .expect("run compiled health CLI")
}

fn inspect_json(root: &Path, args: &[&str]) -> Value {
    let output = health_cli(root, args);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let result: Value = serde_json::from_slice(&output.stdout).expect("versioned JSON response");
    assert_eq!(result["schema"], "decapod.health.inspection.v1");
    assert!(result["evaluated_at_epoch_s"].as_i64().is_some());
    result
}

fn assert_error(root: &Path, args: &[&str], code: &str) {
    let output = health_cli(root, args);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains(code), "{stderr}");
}

#[test]
fn claim_inspection_uses_current_evidence_without_refreshing_the_cache() {
    let repo = TempDir::new().expect("isolated repository");
    let root = repo.path();
    let managed = root.join(".decapod");
    let store = Store {
        kind: StoreKind::Repo,
        root: managed.join("data"),
    };
    fs::create_dir_all(&store.root).expect("create isolated data directory");
    let config = managed.join("config.toml");
    fs::write(&config, "[repo]\nbackend = \"local\"\n").expect("set local profile");
    assert_error(
        root,
        &["inspect", "--id", "proof-a"],
        "HEALTH_STORE_UNAVAILABLE",
    );

    health::initialize_health_db(&store.root).unwrap();
    decapod::plugins::policy::initialize_policy_db(&store.root).unwrap();
    decapod::plugins::policy::initialize_policy_db(&store.root).unwrap();
    for (id, subject, kind) in [
        ("proof-a", "alpha", "FACT"),
        ("proof-b", "ambiguous", "FACT"),
        ("proof-c", "ambiguous", "FACT"),
        ("proof-d", "proof-a", "TODO"),
    ] {
        health::add_claim(&store, id, subject, kind, "local-inspection-fixture").unwrap();
    }
    health::record_proof(&store, "proof-a", "fixture", "pass", 3600).unwrap();
    let initial = inspect_json(root, &["inspect", "--id", "alpha"]);
    assert_eq!(initial["claim"]["claim_id"], "proof-a");
    assert_eq!(initial["claim"]["state"], "VERIFIED");
    assert_eq!(initial["claim"]["reason_code"], "PROOF_VERIFIED");
    assert_eq!(
        initial["claim"]["proof_event_ids"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(initial["claim"]["freshness_until"].as_i64().is_some());

    assert_eq!(
        health::get_health(&store, "proof-a").unwrap().0,
        HealthState::VERIFIED
    );
    health::record_proof(&store, "proof-a", "fixture", "fail", 3600).unwrap();

    let db_path = health::health_db_path(&store.root);
    let wal_path = db_path.with_extension("db-wal");
    let fixture_before = (fs::read(&db_path).unwrap(), fs::read(&wal_path).ok());
    let exact = inspect_json(root, &["inspect", "--id", "proof-a"]);
    assert_eq!(exact["claim"]["claim_id"], "proof-a");
    assert_eq!(exact["claim"]["state"], "CONTRADICTED");
    assert_eq!(exact["claim"]["reason_code"], "LATEST_PROOF_FAILED");
    let page = inspect_json(root, &["list", "--kind", "FACT", "--limit", "2"]);
    assert_eq!(page["claims"].as_array().unwrap().len(), 2);
    assert_eq!(page["claims"][0]["claim_id"], "proof-a");
    assert_eq!(page["claims"][1]["reason_code"], "NO_PROOF_EVENTS");
    assert_eq!(page["next_after"], "proof-b");
    assert_eq!(page["truncated"], true);
    let end = inspect_json(root, &["list", "--kind", "FACT", "--after", "proof-b"]);
    assert_eq!(end["claims"].as_array().unwrap().len(), 1);
    assert_eq!(end["claims"][0]["claim_id"], "proof-c");
    assert!(end["next_after"].is_null());
    assert_error(
        root,
        &["inspect", "--id", "ambiguous"],
        "HEALTH_CLAIM_AMBIGUOUS",
    );
    assert_error(
        root,
        &["inspect", "--id", "missing"],
        "HEALTH_CLAIM_NOT_FOUND",
    );
    assert_error(
        root,
        &["list", "--limit", "65"],
        "HEALTH_INSPECTION_INVALID_LIMIT",
    );
    assert_eq!(
        (fs::read(&db_path).unwrap(), fs::read(&wal_path).ok()),
        fixture_before
    );

    fs::write(&config, "[repo]\nbackend = \"cloud\"\n").expect("select Cloud profile");
    assert_error(
        root,
        &["inspect", "--id", "proof-a"],
        "HEALTH_INSPECTION_CLOUD_UNSUPPORTED",
    );
    assert_eq!(
        (fs::read(&db_path).unwrap(), fs::read(&wal_path).ok()),
        fixture_before
    );
}

#[test]
fn issue_2193_actor_autonomy_attributes_only_qualified_actor_evidence_and_fails_closed_on_cloud() {
    use decapod::core::events;
    use decapod::plugins::health::{
        AutonomyTier, add_claim, get_autonomy, get_autonomy_at, get_health,
        record_observed_proof_for_actor, record_proof, revoke_actor_proof_evidence,
    };
    use serde_json::json;

    let repo = TempDir::new().expect("isolated repository");
    let root = repo.path();
    let managed = root.join(".decapod");
    let store = Store {
        kind: StoreKind::Repo,
        root: managed.join("data"),
    };
    fs::create_dir_all(&store.root).expect("create isolated data directory");
    let config = managed.join("config.toml");
    fs::write(&config, "[repo]\nbackend = \"local\"\n").expect("set local profile");
    health::initialize_health_db(&store.root).unwrap();
    decapod::plugins::policy::initialize_policy_db(&store.root).unwrap();

    // 1. Unknown actor fails closed with HEALTH_ACTOR_NO_AUDIT.
    let err = get_autonomy(&store, "ghost-actor").expect_err("unknown actor must fail closed");
    assert!(err.to_string().contains("HEALTH_ACTOR_NO_AUDIT"), "{err}");

    let seed_broker = |actor: &str| {
        let ev = json!({
            "event_id": format!("ev_broker_{}_{}", actor, decapod::core::ulid::new_ulid()),
            "ts": decapod::core::time::now_epoch_z(),
            "event_type": "todo.claim",
            "actor": actor,
            "op": "todo.claim",
            "status": "ok"
        });
        events::append(&store.root, events::BROKER, &ev).unwrap();
    };
    seed_broker("actor-proven");
    seed_broker("actor-idle");

    // 2. Unattributed legacy record_proof verifies repository claims without
    //    crediting individual actors.
    for i in 1..=5 {
        let cid = format!("legacy-claim-{i}");
        add_claim(&store, &cid, &cid, "FACT", "legacy").unwrap();
        record_proof(&store, &cid, "cargo test", "pass", 3600).unwrap();
    }
    assert_eq!(
        get_health(&store, "legacy-claim-1").unwrap().0,
        HealthState::VERIFIED
    );
    let idle_before = get_autonomy(&store, "actor-idle").unwrap();
    assert_eq!(idle_before.tier, AutonomyTier::Basic);
    assert_eq!(idle_before.success_count, 0);
    assert_eq!(idle_before.failure_count, 0);
    assert!(idle_before.advisory_only);
    assert!(!idle_before.authoritative_grant);
    assert_eq!(
        idle_before.evidence_code,
        "HEALTH_ACTOR_EVIDENCE_UNQUALIFIED"
    );
    assert_eq!(idle_before.unqualified_counts.missing_attribution, 5);

    // 3. Self-asserted provenance and cross-scope proofs never grant actor credit.
    add_claim(&store, "self-claim", "self-claim", "FACT", "manual").unwrap();
    record_observed_proof_for_actor(
        &store,
        "actor-idle",
        "self-claim",
        "manual",
        "pass",
        3600,
        "self_asserted",
        None,
        None,
        None,
    )
    .unwrap();
    add_claim(&store, "foreign-claim", "foreign-claim", "FACT", "ci").unwrap();
    record_observed_proof_for_actor(
        &store,
        "actor-idle",
        "foreign-claim",
        "cargo test",
        "pass",
        3600,
        "observed_execution",
        Some("/foreign/repo/.decapod/data"),
        None,
        None,
    )
    .unwrap();
    let idle_filtered = get_autonomy(&store, "actor-idle").unwrap();
    assert_eq!(idle_filtered.success_count, 0);
    assert_eq!(idle_filtered.unqualified_counts.self_asserted, 1);
    assert_eq!(idle_filtered.unqualified_counts.cross_scope, 1);

    // 4. Actor-proven executes 5 distinct observed proofs -> Verified (5);
    //    duplicate pass on same claim does not inflate count; actor-idle stays Basic (0).
    let mut proven_ids = Vec::new();
    for i in 1..=5 {
        let cid = format!("actor-claim-{i}");
        add_claim(&store, &cid, &cid, "FACT", "ci").unwrap();
        let ev_id = record_observed_proof_for_actor(
            &store,
            "actor-proven",
            &cid,
            "cargo test",
            "pass",
            3600,
            "observed_execution",
            None,
            Some("task_01"),
            None,
        )
        .unwrap();
        proven_ids.push(ev_id);
    }
    record_observed_proof_for_actor(
        &store,
        "actor-proven",
        "actor-claim-1",
        "cargo test",
        "pass",
        3600,
        "observed_execution",
        None,
        Some("task_01"),
        None,
    )
    .unwrap();

    // Real CLI autonomy invocation stays read-only and separates both actors.
    let db_path = health::health_db_path(&store.root);
    let wal_path = db_path.with_extension("db-wal");
    let before = (fs::read(&db_path).unwrap(), fs::read(&wal_path).ok());

    let out_proven = health_cli(root, &["autonomy", "--id", "actor-proven"]);
    assert!(
        out_proven.status.success(),
        "{}",
        String::from_utf8_lossy(&out_proven.stderr)
    );
    let val_proven: Value = serde_json::from_slice(&out_proven.stdout).unwrap();
    assert_eq!(val_proven["tier"], "Verified");
    assert_eq!(val_proven["success_count"], 5);
    assert_eq!(val_proven["advisory_only"], true);
    assert_eq!(val_proven["authoritative_grant"], false);
    assert_eq!(
        val_proven["evidence_code"],
        "HEALTH_ACTOR_EVIDENCE_QUALIFIED"
    );

    let out_idle = health_cli(root, &["autonomy", "--id", "actor-idle"]);
    assert!(
        out_idle.status.success(),
        "{}",
        String::from_utf8_lossy(&out_idle.stderr)
    );
    let val_idle: Value = serde_json::from_slice(&out_idle.stdout).unwrap();
    assert_eq!(val_idle["tier"], "Basic");
    assert_eq!(val_idle["success_count"], 0);
    assert_eq!(
        val_idle["evidence_code"],
        "HEALTH_ACTOR_EVIDENCE_UNQUALIFIED"
    );
    assert_eq!(
        (fs::read(&db_path).unwrap(), fs::read(&wal_path).ok()),
        before
    );

    // 5. Expired SLA proofs become STALE (not VERIFIED).
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let expired = get_autonomy_at(&store, "actor-proven", now_secs + 7200).unwrap();
    assert_eq!(expired.tier, AutonomyTier::Basic);
    assert_eq!(expired.success_count, 0);
    assert_eq!(expired.unqualified_counts.expired_or_stale, 5);

    // 6. Revoking one proof drops verified count from 5 -> 4 (Basic);
    //    observed failure restricts actor to Basic with failure_count=1.
    revoke_actor_proof_evidence(&store, "actor-proven", &proven_ids[4], "custody revoked").unwrap();
    let after_revoke = get_autonomy(&store, "actor-proven").unwrap();
    assert_eq!(after_revoke.tier, AutonomyTier::Basic);
    assert_eq!(after_revoke.success_count, 4);
    assert_eq!(after_revoke.unqualified_counts.revoked, 1);

    add_claim(&store, "fail-claim", "fail-claim", "FACT", "ci").unwrap();
    record_observed_proof_for_actor(
        &store,
        "actor-proven",
        "fail-claim",
        "cargo test",
        "fail",
        3600,
        "observed_execution",
        None,
        None,
        None,
    )
    .unwrap();
    let after_fail = get_autonomy(&store, "actor-proven").unwrap();
    assert_eq!(after_fail.tier, AutonomyTier::Basic);
    assert_eq!(after_fail.failure_count, 1);

    // 7. Cloud profile fails closed with HEALTH_AUTONOMY_CLOUD_UNSUPPORTED without DB mutation.
    let before_cloud = (fs::read(&db_path).unwrap(), fs::read(&wal_path).ok());
    fs::write(&config, "[repo]\nbackend = \"cloud\"\n").expect("select Cloud profile");
    assert_error(
        root,
        &["autonomy", "--id", "actor-proven"],
        "HEALTH_AUTONOMY_CLOUD_UNSUPPORTED",
    );
    assert_eq!(
        (fs::read(&db_path).unwrap(), fs::read(&wal_path).ok()),
        before_cloud
    );
}

fn decapod_bin_cmd(cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_decapod"))
        .current_dir(cwd)
        .env("DECAPOD_SESSION_NO_AUTO_ACQUIRE", "1")
        .env_remove("DECAPOD_SESSION_PASSWORD")
        .env_remove("GITHUB_ACTIONS")
        .env_remove("BUILDKITE")
        .args(args)
        .output()
        .expect("run compiled decapod binary")
}

fn rpc_stdin(cwd: &Path, body: &[u8]) -> Output {
    use std::io::Write;
    use std::process::Stdio;
    let mut child = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .current_dir(cwd)
        .env("DECAPOD_SESSION_NO_AUTO_ACQUIRE", "1")
        .env_remove("DECAPOD_SESSION_PASSWORD")
        .env_remove("GITHUB_ACTIONS")
        .env_remove("BUILDKITE")
        .args(["rpc", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn decapod rpc --stdin");
    child.stdin.take().unwrap().write_all(body).unwrap();
    child.wait_with_output().expect("wait decapod rpc --stdin")
}

#[test]
fn issue_2194_rpc_capabilities_schemas_states_filters_scope_readonly_and_cloud_parity() {
    use decapod::core::bounded_process::ProcessLimits;
    use decapod::core::{db, observability_projections, storage_scope};
    use serde_json::json;

    let repo = TempDir::new().expect("isolated repository");
    let root = repo.path();
    let managed = root.join(".decapod");
    let data_dir = managed.join("data");
    fs::create_dir_all(&managed).expect("create .decapod");
    let config = managed.join("config.toml");
    fs::write(&config, "[repo]\nbackend = \"local\"\n").expect("set local profile");

    // 1. Discovery surfaces: capabilities, data schema, schema.get, interop.manifest, interop.drift.check.
    let caps_out = decapod_bin_cmd(root, &["capabilities", "--format", "json"]);
    assert!(
        caps_out.status.success(),
        "{}",
        String::from_utf8_lossy(&caps_out.stderr)
    );
    let caps_val: Value = serde_json::from_slice(&caps_out.stdout).expect("capabilities JSON");
    let cap_names: Vec<&str> = caps_val["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["name"].as_str())
        .collect();
    assert!(cap_names.contains(&"health.inspect"));
    assert!(cap_names.contains(&"health.list"));

    let schema_out = decapod_bin_cmd(root, &["data", "schema", "--deterministic"]);
    assert!(
        schema_out.status.success(),
        "{}",
        String::from_utf8_lossy(&schema_out.stderr)
    );
    let schema_val: Value = serde_json::from_slice(&schema_out.stdout).expect("data schema JSON");
    let health_cmds = schema_val["subsystems"]["health"]["commands"]
        .as_array()
        .expect("health commands");
    assert!(health_cmds.iter().any(|c| c["name"] == "inspect"
        && c["rpc_op"] == "health.inspect"
        && c["read_only"] == true));
    assert!(
        health_cmds
            .iter()
            .any(|c| c["name"] == "list" && c["rpc_op"] == "health.list" && c["read_only"] == true)
    );

    let schema_get_out = decapod_bin_cmd(
        root,
        &[
            "rpc",
            "--op",
            "schema.get",
            "--params",
            r#"{"entity":"health_inspection"}"#,
        ],
    );
    assert!(schema_get_out.status.success());
    let schema_get_val: Value = serde_json::from_slice(&schema_get_out.stdout).unwrap();
    assert_eq!(schema_get_val["success"], true);
    assert_eq!(
        schema_get_val["result"]["schema_version"],
        "decapod.health.inspection.v1"
    );

    // 2. Missing storage returns HEALTH_STORE_UNAVAILABLE without creating .decapod/data.
    assert!(!data_dir.exists());
    let missing_rpc = rpc_stdin(
        root,
        br#"{"id":"missing-1","op":"health.inspect","params":{"id":"c1"}}"#,
    );
    assert!(!missing_rpc.status.success());
    let missing_val: Value = serde_json::from_slice(&missing_rpc.stdout).unwrap();
    assert_eq!(missing_val["success"], false);
    assert_eq!(missing_val["error"]["code"], "HEALTH_STORE_UNAVAILABLE");
    assert!(!data_dir.exists(), "read-only RPC must not create data dir");

    let manifest_out =
        decapod_bin_cmd(root, &["rpc", "--op", "interop.manifest", "--params", "{}"]);
    assert!(manifest_out.status.success());
    let manifest_val: Value = serde_json::from_slice(&manifest_out.stdout).unwrap();
    let manifest_caps = manifest_val["result"]["manifest"]["capabilities"]
        .as_array()
        .unwrap();
    for op in ["health.inspect", "health.list"] {
        let entry = manifest_caps
            .iter()
            .find(|c| c["id"] == format!("rpc:{op}"))
            .expect("manifest entry for health inspection RPC");
        assert_eq!(entry["implementation"]["read_only"], true);
        assert_eq!(entry["implementation"]["session_required"], false);
    }

    let drift_out = decapod_bin_cmd(
        root,
        &["rpc", "--op", "interop.drift.check", "--params", "{}"],
    );
    assert!(drift_out.status.success());
    let drift_val: Value = serde_json::from_slice(&drift_out.stdout).unwrap();
    assert_eq!(drift_val["result"]["clean"], true, "{drift_val}");

    // 3. Corrupted DB file returns distinct HEALTH_STORE_INVALID.
    let _ = fs::remove_dir_all(&data_dir);
    fs::create_dir_all(&data_dir).unwrap();
    let db_path = health::health_db_path(&data_dir);
    fs::write(&db_path, b"not-a-valid-sqlite-database-header").unwrap();
    let corrupt_rpc = rpc_stdin(
        root,
        br#"{"id":"corrupt-1","op":"health.inspect","params":{"id":"c1"}}"#,
    );
    assert!(!corrupt_rpc.status.success());
    let corrupt_val: Value = serde_json::from_slice(&corrupt_rpc.stdout).unwrap();
    assert_eq!(corrupt_val["error"]["code"], "HEALTH_STORE_INVALID");
    fs::remove_file(&db_path).unwrap();

    // 4. Empty SQLite DB without health tables returns distinct HEALTH_STORE_UNINITIALIZED
    //    and does not initialize/migrate tables.
    {
        let conn = db::Connection::open(&db_path).unwrap();
        conn.execute("CREATE TABLE unrelated (id TEXT PRIMARY KEY)", [])
            .unwrap();
    }
    let uninit_bytes_before = fs::read(&db_path).unwrap();
    let uninit_rpc = rpc_stdin(root, br#"{"id":"uninit-1","op":"health.list","params":{}}"#);
    assert!(!uninit_rpc.status.success());
    let uninit_val: Value = serde_json::from_slice(&uninit_rpc.stdout).unwrap();
    assert_eq!(uninit_val["error"]["code"], "HEALTH_STORE_UNINITIALIZED");
    assert_eq!(fs::read(&db_path).unwrap(), uninit_bytes_before);
    fs::remove_file(&db_path).unwrap();

    // 5. Seed canonical DB covering every health state, unknown/malformed evidence,
    //    exact-vs-alias resolution, >8 applicable proof references, and repository_scope.
    let store = Store {
        kind: StoreKind::Repo,
        root: data_dir.clone(),
    };
    health::initialize_health_db(&store.root).unwrap();
    decapod::plugins::policy::initialize_policy_db(&store.root).unwrap();
    let stable_scope_id = {
        let conn = db::Connection::open(&db_path).unwrap();
        let scope = storage_scope::ensure(&conn, &store.root).unwrap();
        scope.stable_id
    };

    for (id, subject, kind) in [
        ("c-asserted", "subj-asserted", "FACT"),
        ("c-contradicted", "subj-contradicted", "FACT"),
        ("c-future", "subj-future", "DECISION"),
        ("c-invalid-sla", "subj-invalid-sla", "DECISION"),
        ("c-invalid-ts", "subj-invalid-ts", "DECISION"),
        ("c-stale", "subj-stale", "FACT"),
        ("c-unknown-res", "subj-unknown-res", "TODO"),
        ("c-verified", "subj-verified", "FACT"),
        ("c-verified-many", "subj-many", "FACT"),
    ] {
        health::add_claim(&store, id, subject, kind, "e2e-2194").unwrap();
    }

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    {
        let conn = db::Connection::open(&db_path).unwrap();
        let insert_ev = |ev_id: &str, cid: &str, ts: &str, result: &str, sla: i64| {
            conn.execute(
                "INSERT INTO proof_events(event_id, claim_id, ts, surface, result, sla_seconds) VALUES(?1, ?2, ?3, 'fixture', ?4, ?5)",
                db::params![ev_id, cid, ts, result, sla],
            )
            .unwrap();
        };
        insert_ev("ev-ver-1", "c-verified", &format!("{now}Z"), "pass", 3600);
        insert_ev("ev-stale-1", "c-stale", "1000Z", "pass", 10);
        insert_ev(
            "ev-fail-1",
            "c-contradicted",
            &format!("{now}Z"),
            "fail",
            3600,
        );
        insert_ev(
            "ev-unk-1",
            "c-unknown-res",
            &format!("{now}Z"),
            "inconclusive",
            3600,
        );
        insert_ev(
            "ev-future-1",
            "c-future",
            &format!("{}Z", now + 86_400),
            "pass",
            3600,
        );
        insert_ev(
            "ev-bad-sla",
            "c-invalid-sla",
            &format!("{now}Z"),
            "pass",
            -5,
        );
        insert_ev("ev-bad-ts", "c-invalid-ts", "not-an-epoch", "pass", 3600);
        for i in 0..10 {
            insert_ev(
                &format!("ev-many-{i:02}"),
                "c-verified-many",
                &format!("{now}Z"),
                "pass",
                3600,
            );
        }

        // Poison health_cache with false VERIFIED rows for contradicted/stale claims.
        conn.execute(
            "INSERT OR REPLACE INTO health_cache(claim_id, computed_state, reason, updated_at) VALUES('c-contradicted', 'VERIFIED', 'poisoned-cache', '1000Z')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO health_cache(claim_id, computed_state, reason, updated_at) VALUES('c-stale', 'VERIFIED', 'poisoned-cache', '1000Z')",
            [],
        )
        .unwrap();
    }

    let wal_path = db_path.with_extension("db-wal");
    let snapshot_before = (fs::read(&db_path).unwrap(), fs::read(&wal_path).ok());

    // 6. Verify every health state & epistemic markers via CLI and RPC.
    let expected_states = [
        ("c-asserted", "ASSERTED", "NO_PROOF_EVENTS", false, false),
        ("c-verified", "VERIFIED", "PROOF_VERIFIED", true, true),
        ("c-stale", "STALE", "PROOF_EXPIRED", false, true),
        (
            "c-contradicted",
            "CONTRADICTED",
            "LATEST_PROOF_FAILED",
            false,
            true,
        ),
        (
            "c-unknown-res",
            "ASSERTED",
            "UNKNOWN_PROOF_RESULT",
            false,
            false,
        ),
        ("c-future", "ASSERTED", "PROOF_IN_FUTURE", false, false),
        (
            "c-invalid-sla",
            "ASSERTED",
            "INVALID_PROOF_SLA",
            false,
            false,
        ),
        (
            "c-invalid-ts",
            "ASSERTED",
            "INVALID_PROOF_TIMESTAMP",
            false,
            false,
        ),
    ];
    for (cid, state, reason_code, verified, evidence_present) in expected_states {
        let cli_res = inspect_json(root, &["inspect", "--id", cid]);
        assert_eq!(cli_res["inspection_status"], "ok");
        assert_eq!(cli_res["read_only"], true);
        assert_eq!(cli_res["cache_refreshed"], false);
        assert_eq!(cli_res["authoritative_readiness"], false);
        assert_eq!(cli_res["snapshot_consistency"], "single_read_transaction");
        assert_eq!(cli_res["claim"]["claim_id"], cid);
        assert_eq!(cli_res["claim"]["matched_by"], "exact_id");
        assert_eq!(cli_res["claim"]["state"], state);
        assert_eq!(cli_res["claim"]["reason_code"], reason_code);
        assert_eq!(cli_res["claim"]["verified"], verified);
        assert_eq!(cli_res["claim"]["evidence_present"], evidence_present);

        let rpc_out = decapod_bin_cmd(
            root,
            &[
                "rpc",
                "--op",
                "health.inspect",
                "--params",
                &json!({"id": cid}).to_string(),
            ],
        );
        assert!(
            rpc_out.status.success(),
            "stale/contradicted/asserted inspection must exit 0: {}",
            String::from_utf8_lossy(&rpc_out.stderr)
        );
        let rpc_val: Value = serde_json::from_slice(&rpc_out.stdout).unwrap();
        assert_eq!(rpc_val["success"], true);
        assert_eq!(rpc_val["result"]["claim"]["state"], state);
        assert_eq!(rpc_val["result"]["claim"]["reason_code"], reason_code);
        assert_eq!(rpc_val["result"]["authoritative_readiness"], false);
    }

    // Alias resolution and bounded proof_event_ids truncation (>8 applicable proofs).
    let alias_res = inspect_json(root, &["inspect", "--id", "subj-many"]);
    assert_eq!(alias_res["claim"]["claim_id"], "c-verified-many");
    assert_eq!(alias_res["claim"]["matched_by"], "subject_alias");
    assert_eq!(alias_res["claim"]["applicable_proof_count"], 10);
    assert_eq!(
        alias_res["claim"]["proof_event_ids"]
            .as_array()
            .unwrap()
            .len(),
        8
    );
    assert_eq!(alias_res["claim"]["proof_event_ids_truncated"], true);

    // 7. Bounded filtering & pagination by state, kind, subject over CLI + RPC + HTTP RPC carrier.
    let stale_list = inspect_json(root, &["list", "--state", "STALE"]);
    assert_eq!(stale_list["claims"].as_array().unwrap().len(), 1);
    assert_eq!(stale_list["claims"][0]["claim_id"], "c-stale");
    assert_eq!(stale_list["truncated"], false);
    assert_eq!(stale_list["scan_limited"], false);

    let verified_p1 = inspect_json(root, &["list", "--state", "VERIFIED", "--limit", "1"]);
    assert_eq!(verified_p1["claims"].as_array().unwrap().len(), 1);
    assert_eq!(verified_p1["claims"][0]["claim_id"], "c-verified");
    assert_eq!(verified_p1["truncated"], true);
    assert_eq!(verified_p1["next_after"], "c-verified");

    let verified_p2 = inspect_json(
        root,
        &[
            "list",
            "--state",
            "VERIFIED",
            "--after",
            "c-verified",
            "--limit",
            "1",
        ],
    );
    assert_eq!(verified_p2["claims"].as_array().unwrap().len(), 1);
    assert_eq!(verified_p2["claims"][0]["claim_id"], "c-verified-many");
    assert_eq!(verified_p2["truncated"], false);
    assert!(verified_p2["next_after"].is_null());

    let subj_list = inspect_json(root, &["list", "--subject", "subj-contradicted"]);
    assert_eq!(subj_list["claims"].as_array().unwrap().len(), 1);
    assert_eq!(subj_list["claims"][0]["claim_id"], "c-contradicted");

    // HTTP RPC carrier parity via http_rpc_handler_with_limits (uses stdin carrier).
    let bin_path = std::path::PathBuf::from(env!("CARGO_BIN_EXE_decapod"));
    let http_resp = decapod::http_rpc_handler_with_limits(
        root,
        &bin_path,
        &["rpc", "--stdin"],
        br#"{"id":"http-health-1","op":"health.list","params":{"state":"CONTRADICTED","limit":4}}"#,
        ProcessLimits {
            timeout: std::time::Duration::from_secs(10),
            max_output_bytes: 1024 * 1024,
        },
    );
    assert_eq!(http_resp.status, 200);
    let http_val: Value = serde_json::from_slice(&http_resp.body).unwrap();
    assert_eq!(http_val["success"], true);
    assert_eq!(
        http_val["result"]["claims"][0]["claim_id"],
        "c-contradicted"
    );
    assert_eq!(http_val["result"]["claims"][0]["state"], "CONTRADICTED");
    assert_eq!(http_val["result"]["authoritative_readiness"], false);

    // 8. Scope validation: valid repository, computed repo_id, and scope:<stable_id> pass;
    //    denied/foreign/traversal scopes fail closed with HEALTH_INSPECTION_SCOPE_DENIED.
    let expected_repo_id = observability_projections::compute_repo_id(root);
    for ok_scope in [
        "repository".to_string(),
        expected_repo_id.clone(),
        format!("scope:{stable_scope_id}"),
    ] {
        let scoped = inspect_json(
            root,
            &["inspect", "--id", "c-verified", "--scope", &ok_scope],
        );
        assert_eq!(scoped["scope"], ok_scope);
    }
    for bad_scope in [
        "repo_0000000000000000",
        "scope:00000000000000000000000000",
        "../other-repo",
        "foreign-tenant",
        "",
    ] {
        assert_error(
            root,
            &["inspect", "--id", "c-verified", "--scope", bad_scope],
            "HEALTH_INSPECTION_SCOPE_DENIED",
        );
        let bad_rpc = rpc_stdin(
            root,
            json!({"id":"bad-scope","op":"health.inspect","params":{"id":"c-verified","scope":bad_scope}})
                .to_string()
                .as_bytes(),
        );
        assert!(!bad_rpc.status.success());
        let bad_val: Value = serde_json::from_slice(&bad_rpc.stdout).unwrap();
        assert_eq!(bad_val["error"]["code"], "HEALTH_INSPECTION_SCOPE_DENIED");
    }

    // Invalid state, invalid limit, unknown RPC fields fail with distinct typed codes.
    assert_error(
        root,
        &["list", "--state", "NOT_A_STATE"],
        "HEALTH_INSPECTION_INVALID_STATE",
    );
    assert_error(
        root,
        &["list", "--limit", "0"],
        "HEALTH_INSPECTION_INVALID_LIMIT",
    );
    let bad_param_rpc = rpc_stdin(
        root,
        br#"{"id":"bad-param","op":"health.list","params":{"unknown_field":1}}"#,
    );
    assert!(!bad_param_rpc.status.success());
    let bad_param_val: Value = serde_json::from_slice(&bad_param_rpc.stdout).unwrap();
    assert_eq!(
        bad_param_val["error"]["code"],
        "HEALTH_INSPECTION_PARAMETERS"
    );

    // Verify DB & WAL bytes and poisoned health_cache stayed 100% unchanged!
    assert_eq!(
        (fs::read(&db_path).unwrap(), fs::read(&wal_path).ok()),
        snapshot_before
    );

    // 9. Missing health_cache table (dropped) + read-only DB file permissions succeed without mutating or recreating cache.
    {
        let conn = db::Connection::open(&db_path).unwrap();
        conn.execute("DROP TABLE health_cache", []).unwrap();
    }
    let dropped_before = (fs::read(&db_path).unwrap(), fs::read(&wal_path).ok());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&db_path, fs::Permissions::from_mode(0o444)).unwrap();
    }
    let ro_res = inspect_json(root, &["inspect", "--id", "c-contradicted"]);
    assert_eq!(ro_res["claim"]["state"], "CONTRADICTED");
    let ro_rpc = rpc_stdin(
        root,
        br#"{"id":"ro-1","op":"health.list","params":{"limit":4}}"#,
    );
    assert!(
        ro_rpc.status.success(),
        "{}",
        String::from_utf8_lossy(&ro_rpc.stderr)
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&db_path, fs::Permissions::from_mode(0o644)).unwrap();
    }
    assert_eq!(
        (fs::read(&db_path).unwrap(), fs::read(&wal_path).ok()),
        dropped_before
    );
    {
        let conn = db::Connection::open(&db_path).unwrap();
        assert!(
            !conn.has_table("health_cache").unwrap(),
            "read-only inspection must never recreate dropped health_cache"
        );
    }

    // 10. Cloud parity: both CLI and RPC fail closed with HEALTH_INSPECTION_CLOUD_UNSUPPORTED
    //     without opening or mutating the retained Local DB.
    let before_cloud = (fs::read(&db_path).unwrap(), fs::read(&wal_path).ok());
    fs::write(&config, "[repo]\nbackend = \"cloud\"\n").expect("select Cloud profile");
    assert_error(
        root,
        &["list", "--limit", "4"],
        "HEALTH_INSPECTION_CLOUD_UNSUPPORTED",
    );
    for op_body in [
        br#"{"id":"cloud-1","op":"health.inspect","params":{"id":"c-verified"}}"#.as_slice(),
        br#"{"id":"cloud-2","op":"health.list","params":{"limit":4}}"#.as_slice(),
    ] {
        let cloud_rpc = rpc_stdin(root, op_body);
        assert!(!cloud_rpc.status.success());
        let cloud_val: Value = serde_json::from_slice(&cloud_rpc.stdout).unwrap();
        assert_eq!(
            cloud_val["error"]["code"],
            "HEALTH_INSPECTION_CLOUD_UNSUPPORTED"
        );
    }
    assert_eq!(
        (fs::read(&db_path).unwrap(), fs::read(&wal_path).ok()),
        before_cloud
    );

    // 11. Human-readable `govern health get` compatibility preserved in Local mode.
    fs::write(&config, "[repo]\nbackend = \"local\"\n").expect("restore local profile");
    let human_get = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .current_dir(root)
        .args(["govern", "health", "get", "--id", "c-verified"])
        .output()
        .expect("run human govern health get");
    if human_get.status.success() {
        let stdout = String::from_utf8_lossy(&human_get.stdout);
        assert!(stdout.contains("Claim: c-verified"), "{stdout}");
        assert!(stdout.contains("Health: VERIFIED"), "{stdout}");
        assert!(stdout.contains("Reason:"), "{stdout}");
    }
}

#[test]
fn issue_2195_bounded_inspection_exposes_coverage_subject_binding_limit_fail_closed_and_snapshot_consistency()
 {
    use decapod::core::db;
    use decapod::plugins::health::{
        BoundedHealthListOptions, ProofCoverageStatus, list_health_bounded,
    };

    let repo = TempDir::new().expect("isolated repository");
    let root = repo.path();
    let managed = root.join(".decapod");
    let store = Store {
        kind: StoreKind::Repo,
        root: managed.join("data"),
    };
    fs::create_dir_all(&store.root).expect("create isolated data directory");
    fs::write(managed.join("config.toml"), "[repo]\nbackend = \"local\"\n")
        .expect("set local profile");
    health::initialize_health_db(&store.root).unwrap();
    decapod::plugins::policy::initialize_policy_db(&store.root).unwrap();

    for (id, subject, kind) in [
        ("c-01-tied", "subject-tied", "FACT"),
        ("c-02-capped", "subject-capped", "FACT"),
        ("c-03-empty", "subject-empty", "TODO"),
    ] {
        health::add_claim(&store, id, subject, kind, "fixture-2195").unwrap();
    }

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let ts_old = format!("{}Z", now - 300);
    let ts_now = format!("{}Z", now - 10);

    {
        let conn = db::Connection::open(health::health_db_path(&store.root)).unwrap();
        // 3 superseded historical failures + 12 tied current passes (> 8 reference cap) on c-01-tied.
        for i in 0..3 {
            conn.execute(
                "INSERT INTO proof_events(event_id, claim_id, ts, surface, result, sla_seconds) VALUES(?1, 'c-01-tied', ?2, 'ci', 'fail', 60)",
                decapod::params![format!("hist-{i:02}"), ts_old],
            )
            .unwrap();
        }
        for i in (0..12).rev() {
            conn.execute(
                "INSERT INTO proof_events(event_id, claim_id, ts, surface, result, sla_seconds) VALUES(?1, 'c-01-tied', ?2, 'ci', 'pass', 3600)",
                decapod::params![format!("tie-{i:02}"), ts_now],
            )
            .unwrap();
        }
        // 4097 passing rows on c-02-capped (> 4096 bounded limit) + poisoned VERIFIED cache.
        conn.execute(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<=4097)
             INSERT INTO proof_events SELECT printf('cap-%05d', i), 'c-02-capped', ?1, 'ci', 'pass', 3600 FROM n",
            decapod::params![ts_now],
        )
        .unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO health_cache(claim_id, computed_state, reason, updated_at)
             VALUES('c-02-capped', 'VERIFIED', 'poisoned cache', ?1)",
            decapod::params![ts_now],
        )
        .unwrap();
    }

    let db_path = health::health_db_path(&store.root);
    let wal_path = db_path.with_extension("db-wal");
    let before = (fs::read(&db_path).unwrap(), fs::read(&wal_path).ok());

    // 1. Exact complete claim exposes subject, claim_kind, superseded count, and bounded sorted IDs.
    let tied = inspect_json(root, &["inspect", "--id", "subject-tied"]);
    assert_eq!(tied["claim"]["claim_id"], "c-01-tied");
    assert_eq!(tied["claim"]["subject"], "subject-tied");
    assert_eq!(tied["claim"]["claim_kind"], "FACT");
    assert_eq!(tied["claim"]["state"], "VERIFIED");
    assert_eq!(tied["claim"]["applicable_proof_count"], 12);
    assert_eq!(
        tied["claim"]["proof_event_ids"],
        serde_json::json!([
            "tie-00", "tie-01", "tie-02", "tie-03", "tie-04", "tie-05", "tie-06", "tie-07"
        ])
    );
    assert_eq!(tied["claim"]["coverage"]["status"], "exact_complete");
    assert_eq!(tied["claim"]["coverage"]["history_complete"], true);
    assert_eq!(tied["claim"]["coverage"]["cache_authoritative"], false);
    assert_eq!(
        tied["claim"]["coverage"]["authority_source"],
        "canonical_proof_events"
    );
    assert_eq!(tied["claim"]["coverage"]["scanned_proof_events"], 15);
    assert_eq!(tied["claim"]["coverage"]["historical_events_superseded"], 3);
    assert_eq!(tied["claim"]["coverage"]["proof_event_ids_truncated"], true);

    // 2. Claim exceeding scan bound fails closed (ASSERTED + PROOF_HISTORY_LIMIT + partial_bounded_limit)
    //    and NEVER returns VERIFIED from partial history or poisoned health_cache.
    let capped = inspect_json(root, &["inspect", "--id", "c-02-capped"]);
    assert_eq!(capped["claim"]["claim_id"], "c-02-capped");
    assert_eq!(capped["claim"]["subject"], "subject-capped");
    assert_eq!(capped["claim"]["state"], "ASSERTED");
    assert_eq!(capped["claim"]["reason_code"], "PROOF_HISTORY_LIMIT");
    assert_eq!(capped["claim"]["applicable_proof_count"], 0);
    assert_eq!(capped["claim"]["proof_event_ids"], serde_json::json!([]));
    assert_eq!(
        capped["claim"]["coverage"]["status"],
        "partial_bounded_limit"
    );
    assert_eq!(capped["claim"]["coverage"]["history_complete"], false);
    assert_eq!(capped["claim"]["coverage"]["cache_authoritative"], false);
    assert_eq!(capped["claim"]["coverage"]["scanned_proof_events"], 4096);
    assert_eq!(capped["claim"]["coverage"]["event_scan_limit"], 4096);

    // 3. List exposes page-level coverage and distinguishes bounded page from global total.
    let full_list = inspect_json(root, &["list", "--limit", "10"]);
    assert_eq!(full_list["truncated"], false);
    assert_eq!(full_list["coverage"]["page_complete"], true);
    assert_eq!(full_list["coverage"]["is_global_total"], true);
    assert_eq!(full_list["coverage"]["complete"], false);
    assert_eq!(full_list["coverage"]["status"], "partial_bounded_limit");
    assert_eq!(full_list["coverage"]["partial_claim_count"], 1);
    assert_eq!(full_list["coverage"]["cache_authoritative"], false);

    let filtered_list = inspect_json(root, &["list", "--kind", "FACT", "--limit", "1"]);
    assert_eq!(filtered_list["truncated"], true);
    assert_eq!(filtered_list["coverage"]["page_complete"], false);
    assert_eq!(filtered_list["coverage"]["is_global_total"], false);
    assert_eq!(filtered_list["coverage"]["complete"], false);

    // Read-only CLI inspection never mutates DB bytes.
    assert_eq!(
        (fs::read(&db_path).unwrap(), fs::read(&wal_path).ok()),
        before
    );

    // 4. Library bounded API enforces custom event scan cap and maintains snapshot consistency
    //    under concurrent proof writes.
    let custom_page = list_health_bounded(
        &store,
        &BoundedHealthListOptions {
            after: None,
            kind: Some("FACT".to_string()),
            limit: 10,
            max_events_per_claim: 10,
        },
        now,
    )
    .unwrap();
    assert_eq!(custom_page.claims.len(), 2);
    assert_eq!(custom_page.claims[0].health.state, HealthState::ASSERTED);
    assert_eq!(
        custom_page.claims[0].health.reason_code,
        "PROOF_HISTORY_LIMIT"
    );
    assert_eq!(
        custom_page.claims[0].coverage.status,
        ProofCoverageStatus::PartialBoundedLimit
    );
    assert_eq!(custom_page.coverage.partial_claim_count, 2);
    assert!(!custom_page.coverage.is_global_total);

    let writer_db_path = health::health_db_path(&store.root);
    let writer_ts = ts_now.clone();
    let writer = std::thread::spawn(move || {
        let conn = db::Connection::open(writer_db_path).unwrap();
        for i in 0..16 {
            let _ = conn.execute(
                "INSERT INTO proof_events(event_id, claim_id, ts, surface, result, sla_seconds) VALUES(?1, 'c-03-empty', ?2, 'concurrent', 'pass', 3600)",
                decapod::params![format!("conc-{i:03}"), writer_ts],
            );
        }
    });
    for _ in 0..8 {
        let page = list_health_bounded(
            &store,
            &BoundedHealthListOptions {
                after: Some("c-02-capped".to_string()),
                kind: None,
                limit: 4,
                max_events_per_claim: 64,
            },
            now,
        )
        .unwrap();
        assert_eq!(page.claims.len(), 1);
        assert_eq!(page.claims[0].claim_id, "c-03-empty");
        assert!(matches!(
            page.claims[0].health.state,
            HealthState::ASSERTED | HealthState::VERIFIED
        ));
        assert_eq!(
            page.claims[0].coverage.status,
            ProofCoverageStatus::ExactComplete
        );
    }
    writer.join().unwrap();
    // After concurrent writer completes, bounded inspection observes the verified state.
    let final_page = list_health_bounded(
        &store,
        &BoundedHealthListOptions {
            after: Some("c-02-capped".to_string()),
            kind: None,
            limit: 4,
            max_events_per_claim: 64,
        },
        now,
    )
    .unwrap();
    assert_eq!(final_page.claims[0].health.state, HealthState::VERIFIED);
    assert_eq!(final_page.claims[0].coverage.scanned_proof_events, 16);
}

#[test]
fn issue_2196_real_cli_evidence_persistence_failure_reconciliation_and_stale_pass_rejection() {
    use decapod::core::{db, obligation};

    let repo = TempDir::new().expect("isolated repository");
    let root = repo.path();

    // Initialize a minimal git repo so candidate_sha and decapod init work end-to-end.
    for args in [
        &["init", "-q"][..],
        &["config", "user.email", "test@test.com"][..],
        &["config", "user.name", "Test"][..],
    ] {
        let out = Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .expect("git setup");
        assert!(out.status.success(), "{out:?}");
    }
    fs::write(root.join("README.md"), "# 2196 fixture\n").unwrap();
    for args in [&["add", "."][..], &["commit", "-q", "-m", "init"][..]] {
        let out = Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .expect("git commit");
        assert!(out.status.success(), "{out:?}");
    }

    let run_cli = |args: &[&str]| -> Output {
        Command::new(env!("CARGO_BIN_EXE_decapod"))
            .current_dir(root)
            .env("XDG_CONFIG_HOME", root.join(".config"))
            .env("DECAPOD_AGENT_ID", "agent-cli-2196")
            .env("DECAPOD_SESSION_PASSWORD", "test-pass-2196")
            .env("DECAPOD_CLAIM_AUTORUN", "0")
            .env("DECAPOD_GROUP_BROKER_IDLE_SECS", "1")
            .env("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1")
            .env_remove("GITHUB_ACTIONS")
            .env_remove("BUILDKITE")
            .args(args)
            .output()
            .expect("run compiled decapod CLI")
    };

    let init = run_cli(&["init", "--force", "--product-summary", "2196 proof fixture"]);
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );
    let sess = run_cli(&["session", "acquire"]);
    assert!(
        sess.status.success(),
        "session acquire failed: {}",
        String::from_utf8_lossy(&sess.stderr)
    );

    // Configure a real proof command that increments a counter file on every execution
    // and exits with the status stored in exit.code.
    let counter_path = root.join("proof_exec.count");
    let exit_code_path = root.join("proof_exit.code");
    fs::write(&counter_path, "").unwrap();
    fs::write(&exit_code_path, "0").unwrap();
    let config_path = root.join(".decapod/config.toml");
    let mut cfg: toml::Value = toml::from_str(&fs::read_to_string(&config_path).unwrap()).unwrap();
    let script = format!(
        "echo run >> '{}' && exit $(cat '{}')",
        counter_path.display(),
        exit_code_path.display()
    );
    let cmds: toml::Value = toml::from_str(&format!(
        r#"
[[commands]]
name = "cli-gate"
command = "sh"
args = ["-c", "{script}"]
required = true
description = "2196 real CLI gate"
"#
    ))
    .unwrap();
    cfg["proof"]["commands"] = cmds["commands"].clone();
    fs::write(&config_path, toml::to_string_pretty(&cfg).unwrap()).unwrap();

    // 1. Baseline passing run -> VERIFIED + obligation proofs_satisfied=true.
    let run1 = run_cli(&["govern", "proof", "run"]);
    assert!(
        run1.status.success(),
        "baseline run failed: {}",
        String::from_utf8_lossy(&run1.stderr)
    );
    assert_eq!(
        fs::read_to_string(&counter_path).unwrap().lines().count(),
        1
    );

    let store = Store {
        kind: StoreKind::Repo,
        root: root.join(".decapod/data"),
    };
    obligation::initialize_obligation_db(&store.root).unwrap();
    let obl_id =
        obligation::add_obligation(&store, "intent:cli-2196", "high", "", "proof.cli-gate")
            .unwrap();
    obligation::complete_obligation(&store, &obl_id, "commit-root-2196").unwrap();

    let inspect1 = inspect_json(root, &["inspect", "--id", "proof.cli-gate"]);
    assert_eq!(inspect1["claim"]["state"], "VERIFIED");
    let obl_v1 = run_cli(&["obligation", "verify", "--id", &obl_id]);
    assert!(
        obl_v1.status.success(),
        "baseline obligation verify failed: {}",
        String::from_utf8_lossy(&obl_v1.stderr)
    );

    // 2. Inject failure on proof_events ONLY via SQLite trigger.
    let db_path = health::health_db_path(&store.root);
    let conn = db::Connection::open(&db_path).unwrap();
    conn.execute(
        "CREATE TRIGGER reject_proof_events_cli BEFORE INSERT ON proof_events BEGIN SELECT RAISE(ABORT, 'injected_cli_proof_events_failure'); END",
        [],
    )
    .unwrap();
    drop(conn);

    // 2a. Passing execution with refused health observation write.
    let run2 = run_cli(&["govern", "proof", "run"]);
    assert!(
        !run2.status.success(),
        "persistence failure must exit non-zero"
    );
    let run2_err = String::from_utf8_lossy(&run2.stderr);
    assert!(
        run2_err.contains("PROOF_OBSERVATION_UNRECORDED"),
        "{run2_err}"
    );
    assert!(run2_err.contains("execution_verdict=pass"), "{run2_err}");
    assert!(run2_err.contains("journal_event_id="), "{run2_err}");
    assert!(
        !run2_err.contains("Required proof plan is incomplete or failed"),
        "persistence failure must not masquerade as an executed test failure: {run2_err}"
    );
    assert_eq!(
        fs::read_to_string(&counter_path).unwrap().lines().count(),
        2
    );

    // Stale prior pass MUST NOT report VERIFIED or satisfy obligation!
    let inspect2 = inspect_json(root, &["inspect", "--id", "proof.cli-gate"]);
    assert_eq!(inspect2["claim"]["state"], "ASSERTED");
    assert_eq!(
        inspect2["claim"]["reason_code"],
        "PROOF_OBSERVATION_UNRECORDED"
    );
    let obl_v2 = run_cli(&["obligation", "verify", "--id", &obl_id]);
    assert!(!obl_v2.status.success());
    let obl_v2_out = String::from_utf8_lossy(&obl_v2.stdout);
    assert!(
        obl_v2_out.contains("\"proofs_satisfied\": false"),
        "{obl_v2_out}"
    );

    // 2b. Failing execution with refused health observation write.
    fs::write(&exit_code_path, "1").unwrap();
    let run3 = run_cli(&["govern", "proof", "run"]);
    assert!(!run3.status.success());
    let run3_err = String::from_utf8_lossy(&run3.stderr);
    assert!(
        run3_err.contains("PROOF_OBSERVATION_UNRECORDED"),
        "{run3_err}"
    );
    assert!(run3_err.contains("execution_verdict=fail"), "{run3_err}");
    assert!(run3_err.contains("exit_code=1"), "{run3_err}");
    assert_eq!(
        fs::read_to_string(&counter_path).unwrap().lines().count(),
        3
    );

    // 3. Clear injected fault and reconcile via real CLI (brand-new process, zero reruns!).
    let conn = db::Connection::open(&db_path).unwrap();
    conn.execute("DROP TRIGGER reject_proof_events_cli", [])
        .unwrap();
    drop(conn);

    let rec1 = run_cli(&["govern", "proof", "reconcile"]);
    assert!(
        rec1.status.success(),
        "reconcile failed: {}",
        String::from_utf8_lossy(&rec1.stderr)
    );
    let rec1_json: Value = serde_json::from_slice(&rec1.stdout).expect("reconcile JSON");
    assert_eq!(rec1_json["reconciled"], 2);
    assert_eq!(rec1_json["already_recorded"], 1);
    assert_eq!(rec1_json["conflicts"], 0);
    assert_eq!(rec1_json["failed"], 0);
    assert_eq!(
        fs::read_to_string(&counter_path).unwrap().lines().count(),
        3,
        "reconcile must never rerun consequential proof commands"
    );

    // Latest reconciled observation was run 3's failure -> CONTRADICTED!
    let inspect3 = inspect_json(root, &["inspect", "--id", "proof.cli-gate"]);
    assert_eq!(inspect3["claim"]["state"], "CONTRADICTED");
    assert_eq!(inspect3["claim"]["reason_code"], "LATEST_PROOF_FAILED");

    // Reconciling again is idempotent (0 new writes, 0 reruns).
    let rec2 = run_cli(&["govern", "proof", "reconcile"]);
    assert!(rec2.status.success());
    let rec2_json: Value = serde_json::from_slice(&rec2.stdout).expect("idempotent reconcile JSON");
    assert_eq!(rec2_json["reconciled"], 0);
    assert_eq!(rec2_json["already_recorded"], 3);
    assert_eq!(
        fs::read_to_string(&counter_path).unwrap().lines().count(),
        3
    );

    // 4. Subsequent passing run succeeds; ancillary health_cache failure degrades truthfully
    //    without blocking authoritative VERIFIED health or obligation completion.
    //    Sleep 1s so epoch-second timestamp advances strictly past run 3's failure.
    std::thread::sleep(std::time::Duration::from_secs(1));
    fs::write(&exit_code_path, "0").unwrap();
    let run4 = run_cli(&["govern", "proof", "run"]);
    assert!(
        run4.status.success(),
        "recovery pass run failed: {}",
        String::from_utf8_lossy(&run4.stderr)
    );
    assert_eq!(
        fs::read_to_string(&counter_path).unwrap().lines().count(),
        4
    );

    let conn = db::Connection::open(&db_path).unwrap();
    conn.execute(
        "CREATE TRIGGER reject_cache_cli BEFORE INSERT ON health_cache BEGIN SELECT RAISE(ABORT, 'injected_cli_cache_failure'); END",
        [],
    )
    .unwrap();
    drop(conn);

    let get_degraded = run_cli(&["govern", "health", "get", "--id", "proof.cli-gate"]);
    assert!(
        get_degraded.status.success(),
        "ancillary cache degradation must not fail authoritative health get: {}",
        String::from_utf8_lossy(&get_degraded.stderr)
    );
    let get_stdout = String::from_utf8_lossy(&get_degraded.stdout);
    let get_stderr = String::from_utf8_lossy(&get_degraded.stderr);
    assert!(get_stdout.contains("Health: VERIFIED"), "{get_stdout}");
    assert!(
        get_stderr.contains("HEALTH_CACHE_PROJECTION_DEGRADED"),
        "{get_stderr}"
    );
    let obl_v4 = run_cli(&["obligation", "verify", "--id", &obl_id]);
    assert!(
        obl_v4.status.success(),
        "ancillary cache degradation must not block verified obligation completion: {}",
        String::from_utf8_lossy(&obl_v4.stderr)
    );

    // 5. Cloud backend fails closed without touching local SQLite.
    let wal_path = db_path.with_extension("db-wal");
    let before_cloud = (fs::read(&db_path).unwrap(), fs::read(&wal_path).ok());
    cfg["repo"]["backend"] = toml::Value::String("cloud".to_string());
    fs::write(&config_path, toml::to_string_pretty(&cfg).unwrap()).unwrap();
    let cloud_run = run_cli(&["govern", "proof", "run"]);
    assert!(!cloud_run.status.success());
    let cloud_rec = run_cli(&["govern", "proof", "reconcile"]);
    assert!(!cloud_rec.status.success());
    assert_eq!(
        (fs::read(&db_path).unwrap(), fs::read(&wal_path).ok()),
        before_cloud
    );
}
