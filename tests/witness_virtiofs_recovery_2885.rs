//! Regression and adversarial test suite for P0 DecapodLabs/decapod#2885:
//! - Plane 4 `witnesses.db` MUST use rollback-journal mode (`DELETE`, `synchronous=FULL`,
//!   advisory flock) rather than SQLite WAL/`-shm` shared-memory mmap across virtiofs mounts.
//! - `decapod system doctor check`, `decapod state status`, and `decapod data database inspect`
//!   MUST run real SQLite header + `PRAGMA quick_check` integrity checks and fail closed on
//!   a zeroed-page-0 / corrupted `witnesses.db` instead of reporting `[PASS]` or `0`.
//! - Governed CLI recovery (`decapod state witness {inspect,recover}` and
//!   `decapod data database {verify,recover}` in sidecar mode) MUST forensically quarantine
//!   corrupt bytes + SHA-256 receipt and cleanly reinitialize `witnesses.db` in `DELETE` mode.

use decapod::core::db::Connection;
use decapod::core::witness_store::{
    HostWitnessStore, WITNESS_DB_NAME, WitnessKind, WitnessRecord, WitnessStore,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::{self, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

fn decapod_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_decapod"))
}

fn sha256_prefixed(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

fn run_decapod(cwd: &Path, home: &Path, args: &[&str]) -> Output {
    Command::new(decapod_bin())
        .current_dir(cwd)
        .env("HOME", home)
        .env("DECAPOD_AGENT_ID", "test-agent-2885")
        .env("DECAPOD_SESSION_PASSWORD", "test-pass-2885")
        .args(args)
        .output()
        .expect("spawn decapod")
}

/// Initialize a synthetic sidecar-backed Git repository with a live Plane 4 `witnesses.db`.
/// Returns `(parent_tempdir, repo_root, sidecar_witness_db_path, home_dir)`.
fn setup_sidecar_repo_with_witnesses() -> (TempDir, PathBuf, PathBuf, PathBuf) {
    let parent = TempDir::new().expect("tempdir");
    let home = parent.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let repo_root = parent.path().join("demo-repo");
    fs::create_dir_all(&repo_root).unwrap();

    git(&repo_root, &["init", "-q", "-b", "main"]);
    git(&repo_root, &["config", "user.name", "Test User"]);
    git(
        &repo_root,
        &["config", "user.email", "test@example.invalid"],
    );
    fs::write(repo_root.join("README.md"), "# Demo Repo\n").unwrap();
    git(&repo_root, &["add", "README.md"]);
    git(&repo_root, &["commit", "-q", "-m", "initial commit"]);

    let init_out = run_decapod(&repo_root, &home, &["init", "--force"]);
    assert!(
        init_out.status.success(),
        "decapod init failed: stdout={} stderr={}",
        String::from_utf8_lossy(&init_out.stdout),
        String::from_utf8_lossy(&init_out.stderr)
    );

    // Ensure sidecar repo exists and populate Plane 4 witnesses.db with real records.
    let witness_db = parent
        .path()
        .join("demo-repo.decapod")
        .join(".local")
        .join(WITNESS_DB_NAME);
    let ws = HostWitnessStore::open_isolated(&witness_db).expect("open isolated witness store");
    for idx in 0..8 {
        let rec = WitnessRecord {
            kind: WitnessKind::AuthoringBinding,
            key: format!("wt-{idx}"),
            payload_hash: format!("sha256:{:064x}", idx + 1),
            status: "active".to_string(),
            commit_marker: "gen:1".to_string(),
            envelope_json: format!(r#"{{"worktree_id":"wt-{idx}","seq":{idx}}}"#),
            created_at: "2026-12-31T00:00:00Z".to_string(),
        };
        assert!(ws.put_if_absent(&rec).expect("insert witness"));
    }
    ws.upsert_workspace_custody("lease", "wt-0", r#"{"owner":"test-agent-2885"}"#)
        .expect("upsert custody");
    ws.write_host_meta("migration", "probe", r#"{"ok":true}"#)
        .expect("write host meta");

    (parent, repo_root, witness_db, home)
}

/// Overwrite bytes `0..4096` (page 0: SQLite header + sqlite_master root page) with zeroes,
/// preserving pages `1..N` exactly like the virtiofs WAL corruption forensic sample.
fn corrupt_page_zero(db_path: &Path) -> Vec<u8> {
    let original_len = fs::metadata(db_path).expect("db metadata").len();
    assert!(
        original_len >= 8192,
        "expected multi-page SQLite DB (>= 8192 bytes), got {original_len}"
    );
    let mut f = OpenOptions::new()
        .read(true)
        .write(true)
        .open(db_path)
        .expect("open db for page-0 corruption");
    f.seek(SeekFrom::Start(0)).unwrap();
    f.write_all(&[0u8; 4096]).unwrap();
    f.sync_all().unwrap();
    drop(f);
    fs::read(db_path).expect("read corrupted db bytes")
}

#[test]
fn t2885_host_witness_store_uses_rollback_delete_journal_and_no_shm_file() {
    let dir = TempDir::new().unwrap();
    let witness_db = dir.path().join(".local").join(WITNESS_DB_NAME);

    let ws = HostWitnessStore::open_isolated(&witness_db).expect("open witness store");
    let inserted = ws
        .put_if_absent(&WitnessRecord {
            kind: WitnessKind::ExecutionWitness,
            key: "exec-1".to_string(),
            payload_hash: "sha256:0001".to_string(),
            status: "committed".to_string(),
            commit_marker: "c1".to_string(),
            envelope_json: r#"{"ok":true}"#.to_string(),
            created_at: "2026-12-31T00:00:00Z".to_string(),
        })
        .expect("put witness");
    assert!(inserted);

    // Must operate in rollback-journal DELETE mode (never WAL) with zero -shm/-wal files.
    let conn = Connection::open(&witness_db).expect("open raw connection");
    let mode: String = conn
        .query_row("SELECT journal_mode FROM pragma_journal_mode", [], |r| {
            r.get(0)
        })
        .expect("query journal_mode");
    assert!(
        mode.eq_ignore_ascii_case("delete"),
        "Plane 4 witnesses.db must use rollback journal_mode=delete, never WAL (got '{mode}')"
    );
    let shm = PathBuf::from(format!("{}-shm", witness_db.display()));
    let wal = PathBuf::from(format!("{}-wal", witness_db.display()));
    assert!(
        !shm.exists(),
        "Plane 4 witnesses.db must never leave a -shm mmap file behind: {}",
        shm.display()
    );
    assert!(
        !wal.exists(),
        "Plane 4 witnesses.db must never leave a -wal file behind: {}",
        wal.display()
    );

    // Pre-existing WAL-mode witnesses.db created by older versions must migrate cleanly
    // to DELETE mode without losing data and without retaining -shm/-wal sidecars.
    conn.execute_batch("PRAGMA journal_mode = WAL;").unwrap();
    drop(conn);
    let ws_reopened = HostWitnessStore::open_isolated(&witness_db).expect("reopen witness store");
    assert_eq!(ws_reopened.count().unwrap(), 1);
    let conn2 = Connection::open(&witness_db).expect("reopen raw connection");
    let mode_after: String = conn2
        .query_row("SELECT journal_mode FROM pragma_journal_mode", [], |r| {
            r.get(0)
        })
        .expect("query journal_mode after migration");
    assert!(
        mode_after.eq_ignore_ascii_case("delete"),
        "reopening a legacy WAL witnesses.db must transition cleanly to DELETE mode (got '{mode_after}')"
    );
    assert!(!shm.exists(), "WAL->DELETE transition must clear -shm");
    assert!(!wal.exists(), "WAL->DELETE transition must clear -wal");
}

#[test]
fn t2885_zeroed_page0_witness_db_fails_doctor_state_status_and_inspect_explicitly() {
    let (_parent, repo_root, witness_db, home) = setup_sidecar_repo_with_witnesses();

    // Baseline healthy check passes cleanly.
    let status_ok = run_decapod(&repo_root, &home, &["state", "status", "--format", "json"]);
    assert!(
        status_ok.status.success(),
        "healthy state status must succeed: stderr={}",
        String::from_utf8_lossy(&status_ok.stderr)
    );
    let healthy_json: Value = serde_json::from_slice(&status_ok.stdout).expect("parse status json");
    assert_eq!(healthy_json["plane4_witness_count"], 8);
    assert_eq!(healthy_json["plane4_witness_health"], "healthy");

    // Simulate virtiofs page-0 zeroing while preserving pages 1..N.
    let corrupt_bytes = corrupt_page_zero(&witness_db);
    let corrupt_sha = sha256_prefixed(&corrupt_bytes);

    // 1. `decapod system doctor check` MUST FAIL loudly (never [PASS]).
    let doc_json_out = run_decapod(
        &repo_root,
        &home,
        &["system", "doctor", "check", "--format", "json"],
    );
    assert!(
        !doc_json_out.status.success(),
        "doctor check must fail closed on zeroed-page-0 witnesses.db; stdout={}",
        String::from_utf8_lossy(&doc_json_out.stdout)
    );
    let doc_report: Value =
        serde_json::from_slice(&doc_json_out.stdout).expect("parse doctor json");
    let sidecar_check = doc_report["checks"]
        .as_array()
        .expect("checks array")
        .iter()
        .find(|c| c["name"] == "DB: local-sidecar")
        .expect("DB: local-sidecar check present");
    assert_eq!(
        sidecar_check["status"], "fail",
        "doctor must mark DB: local-sidecar as fail on corrupt witnesses.db: {sidecar_check}"
    );
    let doc_msg = sidecar_check["message"].as_str().unwrap_or_default();
    assert!(
        doc_msg.contains("CORRUPT") && doc_msg.contains("WITNESS_DB_PAGE0_ZEROED"),
        "doctor message must report CORRUPT + WITNESS_DB_PAGE0_ZEROED, got: {doc_msg}"
    );

    // 2. `decapod state status` MUST fail closed and NEVER mask corruption as plane4_witness_count=0.
    let state_out = run_decapod(&repo_root, &home, &["state", "status", "--format", "json"]);
    assert!(
        !state_out.status.success(),
        "state status must fail closed on corrupt witnesses.db; stdout={}",
        String::from_utf8_lossy(&state_out.stdout)
    );
    let state_json: Value = serde_json::from_slice(&state_out.stdout).expect("parse state json");
    assert_eq!(state_json["plane4_witness_health"], "corrupt");
    assert!(
        state_json["plane4_witness_count"].is_null(),
        "corrupt witnesses.db must report plane4_witness_count=null, never 0: {state_json}"
    );
    assert_eq!(
        state_json["plane4_witness_integrity"]["reason_code"],
        "WITNESS_DB_PAGE0_ZEROED"
    );
    assert_eq!(
        state_json["plane4_witness_integrity"]["page0_all_zero"],
        true
    );
    assert_eq!(
        state_json["plane4_witness_integrity"]["sha256"],
        corrupt_sha
    );

    // 3. `decapod data database inspect` MUST inspect sidecar Plane 4 witnesses.db rather than
    //    returning `limitation: "missing_database"`.
    let inspect_out = run_decapod(
        &repo_root,
        &home,
        &["data", "database", "inspect", "--format", "json"],
    );
    assert!(
        !inspect_out.status.success(),
        "data database inspect must fail closed when sidecar witnesses.db is corrupt"
    );
    let inspect_json: Value =
        serde_json::from_slice(&inspect_out.stdout).expect("parse inspect json");
    assert_ne!(
        inspect_json["limitation"], "missing_database",
        "sidecar data database inspect must not mask corrupt witnesses.db as missing_database: {inspect_json}"
    );
    assert_eq!(inspect_json["plane4_witness_store"]["status"], "corrupt");
    assert_eq!(
        inspect_json["plane4_witness_store"]["reason_code"],
        "WITNESS_DB_PAGE0_ZEROED"
    );

    // Non-mutating guarantee: none of doctor/state status/data database inspect may alter corrupt bytes.
    assert_eq!(
        fs::read(&witness_db).unwrap(),
        corrupt_bytes,
        "read-only diagnostics must never mutate original corrupt bytes"
    );
}

#[test]
fn t2885_governed_cli_forensic_quarantine_and_recovery_preserves_corrupt_bytes_and_reinitializes() {
    let (parent, repo_root, witness_db, home) = setup_sidecar_repo_with_witnesses();

    // Corrupt page 0 and plant stale -wal / -shm sidecars to prove sidecars are also quarantined.
    let corrupt_bytes = corrupt_page_zero(&witness_db);
    let corrupt_sha = sha256_prefixed(&corrupt_bytes);
    let stale_wal = PathBuf::from(format!("{}-wal", witness_db.display()));
    let stale_shm = PathBuf::from(format!("{}-shm", witness_db.display()));
    fs::write(&stale_wal, b"stale-wal-forensic-bytes").unwrap();
    fs::write(&stale_shm, b"stale-shm-forensic-bytes").unwrap();

    // 1. `decapod state witness inspect` detects corruption without mutating disk.
    let inspect_out = run_decapod(
        &repo_root,
        &home,
        &["state", "witness", "inspect", "--format", "json"],
    );
    assert!(!inspect_out.status.success());
    let inspect_json: Value =
        serde_json::from_slice(&inspect_out.stdout).expect("parse witness inspect json");
    assert_eq!(inspect_json["status"], "corrupt");
    assert_eq!(inspect_json["reason_code"], "WITNESS_DB_PAGE0_ZEROED");
    assert_eq!(inspect_json["sha256"], corrupt_sha);
    assert_eq!(fs::read(&witness_db).unwrap(), corrupt_bytes);

    // 2. `decapod state witness recover` forensically quarantines original bytes + SHA-256 receipt
    //    and reinitializes a clean DELETE-mode witnesses.db.
    let recover_out = run_decapod(
        &repo_root,
        &home,
        &["state", "witness", "recover", "--format", "json"],
    );
    assert!(
        recover_out.status.success(),
        "state witness recover failed: stdout={} stderr={}",
        String::from_utf8_lossy(&recover_out.stdout),
        String::from_utf8_lossy(&recover_out.stderr)
    );
    let recover_json: Value =
        serde_json::from_slice(&recover_out.stdout).expect("parse witness recover json");
    assert_eq!(recover_json["status"], "recovered");
    assert_eq!(recover_json["original_sha256"], corrupt_sha);
    assert_eq!(recover_json["reinitialized_journal_mode"], "delete");
    assert_eq!(recover_json["post_recovery_health"], "healthy");

    let quarantine_db = PathBuf::from(
        recover_json["quarantined_db_path"]
            .as_str()
            .expect("quarantined_db_path"),
    );
    let receipt_path = PathBuf::from(
        recover_json["quarantine_receipt_path"]
            .as_str()
            .expect("quarantine_receipt_path"),
    );
    assert!(quarantine_db.is_file(), "quarantined corrupt DB must exist");
    assert_eq!(
        fs::read(&quarantine_db).unwrap(),
        corrupt_bytes,
        "forensic quarantine must preserve corrupt bytes bit-for-bit"
    );
    assert!(
        receipt_path.is_file(),
        "forensic quarantine receipt must exist"
    );
    let receipt_json: Value =
        serde_json::from_slice(&fs::read(&receipt_path).unwrap()).expect("parse receipt json");
    assert_eq!(
        receipt_json["schema"],
        "decapod.witness-quarantine-receipt.v1"
    );
    assert_eq!(receipt_json["original_sha256"], corrupt_sha);
    assert_eq!(receipt_json["page0_all_zero"], true);

    // Live sidecars cleared and live witnesses.db is healthy in DELETE mode.
    assert!(
        !stale_wal.exists(),
        "stale -wal must be cleared after recovery"
    );
    assert!(
        !stale_shm.exists(),
        "stale -shm must be cleared after recovery"
    );

    // 3. `doctor`, `state status`, and `state witness inspect` now ALL succeed cleanly.
    let doc_after = run_decapod(
        &repo_root,
        &home,
        &["system", "doctor", "check", "--format", "json"],
    );
    assert!(
        doc_after.status.success(),
        "doctor must pass after recovery: stdout={} stderr={}",
        String::from_utf8_lossy(&doc_after.stdout),
        String::from_utf8_lossy(&doc_after.stderr)
    );
    let state_after = run_decapod(&repo_root, &home, &["state", "status", "--format", "json"]);
    assert!(state_after.status.success());
    let state_after_json: Value = serde_json::from_slice(&state_after.stdout).unwrap();
    assert_eq!(state_after_json["plane4_witness_health"], "healthy");
    assert_eq!(state_after_json["plane4_witness_count"], 0);
    assert_eq!(
        state_after_json["plane4_witness_integrity"]["journal_mode"],
        "delete"
    );

    // 4. Negative control: running `state witness recover` on a healthy DB without `--force`
    //    MUST refuse destructive replacement and preserve newly written witnesses.
    let ws_live = HostWitnessStore::open_isolated(&witness_db).unwrap();
    ws_live
        .put_if_absent(&WitnessRecord {
            kind: WitnessKind::AdmissionNonce,
            key: "keep-me".to_string(),
            payload_hash: "sha256:abcd".to_string(),
            status: "active".to_string(),
            commit_marker: "c2".to_string(),
            envelope_json: r#"{"keep":true}"#.to_string(),
            created_at: "2026-12-31T00:01:00Z".to_string(),
        })
        .unwrap();
    let refuse_healthy = run_decapod(
        &repo_root,
        &home,
        &["state", "witness", "recover", "--format", "json"],
    );
    assert!(
        !refuse_healthy.status.success(),
        "recover without --force must refuse replacing a healthy witness DB"
    );
    assert!(
        String::from_utf8_lossy(&refuse_healthy.stderr).contains("WITNESS_DB_ALREADY_HEALTHY"),
        "expected WITNESS_DB_ALREADY_HEALTHY, got stderr={}",
        String::from_utf8_lossy(&refuse_healthy.stderr)
    );
    assert_eq!(ws_live.count().unwrap(), 1);

    // 5. Verify `decapod data database verify` & `decapod data database recover --preserve-original-at`
    //    also work end-to-end on a sidecar repository with a corrupted witnesses.db.
    // Pad enough rows so DB is multi-page (>= 8192 bytes) before corrupting page 0 again.
    for idx in 0..8 {
        ws_live
            .put_if_absent(&WitnessRecord {
                kind: WitnessKind::AuthoringBinding,
                key: format!("wt-pad-{idx}"),
                payload_hash: format!("sha256:{:064x}", idx + 100),
                status: "active".to_string(),
                commit_marker: "gen:2".to_string(),
                envelope_json: format!(r#"{{"pad":"{}"}}"#, "x".repeat(512)),
                created_at: "2026-12-31T00:02:00Z".to_string(),
            })
            .unwrap();
    }
    let corrupt_bytes_2 = corrupt_page_zero(&witness_db);
    let corrupt_sha_2 = sha256_prefixed(&corrupt_bytes_2);

    let verify_corrupt = run_decapod(&repo_root, &home, &["data", "database", "verify"]);
    assert!(
        !verify_corrupt.status.success(),
        "data database verify must fail closed on corrupt sidecar witnesses.db"
    );
    let verify_stdout = String::from_utf8_lossy(&verify_corrupt.stdout);
    assert!(
        verify_stdout.contains("WITNESS_DB_PAGE0_ZEROED") || verify_stdout.contains("corrupt"),
        "data database verify output should report corruption, got: {verify_stdout}"
    );

    let custom_quarantine = parent.path().join("custom-forensic-quarantine");
    let db_recover = run_decapod(
        &repo_root,
        &home,
        &[
            "data",
            "database",
            "recover",
            "--preserve-original-at",
            custom_quarantine.to_str().unwrap(),
        ],
    );
    assert!(
        db_recover.status.success(),
        "data database recover on sidecar failed: stdout={} stderr={}",
        String::from_utf8_lossy(&db_recover.stdout),
        String::from_utf8_lossy(&db_recover.stderr)
    );
    let db_recover_json: Value = serde_json::from_slice(&db_recover.stdout).unwrap();
    assert_eq!(db_recover_json["status"], "recovered");
    assert_eq!(db_recover_json["original_sha256"], corrupt_sha_2);
    assert_eq!(
        fs::read(custom_quarantine.join(WITNESS_DB_NAME)).unwrap(),
        corrupt_bytes_2
    );

    let verify_after = run_decapod(&repo_root, &home, &["data", "database", "verify"]);
    assert!(
        verify_after.status.success(),
        "data database verify must pass after sidecar witness recovery: stdout={} stderr={}",
        String::from_utf8_lossy(&verify_after.stdout),
        String::from_utf8_lossy(&verify_after.stderr)
    );
}
