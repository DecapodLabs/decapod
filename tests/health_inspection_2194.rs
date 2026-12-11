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
