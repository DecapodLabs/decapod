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
