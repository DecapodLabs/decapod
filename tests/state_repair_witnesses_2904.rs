//! Integration and unit regression tests for DecapodLabs/decapod#2904:
//! - `decapod state repair-witnesses [--dry-run] [--format text|json]`
//!   - Healthy DB -> no-op (`status: "healthy"`)
//!   - Absent DB -> no-op (`status: "absent"`)
//!   - Corrupted header + `--dry-run` -> `status: "corrupt_dry_run"` without touching disk
//!   - Corrupted header + apply -> atomically quarantines corrupt `witnesses.db` (+ `-wal`/`-shm`)
//!     to `.local/witnesses.db.corrupt.<utc-ts>` preserving forensic bytes, reinitializes a clean
//!     Plane 4 SQLite schema (`status: "repaired"`), and leaves Plane 2/3 sidecar Git refs and
//!     legacy `.decapod/data/` completely untouched.
//!   - Sidecar not initialized -> fail-closed (`STATE_SIDECAR_NOT_INITIALIZED`).
//! - Opening a corrupted Plane 4 `witnesses.db` via `HostWitnessStore` surfaces an actionable
//!   `Corrupt` error hint pointing to `decapod state repair-witnesses --dry-run`.

use decapod::core::error::StorageFailureKind;
use decapod::core::witness_store::{
    HostWitnessStore, WITNESS_DB_NAME, WitnessDbHealthStatus, WitnessKind, WitnessRecord,
    WitnessStore, inspect_witness_db, repair_witness_db,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

fn decapod_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_decapod"))
}

fn sha256_prefixed(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn git(dir: &Path, args: &[&str]) -> String {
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
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn run_decapod(cwd: &Path, home: &Path, args: &[&str]) -> Output {
    Command::new(decapod_bin())
        .current_dir(cwd)
        .env("HOME", home)
        .env("DECAPOD_AGENT_ID", "test-agent-2904")
        .env("DECAPOD_SESSION_PASSWORD", "test-pass-2904")
        .args(args)
        .output()
        .expect("spawn decapod")
}

/// Initialize a synthetic sidecar-backed Git repository with a live Plane 4 `witnesses.db`.
/// Returns `(parent_tempdir, repo_root, sidecar_dir, sidecar_witness_db_path, home_dir)`.
fn setup_sidecar_repo() -> (TempDir, PathBuf, PathBuf, PathBuf, PathBuf) {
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

    let sidecar_dir = parent.path().join("demo-repo.decapod");
    assert!(
        sidecar_dir.exists(),
        "expected sidecar repo at {}",
        sidecar_dir.display()
    );

    let witness_db = sidecar_dir.join(".local").join(WITNESS_DB_NAME);
    let ws = HostWitnessStore::open_isolated(&witness_db).expect("open isolated witness store");
    let rec = WitnessRecord {
        kind: WitnessKind::AuthoringBinding,
        key: "wt-healthy-1".to_string(),
        payload_hash: format!("sha256:{:064x}", 1),
        status: "active".to_string(),
        commit_marker: "gen:1".to_string(),
        envelope_json: r#"{"worktree_id":"wt-healthy-1"}"#.to_string(),
        created_at: "2027-01-01T00:00:00Z".to_string(),
    };
    assert!(ws.put_if_absent(&rec).expect("insert witness"));

    (parent, repo_root, sidecar_dir, witness_db, home)
}

#[test]
fn repair_witnesses_healthy_is_noop() {
    let (_parent, repo_root, _sidecar_dir, witness_db, home) = setup_sidecar_repo();
    let before_bytes = fs::read(&witness_db).expect("read healthy db");
    let before_sha = sha256_prefixed(&before_bytes);

    let out = run_decapod(
        &repo_root,
        &home,
        &["state", "repair-witnesses", "--format", "json"],
    );
    assert!(
        out.status.success(),
        "repair-witnesses healthy failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let json: Value = serde_json::from_slice(&out.stdout).expect("parse repair json");
    assert_eq!(json["status"], "healthy");
    assert_eq!(json["dry_run"], false);
    assert!(json.get("quarantine_path").is_none());

    let after_bytes = fs::read(&witness_db).expect("read db after healthy check");
    assert_eq!(sha256_prefixed(&after_bytes), before_sha);
}

#[test]
fn repair_witnesses_absent_is_noop() {
    let (_parent, repo_root, sidecar_dir, witness_db, home) = setup_sidecar_repo();
    let local_dir = sidecar_dir.join(".local");
    fs::remove_dir_all(&local_dir).expect("remove .local dir");
    assert!(!witness_db.exists());

    let out = run_decapod(
        &repo_root,
        &home,
        &["state", "repair-witnesses", "--format", "json"],
    );
    assert!(
        out.status.success(),
        "repair-witnesses absent failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let json: Value = serde_json::from_slice(&out.stdout).expect("parse repair json");
    assert_eq!(json["status"], "absent");
    assert!(
        !witness_db.exists(),
        "absent check must not create witnesses.db"
    );
    assert!(
        !local_dir.exists(),
        "absent check must not create .local directory or lock sidecar"
    );
}

#[test]
fn repair_witnesses_corrupt_dry_run_does_not_mutate_disk() {
    let (_parent, repo_root, _sidecar_dir, witness_db, home) = setup_sidecar_repo();
    let corrupt_bytes = b"NOT-A-VALID-SQLITE-HEADER-2904-CORRUPTION-PAYLOAD".to_vec();
    fs::write(&witness_db, &corrupt_bytes).expect("write corrupt header");
    let expected_sha = sha256_prefixed(&corrupt_bytes);

    let out = run_decapod(
        &repo_root,
        &home,
        &["state", "repair-witnesses", "--dry-run", "--format", "json"],
    );
    assert!(
        out.status.success(),
        "repair-witnesses --dry-run failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let json: Value = serde_json::from_slice(&out.stdout).expect("parse dry-run json");
    assert_eq!(json["status"], "corrupt_dry_run");
    assert_eq!(json["dry_run"], true);
    assert_eq!(json["size_bytes"], corrupt_bytes.len() as u64);
    assert_eq!(json["original_sha256"], expected_sha);

    let planned = json["planned_quarantine_path"]
        .as_str()
        .expect("planned_quarantine_path present");
    assert!(
        planned.contains("witnesses.db.corrupt."),
        "expected timestamped sibling quarantine path, got {planned}"
    );
    assert!(
        !Path::new(planned).exists(),
        "dry-run must not create quarantine file"
    );
    assert_eq!(
        fs::read(&witness_db).expect("read corrupt db after dry-run"),
        corrupt_bytes,
        "dry-run must not mutate corrupt witnesses.db"
    );
}

#[test]
fn repair_witnesses_corrupt_apply_quarantines_reinitializes_and_preserves_sidecar_planes() {
    let (_parent, repo_root, sidecar_dir, witness_db, home) = setup_sidecar_repo();

    // Snapshot Plane 2/3 Git-native sidecar refs before repair.
    let refs_before = git(&sidecar_dir, &["for-each-ref"]);
    let legacy_db = repo_root.join(".decapod").join("data").join("decapod.db");
    assert!(
        !legacy_db.exists(),
        "sidecar repo should not have legacy decapod.db"
    );

    // Corrupt witnesses.db header and create stale -wal / -shm sidecars.
    let corrupt_bytes = vec![0u8; 4096];
    let wal_bytes = b"stale-wal-bytes-2904".to_vec();
    let shm_bytes = b"stale-shm-bytes-2904".to_vec();
    fs::write(&witness_db, &corrupt_bytes).expect("write zeroed page0 corrupt db");
    let wal_path = PathBuf::from(format!("{}-wal", witness_db.display()));
    let shm_path = PathBuf::from(format!("{}-shm", witness_db.display()));
    fs::write(&wal_path, &wal_bytes).expect("write stale wal");
    fs::write(&shm_path, &shm_bytes).expect("write stale shm");

    let expected_sha = sha256_prefixed(&corrupt_bytes);

    let out = run_decapod(
        &repo_root,
        &home,
        &["state", "repair-witnesses", "--format", "json"],
    );
    assert!(
        out.status.success(),
        "repair-witnesses apply failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let json: Value = serde_json::from_slice(&out.stdout).expect("parse repair apply json");
    assert_eq!(json["status"], "repaired");
    assert_eq!(json["dry_run"], false);
    assert_eq!(json["original_sha256"], expected_sha);
    assert_eq!(json["post_repair_status"], "healthy");
    assert_eq!(json["reinitialized_journal_mode"], "delete");

    // Verify forensic quarantine file preserves exact original corrupt bytes.
    let qpath = PathBuf::from(
        json["quarantine_path"]
            .as_str()
            .expect("quarantine_path present"),
    );
    assert!(
        qpath.to_string_lossy().contains("witnesses.db.corrupt."),
        "expected .local/witnesses.db.corrupt.<ts>, got {}",
        qpath.display()
    );
    assert_eq!(
        fs::read(&qpath).expect("read quarantined corrupt bytes"),
        corrupt_bytes
    );

    // Verify -wal and -shm sidecars were quarantined and removed from live paths.
    assert!(!wal_path.exists(), "live -wal sidecar should be moved");
    assert!(!shm_path.exists(), "live -shm sidecar should be moved");
    let sidecars = json["quarantined_sidecars"]
        .as_array()
        .expect("quarantined_sidecars array");
    assert_eq!(sidecars.len(), 2, "expected -wal and -shm quarantined");
    for sc in sidecars {
        let sc_path = PathBuf::from(sc["quarantined_path"].as_str().unwrap());
        assert!(sc_path.is_file(), "quarantined sidecar must exist");
    }

    // Verify fresh witnesses.db is healthy and usable for new witness writes.
    let post = inspect_witness_db(&witness_db);
    assert_eq!(post.status, WitnessDbHealthStatus::Healthy);
    assert_eq!(post.journal_mode.as_deref(), Some("delete"));
    let fresh_store = HostWitnessStore::open_isolated(&witness_db).expect("open repaired store");
    let rec = WitnessRecord {
        kind: WitnessKind::AdmissionNonce,
        key: "nonce-post-repair".to_string(),
        payload_hash: format!("sha256:{:064x}", 2904),
        status: "recorded".to_string(),
        commit_marker: "gen:2".to_string(),
        envelope_json: r#"{"repaired":true}"#.to_string(),
        created_at: "2027-01-01T00:01:00Z".to_string(),
    };
    assert!(fresh_store.put_if_absent(&rec).expect("write after repair"));

    // Subsequent `decapod state status` succeeds cleanly.
    let status_out = run_decapod(&repo_root, &home, &["state", "status", "--format", "json"]);
    assert!(
        status_out.status.success(),
        "state status failed after repair: stdout={} stderr={}",
        String::from_utf8_lossy(&status_out.stdout),
        String::from_utf8_lossy(&status_out.stderr)
    );
    let status_json: Value = serde_json::from_slice(&status_out.stdout).expect("parse status json");
    assert_eq!(status_json["plane4_witness_health"], "healthy");

    // Plane 2/3 Git-native sidecar refs and legacy .decapod/data/ are completely untouched.
    let refs_after = git(&sidecar_dir, &["for-each-ref"]);
    assert_eq!(
        refs_before, refs_after,
        "Plane 2/3 sidecar refs must never be mutated by repair-witnesses"
    );
    assert!(
        !legacy_db.exists(),
        "legacy .decapod/data/decapod.db must never be created"
    );
}

#[test]
fn repair_witnesses_fails_closed_when_sidecar_not_initialized() {
    let parent = TempDir::new().expect("tempdir");
    let home = parent.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let repo_root = parent.path().join("no-sidecar-repo");
    fs::create_dir_all(&repo_root).unwrap();
    git(&repo_root, &["init", "-q", "-b", "main"]);
    git(&repo_root, &["config", "user.name", "Test User"]);
    git(
        &repo_root,
        &["config", "user.email", "test@example.invalid"],
    );
    fs::write(repo_root.join("README.md"), "# No Sidecar\n").unwrap();
    git(&repo_root, &["add", "README.md"]);
    git(&repo_root, &["commit", "-q", "-m", "initial commit"]);

    let out = run_decapod(
        &repo_root,
        &home,
        &["state", "repair-witnesses", "--format", "json"],
    );
    assert!(
        !out.status.success(),
        "repair-witnesses must fail closed when sidecar is not initialized"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("STATE_SIDECAR_NOT_INITIALIZED"),
        "expected STATE_SIDECAR_NOT_INITIALIZED, got: {stderr}"
    );
}

#[test]
fn corrupt_witness_store_open_error_includes_actionable_repair_hint() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join(WITNESS_DB_NAME);
    fs::write(&db_path, b"corrupt-non-sqlite-bytes-for-open-hint").expect("write corrupt file");

    let err = HostWitnessStore::open_isolated(&db_path)
        .expect_err("opening corrupt witnesses.db must fail");
    assert_eq!(
        err.storage_failure_kind(),
        StorageFailureKind::Corrupt,
        "error must preserve StorageFailureKind::Corrupt"
    );
    let msg = err.to_string();
    assert!(
        msg.contains("decapod state repair-witnesses --dry-run"),
        "corrupt open error must include actionable recovery hint, got: {msg}"
    );

    // Direct library-level repair_witness_db round-trip check.
    let dry = repair_witness_db(&db_path, true).expect("dry-run repair");
    assert_eq!(dry.status, "corrupt_dry_run");
    let applied = repair_witness_db(&db_path, false).expect("apply repair");
    assert_eq!(applied.status, "repaired");
    assert_eq!(applied.post_repair_status.as_deref(), Some("healthy"));
}
