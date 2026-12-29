//! Qualification test suite for `#2773`, `#2648`, `#2770`, `#2772`, `#2775`.
//!
//! Verifies:
//! 1. Fresh local sidecar creates zero `.decapod/data/` files and bounded `<= 3` files in `.local/`.
//! 2. 10,000 workspace lifecycles stay O(1) footprint with 0 live rows and `<= 3` `.local/` files.
//! 3. Multi-machine staged sync, read coalescing (zero `last_fetch` file), debounced presence,
//!    disjoint machine registration, cross-machine taint mirroring, OSS fork 403 fallback to
//!    `LocalSingleHost`, and offline Ed25519 lease verification.
//! 4. Read-only `dry_run_migration` (byte-identical SHA-256), `authoring_bindings` parity
//!    migration into `.local/witnesses.db`, and `finalize_migration` dry-run/confirm/rollback
//!    disablement + post-finalize verification vs un-finalized deleted backup rejection.
//! 5. Offline plugin release provenance verification for Ed25519 & P-256 envelopes,
//!    all fail-closed rejection modes, and intact preservation of prior accepted installs.

use decapod::core::admission_receipt::{
    ECDSA_P256_SPKI_DER_PREFIX, ED25519_SPKI_DER_PREFIX, sha256_prefixed,
};
use decapod::core::crypto_agility::encode_hex_lower;
use decapod::core::db::{db_connect, params};
use decapod::core::detector_qualification::{
    ControlRunResult, QualificationKey, default_cache_path, qualify_or_reuse,
};
use decapod::core::plugin_release_verification::{
    InstalledPluginRecord, PLUGIN_RELEASE_ENVELOPE_SCHEMA, PLUGIN_RELEASE_PROVENANCE_SCHEMA,
    PluginBuildStatus, PluginPlatformTrustRoot, PluginReleaseEnvelope,
    PluginReleaseProvenancePayload, PluginReleaseVerificationRequest,
    verify_and_stage_plugin_install,
};
use decapod::core::sidecar_state::SidecarStateRepo;
use decapod::core::state_backend::{
    AuthorityPlane, CACHED_OFFLINE_LEASE_SCHEMA, CachedOfflineLease, CachedOfflineLeasePayload,
    FrontierTask, FrontierTodoStore, LeaseAuthority, MirroredTaskFlowTaint, StateBackendKind,
    StateRepoConfig, verify_offline_ed25519_lease,
};
use decapod::core::state_migrate::{
    MIGRATION_META_NS, MIGRATION_RECEIPT_META_KEY, MigrationOptions, MigrationReceipt,
    dry_run_migration, finalize_migration, migrate_sqlite_to_sidecar, rollback_migration,
    verify_migration,
};
use decapod::core::state_runtime::effective_state_backend_for_project;
use decapod::core::trace::{TraceEvent, append_trace, get_last_traces};
use decapod::core::witness_store::{HostWitnessStore, WitnessKind, WitnessRecord, WitnessStore};
use decapod::core::workunit::{init_workunit, load_workunit};
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, Ed25519KeyPair, KeyPair};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

// ============================================================================
// Shared Helpers
// ============================================================================

fn run_git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("failed to run git {:?} in {}: {e}", args, dir.display()));
    assert!(
        out.status.success(),
        "git {:?} failed in {}:\nstdout: {}\nstderr: {}",
        args,
        dir.display(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn init_git_project(project_root: &Path, backend_toml: &str) {
    fs::create_dir_all(project_root.join(".decapod")).expect("mkdir .decapod");
    run_git(project_root, &["init", "--quiet"]);
    run_git(project_root, &["config", "user.name", "Test Agent"]);
    run_git(
        project_root,
        &["config", "user.email", "test@decapod.local"],
    );
    fs::write(project_root.join(".decapod/config.toml"), backend_toml).expect("write config.toml");
    fs::write(project_root.join("README.md"), "# qualification fixture\n").expect("write readme");
    run_git(project_root, &["add", "."]);
    run_git(project_root, &["commit", "-m", "initial commit", "--quiet"]);
}

fn count_ordinary_files(dir: &Path) -> usize {
    if !dir.exists() {
        return 0;
    }
    let mut count = 0usize;
    for entry in fs::read_dir(dir).expect("read_dir") {
        let entry = entry.expect("dir entry");
        let ft = entry.file_type().expect("file_type");
        if ft.is_file() {
            count += 1;
        } else if ft.is_dir() {
            count += count_ordinary_files(&entry.path());
        }
    }
    count
}

fn file_size_or_zero(path: &Path) -> u64 {
    fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

fn sha256_file_hex(path: &Path) -> String {
    let bytes = fs::read(path).expect("read file for sha256");
    encode_hex_lower(&Sha256::digest(&bytes))
}

fn make_task(id: &str, title: &str, now_secs: u64) -> FrontierTask {
    FrontierTask {
        id: id.to_string(),
        hash: String::new(),
        title: title.to_string(),
        description: format!("Qualification task {id}"),
        status: "open".to_string(),
        priority: "high".to_string(),
        category: "code".to_string(),
        component: "core".to_string(),
        scope: "repo".to_string(),
        dir_path: ".".to_string(),
        owner: String::new(),
        r#ref: String::new(),
        parent_task_id: None,
        due: None,
        one_shot: 0,
        tags: vec!["qual".to_string()],
        depends_on: Vec::new(),
        blocks: Vec::new(),
        assigned_to: None,
        lease_generation: 0,
        lease_expires_at: None,
        lease_authority: None,
        resource_locks: Vec::new(),
        revision: 1,
        intent_anchor: String::new(),
        created_at: now_secs,
        updated_at: now_secs,
        completed_at: None,
    }
}

fn base64_std_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn local_sidecar_config_toml() -> &'static str {
    r#"[repo]
product_name = "qual-app"
backend = "local"

[state]
backend = "sidecar"
"#
}

fn legacy_sqlite_config_toml() -> &'static str {
    r#"[repo]
product_name = "qual-legacy"
backend = "sqlite"

[state]
backend = "sqlite"
"#
}

// ============================================================================
// Test 1: Fresh local sidecar creates zero .decapod/data/ & bounded .local/
// ============================================================================

#[test]
fn fresh_local_sidecar_creates_zero_decapod_data_and_bounded_local_dir() {
    let tmp = TempDir::new().expect("tempdir");
    let project_root = tmp.path().join("qual-app");
    let sidecar_dir = tmp.path().join("qual-app.decapod");
    init_git_project(&project_root, local_sidecar_config_toml());

    let _sidecar =
        SidecarStateRepo::init_or_open(&sidecar_dir, "qual-app", true).expect("init sidecar");
    assert_eq!(
        effective_state_backend_for_project(&project_root),
        StateBackendKind::Sidecar
    );

    let store_root = project_root.join(".decapod").join("data");
    let ws = HostWitnessStore::open_for_store(&store_root).expect("open witness store");

    // 1. Witness (ExecutionWitness)
    let inserted = ws
        .put_if_absent(&WitnessRecord {
            kind: WitnessKind::ExecutionWitness,
            key: "exec-qual-001".to_string(),
            payload_hash: sha256_prefixed(b"witness-payload"),
            status: "recorded".to_string(),
            commit_marker: "commit-1".to_string(),
            envelope_json: r#"{"ok":true}"#.to_string(),
            created_at: "1700000000Z".to_string(),
        })
        .expect("put witness");
    assert!(inserted);
    assert!(
        ws.get(WitnessKind::ExecutionWitness, "exec-qual-001")
            .expect("get witness")
            .is_some()
    );

    // 2. Trace
    append_trace(
        &project_root,
        TraceEvent {
            trace_id: "tr-001".to_string(),
            ts: "1700000001Z".to_string(),
            actor: "agent-qual".to_string(),
            op: "qual.trace".to_string(),
            request: serde_json::json!({"step": 1}),
            response: serde_json::json!({"ok": true}),
        },
    )
    .expect("append_trace");
    let traces = get_last_traces(&project_root, 5).expect("get_last_traces");
    assert_eq!(traces.len(), 1);

    // 3. Detector qualification cache
    let cache_path = default_cache_path(&project_root);
    let qkey = QualificationKey::new("det-qual", "1.0.0", "sha256:aaa", "sha256:bbb");
    let first = qualify_or_reuse(Some(&cache_path), &qkey, || {
        Ok(ControlRunResult {
            positive_control_detected: true,
            clean_control_clean: true,
            positive_control_observed_units: 2,
            clean_control_observed_units: 2,
            control_summary: "passed".to_string(),
        })
    })
    .expect("qualify first");
    assert!(!first.reused_from_cache);
    let second = qualify_or_reuse(Some(&cache_path), &qkey, || {
        panic!("should have reused cached qualification receipt from host_kv_meta");
    })
    .expect("qualify cached");
    assert!(second.reused_from_cache);

    // 4. Workunit
    let wu = init_workunit(&project_root, "code_qual_001", "intent:qual-1").expect("init workunit");
    assert_eq!(wu.task_id, "code_qual_001");
    let loaded_wu = load_workunit(&project_root, "code_qual_001").expect("load workunit");
    assert_eq!(loaded_wu.task_id, "code_qual_001");

    // 5. Workspace custody
    ws.upsert_workspace_custody("reservation", "wt-001", r#"{"branch":"agent/qual/wt-001"}"#)
        .expect("upsert workspace custody");
    assert!(
        ws.get_workspace_custody("reservation", "wt-001")
            .expect("get workspace custody")
            .is_some()
    );
    assert!(
        ws.remove_workspace_custody("reservation", "wt-001")
            .expect("remove workspace custody")
    );

    // 6. Authoring binding
    let bound = ws
        .put_if_absent(&WitnessRecord {
            kind: WitnessKind::AuthoringBinding,
            key: "wt-001".to_string(),
            payload_hash: sha256_prefixed(b"binding-1"),
            status: "active".to_string(),
            commit_marker: "lease-gen-1".to_string(),
            envelope_json: r#"{"worktree_id":"wt-001","task_id":"code_qual_001"}"#.to_string(),
            created_at: "1700000002Z".to_string(),
        })
        .expect("put authoring binding");
    assert!(bound);
    assert!(
        ws.get(WitnessKind::AuthoringBinding, "wt-001")
            .expect("get authoring binding")
            .is_some()
    );

    // Assertions: zero `.decapod/data/` files, bounded `<= 3` ordinary files in `.local/`.
    assert!(
        !store_root.exists(),
        "expected <project>/.decapod/data/ not to exist, found {} files",
        count_ordinary_files(&store_root)
    );
    assert_eq!(count_ordinary_files(&store_root), 0);

    let local_dir = sidecar_dir.join(".local");
    assert!(
        local_dir.is_dir(),
        "expected <project>.decapod/.local/ to exist"
    );
    let local_files: Vec<String> = fs::read_dir(&local_dir)
        .expect("read .local dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().to_string())
        .collect();
    assert!(
        local_files.len() <= 3,
        "expected <= 3 ordinary files in .local/, found {:?} ({})",
        local_files,
        local_files.len()
    );
    for fname in &local_files {
        assert!(
            matches!(
                fname.as_str(),
                "witnesses.db" | "witnesses.db-wal" | "witnesses.db-shm"
            ),
            "unexpected file in .local/: {fname}"
        );
    }
}

// ============================================================================
// Test 2: 10,000 workspace lifecycles stay O(1) footprint
// ============================================================================

#[test]
fn ten_thousand_workspace_lifecycles_stay_o1_footprint() {
    let tmp = TempDir::new().expect("tempdir");
    let project_root = tmp.path().join("o1-app");
    let sidecar_dir = tmp.path().join("o1-app.decapod");
    init_git_project(&project_root, local_sidecar_config_toml());
    let _sidecar =
        SidecarStateRepo::init_or_open(&sidecar_dir, "o1-app", true).expect("init sidecar");

    let store_root = project_root.join(".decapod").join("data");
    let local_dir = sidecar_dir.join(".local");
    let db_path = local_dir.join("witnesses.db");
    let wal_path = local_dir.join("witnesses.db-wal");

    let ws = HostWitnessStore::open_for_store(&store_root).expect("open witness store");

    let baseline_local_files = count_ordinary_files(&local_dir);
    let baseline_data_files = count_ordinary_files(&store_root);
    let baseline_db_bytes = file_size_or_zero(&db_path);
    let baseline_wal_bytes = file_size_or_zero(&wal_path);
    let baseline_live_rows = ws.list_workspace_custody().expect("list baseline").len();

    let mut peak_local_files = baseline_local_files;
    let mut peak_db_bytes = baseline_db_bytes;
    let mut peak_wal_bytes = baseline_wal_bytes;
    let mut peak_live_rows = baseline_live_rows;

    const LIFECYCLES: usize = 10_000;
    for i in 0..LIFECYCLES {
        let key = format!("wt-{i:05}");
        let claim_payload = format!(r#"{{"workspace":"{key}","state":"claimed","cycle":{i}}}"#);

        // create -> claim -> release -> reclaim
        if i < 25 {
            // Exercise multi-kind reservation + ledger custody on initial lifecycles.
            let res_payload = format!(r#"{{"workspace":"{key}","state":"reserved","cycle":{i}}}"#);
            ws.upsert_workspace_custody("reservation", &key, &res_payload)
                .expect("create reservation");
            ws.upsert_workspace_custody("ledger", &key, &claim_payload)
                .expect("claim ledger");
            if i == 0 {
                let live_now = ws.list_workspace_custody().expect("list peak").len();
                peak_live_rows = peak_live_rows.max(live_now);
                peak_local_files = peak_local_files.max(count_ordinary_files(&local_dir));
                peak_db_bytes = peak_db_bytes.max(file_size_or_zero(&db_path));
                peak_wal_bytes = peak_wal_bytes.max(file_size_or_zero(&wal_path));
            }
            assert!(
                ws.remove_workspace_custody("reservation", &key)
                    .expect("release reservation")
            );
            assert!(
                ws.remove_workspace_custody("ledger", &key)
                    .expect("reclaim ledger")
            );
        } else {
            ws.upsert_workspace_custody("workspace_lifecycle", &key, &claim_payload)
                .expect("create/claim workspace custody");
            if i % 1000 == 0 || i + 1 == LIFECYCLES {
                let live_now = ws.list_workspace_custody().expect("list peak").len();
                peak_live_rows = peak_live_rows.max(live_now);
                peak_local_files = peak_local_files.max(count_ordinary_files(&local_dir));
                peak_db_bytes = peak_db_bytes.max(file_size_or_zero(&db_path));
                peak_wal_bytes = peak_wal_bytes.max(file_size_or_zero(&wal_path));
            }
            assert!(
                ws.remove_workspace_custody("workspace_lifecycle", &key)
                    .expect("release/reclaim workspace custody")
            );
        }
    }

    let final_local_files = count_ordinary_files(&local_dir);
    let final_data_files = count_ordinary_files(&store_root);
    let final_db_bytes = file_size_or_zero(&db_path);
    let final_wal_bytes = file_size_or_zero(&wal_path);
    let final_live_rows = ws.list_workspace_custody().expect("list final").len();

    println!(
        "[10,000-lifecycle O(1) qualification]\n  baseline: local_files={baseline_local_files}, data_files={baseline_data_files}, db_bytes={baseline_db_bytes}, wal_bytes={baseline_wal_bytes}, live_rows={baseline_live_rows}\n  peak:     local_files={peak_local_files}, db_bytes={peak_db_bytes}, wal_bytes={peak_wal_bytes}, live_rows={peak_live_rows}\n  final:    local_files={final_local_files}, data_files={final_data_files}, db_bytes={final_db_bytes}, wal_bytes={final_wal_bytes}, live_rows={final_live_rows}"
    );

    assert_eq!(
        final_live_rows, 0,
        "final live workspace_custody rows must be 0"
    );
    assert!(
        peak_live_rows <= 2,
        "peak concurrent live rows should be O(1) (<= 2), got {peak_live_rows}"
    );
    assert!(
        final_local_files <= 3,
        "expected <= 3 files in .local/, got {final_local_files}"
    );
    assert!(
        peak_local_files <= 3,
        "peak .local/ files must remain <= 3, got {peak_local_files}"
    );
    assert_eq!(
        final_data_files, 0,
        "expected 0 files in .decapod/data/, got {final_data_files}"
    );
    assert!(
        !store_root.exists(),
        ".decapod/data/ directory must not be created"
    );
    // O(1) size bound: 10,000 pruned lifecycles must not bloat SQLite DB beyond 2 MiB.
    assert!(
        final_db_bytes < 2 * 1024 * 1024,
        "expected bounded O(1) witnesses.db (< 2 MiB), got {final_db_bytes} bytes"
    );
}

// ============================================================================
// Test 3: Multi-machine staged sync, coalescing, presence, taint, machines,
//         OSS 403 fallback, and offline Ed25519 lease verification
// ============================================================================

#[test]
fn first_frontier_creation_preserves_local_ancestry_and_rejects_missing_established_tip() {
    let tmp = TempDir::new().unwrap();
    let remote = tmp.path().join("empty.git");
    let local = tmp.path().join("client.decapod");
    run_git(tmp.path(), &["init", "--bare", "--quiet", "empty.git"]);
    let mut repo = SidecarStateRepo::init_or_open(&local, "first-write", true).unwrap();
    repo.attach_remote_url(remote.to_str().unwrap()).unwrap();
    let active = "refs/decapod/frontier/active";
    let root = run_git(&local, &["rev-parse", active]);
    repo.add_task(make_task("task_001", "First task", 1000))
        .unwrap();
    let tip = run_git(&remote, &["rev-parse", active]);
    assert_eq!(run_git(&local, &["rev-parse", active]), tip);
    assert_eq!(
        run_git(&remote, &["rev-parse", &format!("{active}^")]),
        root
    );

    // Repoint the established store to a completely empty remote. Absence
    // alone must never republish an accepted history.
    run_git(
        tmp.path(),
        &["init", "--bare", "--quiet", "replacement.git"],
    );
    let replacement = tmp.path().join("replacement.git");
    repo.attach_remote_url(replacement.to_str().unwrap())
        .unwrap();
    assert!(
        repo.add_task(make_task("task_002", "Later task", 1001))
            .is_err()
    );
    assert_eq!(run_git(&local, &["rev-parse", active]), tip);
    assert!(run_git(&replacement, &["for-each-ref", active]).is_empty());
}

#[test]
fn multi_machine_staged_sync_coalescing_presence_taint_machines_oss_fallback_and_offline_lease() {
    let tmp = TempDir::new().expect("tempdir");
    let remote_bare = tmp.path().join("remote.decapod.git");
    fs::create_dir_all(&remote_bare).expect("mkdir remote");
    run_git(&remote_bare, &["init", "--bare", "--quiet"]);
    let remote_url = remote_bare.to_string_lossy().to_string();

    // Clone A & Clone B sharing bare Git remote.
    let clone_a_dir = tmp.path().join("machine-a.decapod");
    let clone_b_dir = tmp.path().join("machine-b.decapod");
    let clone_c_dir = tmp.path().join("machine-c.decapod");

    let mut repo_a =
        SidecarStateRepo::init_or_open(&clone_a_dir, "qual-multi", true).expect("init clone A");
    repo_a
        .attach_remote_url(&remote_url)
        .expect("attach remote A");

    // 3a. Empty/partial remote never prunes local frontier/active or unpublished local claims.
    repo_a
        .clone()
        .local_only()
        .add_task(make_task("task_001", "Unpublished local task", 1000))
        .expect("add task_001 locally");
    let local_claim = repo_a
        .clone()
        .local_only()
        .claim_task("task_001", "agent-a", 300, &["res:a".to_string()], 1001)
        .expect("local claim");
    assert_eq!(local_claim.authority, LeaseAuthority::LocalSingleHost);

    // Sync against empty remote: must preserve frontier/active AND unpublished local claim.
    repo_a
        .sync_control_refs(true)
        .expect("sync against empty remote");
    assert!(
        repo_a.get_task("task_001").expect("get task_001").is_some(),
        "empty remote must not prune local frontier/active"
    );
    let leases_after_empty_sync = repo_a.list_active_leases().expect("list active leases");
    assert!(
        leases_after_empty_sync
            .iter()
            .any(|l| l.task_id == "task_001"),
        "empty remote must not prune unpublished local claim"
    );

    // Push bootstrap refs (seeds remote with frontier/active containing task_001).
    repo_a.push_bootstrap_refs().expect("push bootstrap refs");

    // 3b. Stale/rewound remote never rewinds local frontier/active.
    // Advance clone A locally without pushing to remote.
    repo_a
        .clone()
        .local_only()
        .add_task(make_task("task_002", "Ahead-of-remote local task", 1010))
        .expect("add task_002 locally");
    repo_a
        .sync_control_refs(true)
        .expect("sync against stale remote");
    assert!(
        repo_a.get_task("task_002").expect("get task_002").is_some(),
        "stale remote must never rewind local frontier/active"
    );

    // 3c. Divergent remote fails closed with SIDECAR_REF_DIVERGED.
    // Clone B fetches seeded remote (which has only task_001), then adds task_b_div and pushes.
    let mut repo_b =
        SidecarStateRepo::init_or_open(&clone_b_dir, "qual-multi", true).expect("init clone B");
    repo_b
        .attach_remote_url(&remote_url)
        .expect("attach remote B");
    repo_b.sync_control_refs(true).expect("sync B from remote");
    assert!(
        repo_b
            .get_task("task_001")
            .expect("B sees task_001")
            .is_some()
    );

    // Push divergent commit from B to remote.
    repo_b
        .add_task(make_task("task_b_div", "Divergent task on B", 1020))
        .expect("B adds task_b_div");
    repo_b.push_bootstrap_refs().expect("B pushes frontier");

    // Now clone A has task_002 (descendant of task_001) while remote has task_b_div (different descendant of task_001).
    let div_err = repo_a
        .sync_control_refs(true)
        .expect_err("divergent remote must fail closed");
    assert!(
        div_err.to_string().contains("SIDECAR_REF_DIVERGED"),
        "expected SIDECAR_REF_DIVERGED, got: {div_err}"
    );

    // 3d. Coalesced reads within sync_interval_secs reuse freshness with zero `last_fetch` file.
    let mut repo_c = SidecarStateRepo::init_or_open(&clone_c_dir, "qual-multi", true)
        .expect("init clone C")
        .with_sync_interval_secs(60);
    repo_c
        .attach_remote_url(&remote_url)
        .expect("attach remote C");
    repo_c.sync_control_refs(true).expect("initial sync C");
    assert!(
        !clone_c_dir.join("last_fetch").exists() && !clone_c_dir.join(".local/last_fetch").exists(),
        "must not create any last_fetch file"
    );

    // B pushes a new task to remote; C's non-forced sync within 60s coalesces (skips fetch).
    repo_b
        .add_task(make_task("task_b_coalesce", "After C fetch", 1030))
        .expect("B adds task_b_coalesce");
    repo_b
        .push_bootstrap_refs()
        .expect("B pushes coalesce task");

    repo_c
        .sync_control_refs(false)
        .expect("coalesced non-forced sync");
    assert!(
        repo_c
            .get_task("task_b_coalesce")
            .expect("C coalesced read")
            .is_none(),
        "coalesced read within sync_interval_secs should reuse freshness without fetching"
    );
    // Forced sync fetches immediately.
    repo_c.sync_control_refs(true).expect("forced sync C");
    assert!(
        repo_c
            .get_task("task_b_coalesce")
            .expect("C forced read")
            .is_some(),
        "forced sync should fetch new remote task"
    );
    assert!(
        !clone_c_dir.join("last_fetch").exists() && !clone_c_dir.join(".local/last_fetch").exists(),
        "must still have zero last_fetch file after coalesced & forced sync"
    );

    // 3e. Debounced record_presence skips redundant push within sync_interval_secs.
    let repo_b_debounced = repo_b.clone().with_sync_interval_secs(60);
    let p1 = repo_b_debounced
        .record_presence("agent-b", "active", 2000)
        .expect("presence 1");
    assert_eq!(p1.last_pushed_at_secs, Some(2000));
    let p2 = repo_b_debounced
        .record_presence("agent-b", "active", 2015)
        .expect("presence 2 debounced");
    assert_eq!(
        p2.last_pushed_at_secs,
        Some(2000),
        "unchanged status within interval must skip redundant push"
    );
    let p3 = repo_b_debounced
        .record_presence("agent-b", "active", 2065)
        .expect("presence 3 after interval");
    assert_eq!(
        p3.last_pushed_at_secs,
        Some(2065),
        "presence after sync_interval_secs must push"
    );

    // 3f. register_machine / list_machines writes disjoint refs/decapod/machines/<id>.
    repo_b
        .register_machine("mac-studio-b", "studio-b.local", 2100)
        .expect("register machine B");
    repo_c
        .register_machine("linux-box-c", "linux-c.local", 2105)
        .expect("register machine C");
    repo_c.sync_control_refs(true).expect("sync machines on C");
    let machines = repo_c.list_machines().expect("list machines");
    let machine_ids: BTreeSet<String> = machines.iter().map(|m| m.machine_id.clone()).collect();
    assert!(
        machine_ids.contains("mac-studio-b"),
        "missing mac-studio-b: {machine_ids:?}"
    );
    assert!(
        machine_ids.contains("linux-box-c"),
        "missing linux-box-c: {machine_ids:?}"
    );

    // 3g. mirror_task_flow_taint / read_mirrored_task_flow_taint propagates across machines.
    let mut taint_labels = BTreeSet::new();
    taint_labels.insert("secret:redacted".to_string());
    taint_labels.insert("untrusted:web".to_string());
    let mirrored = repo_b
        .mirror_task_flow_taint(&MirroredTaskFlowTaint {
            schema_version: "1.0.0".to_string(),
            task_scope_hash: "scope-hash-2773".to_string(),
            org_id: "decapodlabs".to_string(),
            repo_id: "qual-multi".to_string(),
            labels: taint_labels.clone(),
            source_operation_ids: vec!["op-1".to_string()],
            updated_at_epoch: 2200,
            plane: AuthorityPlane::ControlPlane,
        })
        .expect("mirror taint on B");
    assert_eq!(mirrored.labels, taint_labels);

    repo_c.sync_control_refs(true).expect("sync taint on C");
    let read_taint = repo_c
        .read_mirrored_task_flow_taint("scope-hash-2773")
        .expect("read mirrored taint on C")
        .expect("mirrored taint present on C");
    assert_eq!(read_taint.labels, taint_labels);
    assert_eq!(read_taint.source_operation_ids, vec!["op-1".to_string()]);

    // 3h. Simulated 403/unreachable remote falls back cleanly to LocalSingleHost for OSS fork contributors.
    let oss_dir = tmp.path().join("oss-fork.decapod");
    let mut oss_repo =
        SidecarStateRepo::init_or_open(&oss_dir, "oss-fork", true).expect("init oss fork");
    oss_repo
        .attach_remote_url(&remote_url)
        .expect("attach remote to oss fork");
    // Simulate private sidecar 403 Forbidden / Repository not found on git transport.
    let fail_script = tmp.path().join("fail_403.sh");
    fs::write(
        &fail_script,
        "#!/bin/sh\necho \"remote: Repository not found. returned error: 403\" >&2\nexit 128\n",
    )
    .expect("write fail_403.sh");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&fail_script, fs::Permissions::from_mode(0o755))
            .expect("chmod fail_403.sh");
    }
    let fail_script_str = fail_script.to_string_lossy().to_string();
    run_git(
        &oss_dir,
        &["config", "remote.origin.uploadpack", &fail_script_str],
    );
    run_git(
        &oss_dir,
        &["config", "remote.origin.receivepack", &fail_script_str],
    );
    oss_repo
        .add_task(make_task("oss_task_1", "OSS contributor task", 3000))
        .expect("oss add_task");
    let oss_lease = oss_repo
        .claim_task("oss_task_1", "oss-contributor", 300, &[], 3001)
        .expect("oss claim_task falls back to LocalSingleHost");
    assert_eq!(oss_lease.authority, LeaseAuthority::LocalSingleHost);
    let oss_done = oss_repo
        .complete_task(
            "oss_task_1",
            "oss-contributor",
            oss_lease.lease_generation,
            oss_lease.revision,
            &sha256_prefixed(b"oss-proof"),
            3005,
        )
        .expect("oss complete_task succeeds locally");
    assert_eq!(oss_done.task_id, "oss_task_1");

    // 3i. Offline Ed25519 lease verification (valid raw + SPKI DER, tampered, expired, wrong key).
    let rng = SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).expect("gen ed25519");
    let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).expect("parse ed25519");
    let raw_pk = kp.public_key().as_ref();
    let mut spki_pk = Vec::with_capacity(ED25519_SPKI_DER_PREFIX.len() + raw_pk.len());
    spki_pk.extend_from_slice(&ED25519_SPKI_DER_PREFIX);
    spki_pk.extend_from_slice(raw_pk);

    let payload = CachedOfflineLeasePayload {
        schema: CACHED_OFFLINE_LEASE_SCHEMA.to_string(),
        lease_id: "lease-offline-001".to_string(),
        task_id: "task_001".to_string(),
        agent_id: "agent-offline".to_string(),
        repo_id: "DecapodLabs/decapod".to_string(),
        lease_generation: 3,
        issued_at_secs: 4000,
        expires_at_secs: 4600,
        key_id: "lease-k1".to_string(),
    };
    let sig = kp.sign(&payload.signing_input().expect("signing input"));
    let valid_lease = CachedOfflineLease {
        payload: payload.clone(),
        signature_hex: encode_hex_lower(sig.as_ref()),
    };

    verify_offline_ed25519_lease(&valid_lease, raw_pk, "task_001", "agent-offline", 4100)
        .expect("valid raw Ed25519 lease");
    verify_offline_ed25519_lease(&valid_lease, &spki_pk, "task_001", "agent-offline", 4100)
        .expect("valid SPKI DER Ed25519 lease");

    // Tampered payload rejected.
    let mut tampered = valid_lease.clone();
    tampered.payload.lease_generation = 99;
    assert!(
        verify_offline_ed25519_lease(&tampered, raw_pk, "task_001", "agent-offline", 4100).is_err(),
        "tampered lease must fail closed"
    );

    // Expired lease rejected.
    assert!(
        verify_offline_ed25519_lease(&valid_lease, raw_pk, "task_001", "agent-offline", 4600)
            .is_err(),
        "expired lease must fail closed"
    );

    // Wrong key rejected.
    let wrong_pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).expect("gen wrong ed25519");
    let wrong_kp = Ed25519KeyPair::from_pkcs8(wrong_pkcs8.as_ref()).expect("parse wrong ed25519");
    assert!(
        verify_offline_ed25519_lease(
            &valid_lease,
            wrong_kp.public_key().as_ref(),
            "task_001",
            "agent-offline",
            4100
        )
        .is_err(),
        "wrong public key must fail closed"
    );
}

// ============================================================================
// Test 4: Migration #2770 read-only dry-run, authoring_bindings parity,
//         and finalize_migration + post-finalize verification
// ============================================================================

fn seed_legacy_sqlite_project(project_root: &Path) -> PathBuf {
    init_git_project(project_root, legacy_sqlite_config_toml());
    let data_dir = project_root.join(".decapod").join("data");
    fs::create_dir_all(&data_dir).expect("mkdir .decapod/data");
    let db_path = data_dir.join("decapod.db");
    let conn = db_connect(&db_path.to_string_lossy()).expect("open legacy decapod.db");
    conn.execute_batch(
        "CREATE TABLE tasks (
            id TEXT PRIMARY KEY,
            hash TEXT NOT NULL DEFAULT '',
            title TEXT NOT NULL,
            description TEXT NOT NULL DEFAULT '',
            status TEXT NOT NULL DEFAULT 'open',
            priority TEXT NOT NULL DEFAULT 'medium',
            category TEXT NOT NULL DEFAULT 'code',
            component TEXT NOT NULL DEFAULT 'core',
            scope TEXT NOT NULL DEFAULT 'repo',
            dir_path TEXT NOT NULL DEFAULT '.',
            owner TEXT NOT NULL DEFAULT '',
            ref TEXT NOT NULL DEFAULT '',
            parent_task_id TEXT,
            due TEXT,
            one_shot INTEGER NOT NULL DEFAULT 0,
            tags TEXT NOT NULL DEFAULT '[]',
            assigned_to TEXT,
            lease_generation INTEGER NOT NULL DEFAULT 0,
            lease_expires_at INTEGER,
            revision INTEGER NOT NULL DEFAULT 1,
            intent_anchor TEXT NOT NULL DEFAULT '',
            created_at TEXT NOT NULL DEFAULT '1700000000Z',
            updated_at TEXT NOT NULL DEFAULT '1700000000Z',
            completed_at TEXT
        );
        CREATE TABLE authoring_bindings (
            worktree_id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL,
            agent_id TEXT NOT NULL,
            lease_generation INTEGER NOT NULL,
            branch TEXT NOT NULL,
            repository_id TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            ownership_kind TEXT NOT NULL DEFAULT 'decapod_managed',
            external_ref TEXT
        );",
    )
    .expect("create legacy tables");

    conn.execute(
        "INSERT INTO tasks (id, title, status, assigned_to, lease_generation)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            "code_legacy_1",
            "Migrate authoring bindings",
            "open",
            "agent-1",
            2i64
        ],
    )
    .expect("insert task 1");
    conn.execute(
        "INSERT INTO tasks (id, title, status) VALUES (?1, ?2, ?3)",
        params!["code_legacy_2", "Completed legacy task", "done"],
    )
    .expect("insert task 2");

    conn.execute(
        "INSERT INTO authoring_bindings (worktree_id, task_id, agent_id, lease_generation, branch, repository_id, updated_at, ownership_kind)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            "wt-legacy-001",
            "code_legacy_1",
            "agent-1",
            2i64,
            "agent/agent-1/code_legacy_1",
            "repo-legacy-qual",
            "1700000010Z",
            "decapod_managed"
        ],
    )
    .expect("insert authoring binding 1");
    conn.execute(
        "INSERT INTO authoring_bindings (worktree_id, task_id, agent_id, lease_generation, branch, repository_id, updated_at, ownership_kind)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            "wt-legacy-002",
            "code_legacy_2",
            "agent-2",
            1i64,
            "agent/agent-2/code_legacy_2",
            "repo-legacy-qual",
            "1700000011Z",
            "decapod_managed"
        ],
    )
    .expect("insert authoring binding 2");

    drop(conn);
    db_path
}

#[test]
fn migration_2770_readonly_authoring_bindings_and_state_finalize() {
    let tmp = TempDir::new().expect("tempdir");
    let project_root = tmp.path().join("legacy-proj");
    let db_path = seed_legacy_sqlite_project(&project_root);

    let state_cfg = StateRepoConfig::default();
    let opts = MigrationOptions::default();

    // 4a. Read-only dry_run_migration must leave decapod.db byte-identical (SHA-256).
    let sha_before = sha256_file_hex(&db_path);
    let dry_report =
        dry_run_migration(&project_root, &state_cfg, None, &opts).expect("dry_run_migration");
    let sha_after = sha256_file_hex(&db_path);
    assert_eq!(
        sha_before, sha_after,
        "dry_run_migration must not modify decapod.db bytes"
    );
    assert!(dry_report.tables_discovered >= 2);
    assert_eq!(dry_report.active_tasks_count, 1);
    assert_eq!(dry_report.completed_tasks_count, 1);

    // 4b. migrate_sqlite_to_sidecar migrates authoring_bindings -> .local/witnesses.db + passes verify_migration.
    let receipt = migrate_sqlite_to_sidecar(&project_root, &state_cfg, None, &opts)
        .expect("migrate_sqlite_to_sidecar");
    assert!(receipt.verified_parity);
    assert!(!receipt.backup_retired);

    let witness_db_path = receipt
        .target_state_repo
        .join(".local")
        .join("witnesses.db");
    let ws = HostWitnessStore::open_isolated(&witness_db_path).expect("open migrated witnesses.db");
    let migrated_bindings = ws
        .list(Some(WitnessKind::AuthoringBinding))
        .expect("list migrated authoring bindings");
    assert_eq!(
        migrated_bindings.len(),
        2,
        "expected both authoring_bindings rows migrated into witnesses.db"
    );

    let verify_before = verify_migration(&project_root, &receipt).expect("verify pre-finalize");
    assert!(verify_before.verified_ok);
    assert!(verify_before.backup_sha256_intact);
    assert!(!verify_before.backup_retired);
    assert_eq!(
        verify_before
            .live_query_checks
            .get("authoring_bindings_parity"),
        Some(&true),
        "expected authoring_bindings_parity == true, got {:?}",
        verify_before.live_query_checks
    );

    // 4c. finalize_migration(dry_run=true) reports eligible backup + rollback warning without deleting.
    let fin_dry = finalize_migration(&project_root, true, false).expect("finalize dry_run");
    assert!(fin_dry.dry_run);
    assert!(!fin_dry.finalized);
    assert!(!fin_dry.backup_retired);
    assert!(fin_dry.reclaimable_bytes > 0);
    assert!(
        fin_dry
            .eligible_paths
            .iter()
            .any(|p| p.ends_with("decapod.db.pre-v1-backup")),
        "eligible_paths should include decapod.db.pre-v1-backup: {:?}",
        fin_dry.eligible_paths
    );
    assert!(
        fin_dry
            .rollback_loss_warning
            .contains("decapod state rollback"),
        "expected rollback loss warning"
    );
    assert!(
        receipt.backup_db_path.exists(),
        "dry_run finalize must not delete backup"
    );

    // 4d. finalize_migration(dry_run=false, confirm=true) removes ONLY backup & empty .decapod/data/.
    let fin = finalize_migration(&project_root, false, true).expect("finalize confirm");
    assert!(!fin.dry_run);
    assert!(fin.finalized);
    assert!(fin.backup_retired);
    assert!(fin.rollback_disabled);
    assert!(fin.reclaimed_bytes > 0);
    assert!(
        !receipt.backup_db_path.exists(),
        "decapod.db.pre-v1-backup must be removed after finalize"
    );
    let leftover: Vec<String> = if project_root.join(".decapod/data").exists() {
        fs::read_dir(project_root.join(".decapod/data"))
            .expect("read .decapod/data")
            .map(|e| e.expect("entry").file_name().to_string_lossy().to_string())
            .collect()
    } else {
        Vec::new()
    };
    assert!(
        !project_root.join(".decapod/data").exists(),
        "empty .decapod/data/ must be removed after finalize; leftover={leftover:?}"
    );

    // Rollback must fail closed with ROLLBACK_DISABLED_AFTER_FINALIZE.
    let rb_err = rollback_migration(&project_root).expect_err("rollback after finalize must fail");
    assert!(
        rb_err
            .to_string()
            .contains("ROLLBACK_DISABLED_AFTER_FINALIZE"),
        "expected ROLLBACK_DISABLED_AFTER_FINALIZE, got: {rb_err}"
    );

    // Reload updated receipt from witnesses.db and verify post-finalization passes.
    let raw_receipt = ws
        .read_host_meta(MIGRATION_META_NS, MIGRATION_RECEIPT_META_KEY)
        .expect("read receipt meta")
        .expect("receipt meta exists");
    let finalized_receipt: MigrationReceipt =
        serde_json::from_str(&raw_receipt).expect("parse finalized receipt");
    assert!(finalized_receipt.backup_retired);

    let verify_after =
        verify_migration(&project_root, &finalized_receipt).expect("verify post-finalize");
    assert!(
        verify_after.verified_ok,
        "verify_migration must still pass post-finalization: {verify_after:?}"
    );
    assert!(verify_after.backup_retired);

    // 4e. Separate fixture: manually deleted UN-FINALIZED backup MUST fail verification.
    let unfinalized_root = tmp.path().join("legacy-unfinalized");
    seed_legacy_sqlite_project(&unfinalized_root);
    let receipt2 = migrate_sqlite_to_sidecar(&unfinalized_root, &state_cfg, None, &opts)
        .expect("migrate second fixture");
    assert!(!receipt2.backup_retired);
    fs::remove_file(&receipt2.backup_db_path).expect("manually delete un-finalized backup");

    let verify_tampered =
        verify_migration(&unfinalized_root, &receipt2).expect("verify missing un-finalized backup");
    assert!(
        !verify_tampered.verified_ok,
        "manually deleted un-finalized backup must fail verify_migration"
    );
    assert!(
        !verify_tampered.backup_sha256_intact,
        "backup_sha256_intact must be false when un-finalized backup is missing"
    );
}

// ============================================================================
// Test 5: Offline plugin release provenance verification
// ============================================================================

fn build_ed25519_trust_and_envelope(
    kp: &Ed25519KeyPair,
    payload: PluginReleaseProvenancePayload,
    is_test_key: bool,
    allowed_builders: Vec<String>,
) -> (PluginPlatformTrustRoot, PluginReleaseEnvelope) {
    let raw_pk = kp.public_key().as_ref();
    let pk_fp = sha256_prefixed(raw_pk);
    let payload_sha256 = payload.payload_sha256().expect("payload sha256");
    let sig = kp.sign(&payload.signing_input().expect("signing input"));

    let trust_root = PluginPlatformTrustRoot {
        key_id: payload.key_id.clone(),
        key_epoch: payload.key_epoch,
        min_accepted_epoch: 1,
        lifecycle_state: "active".to_string(),
        sig_alg: "ed25519".to_string(),
        public_key_encoding: "raw_base64".to_string(),
        public_key_b64: base64_std_encode(raw_pk),
        public_key_fingerprint: pk_fp.clone(),
        is_test_key,
        allowed_builder_identities: allowed_builders,
    };
    let envelope = PluginReleaseEnvelope {
        schema: PLUGIN_RELEASE_ENVELOPE_SCHEMA.to_string(),
        key_id: payload.key_id.clone(),
        key_epoch: payload.key_epoch,
        sig_alg: "ed25519".to_string(),
        public_key_fingerprint: pk_fp,
        payload_sha256,
        signature_hex: encode_hex_lower(sig.as_ref()),
        payload,
    };
    (trust_root, envelope)
}

fn build_p256_trust_and_envelope(
    kp: &EcdsaKeyPair,
    rng: &SystemRandom,
    payload: PluginReleaseProvenancePayload,
    allowed_builders: Vec<String>,
) -> (PluginPlatformTrustRoot, PluginReleaseEnvelope) {
    let raw_pk = kp.public_key().as_ref();
    let mut spki_pk = Vec::with_capacity(ECDSA_P256_SPKI_DER_PREFIX.len() + raw_pk.len());
    spki_pk.extend_from_slice(&ECDSA_P256_SPKI_DER_PREFIX);
    spki_pk.extend_from_slice(raw_pk);
    let pk_fp = sha256_prefixed(&spki_pk);
    let payload_sha256 = payload.payload_sha256().expect("payload sha256");
    let sig = kp
        .sign(rng, &payload.signing_input().expect("signing input"))
        .expect("sign p256");

    let trust_root = PluginPlatformTrustRoot {
        key_id: payload.key_id.clone(),
        key_epoch: payload.key_epoch,
        min_accepted_epoch: 1,
        lifecycle_state: "active".to_string(),
        sig_alg: "ecdsa_p256_sha256".to_string(),
        public_key_encoding: "spki_der_base64".to_string(),
        public_key_b64: base64_std_encode(&spki_pk),
        public_key_fingerprint: pk_fp.clone(),
        is_test_key: false,
        allowed_builder_identities: allowed_builders,
    };
    let envelope = PluginReleaseEnvelope {
        schema: PLUGIN_RELEASE_ENVELOPE_SCHEMA.to_string(),
        key_id: payload.key_id.clone(),
        key_epoch: payload.key_epoch,
        sig_alg: "ecdsa_p256_sha256".to_string(),
        public_key_fingerprint: pk_fp,
        payload_sha256,
        signature_hex: encode_hex_lower(sig.as_ref()),
        payload,
    };
    (trust_root, envelope)
}

fn assert_prior_install_intact(
    prior: &InstalledPluginRecord,
    expected_artifact: &[u8],
    expected_manifest: &[u8],
) {
    assert_eq!(
        fs::read(prior.installed_path.join("plugin.bin")).expect("read prior plugin.bin"),
        expected_artifact,
        "prior accepted plugin.bin must remain intact after rejection"
    );
    assert_eq!(
        fs::read(prior.installed_path.join("manifest.json")).expect("read prior manifest.json"),
        expected_manifest,
        "prior accepted manifest.json must remain intact after rejection"
    );
}

#[test]
fn offline_plugin_release_provenance_verification_1093() {
    let tmp = TempDir::new().expect("tempdir");
    let install_root = tmp.path().join("plugins");
    let rng = SystemRandom::new();

    let ed_pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).expect("gen ed25519");
    let ed_kp = Ed25519KeyPair::from_pkcs8(ed_pkcs8.as_ref()).expect("parse ed25519");

    let p256_pkcs8 =
        EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).expect("gen p256");
    let p256_kp =
        EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, p256_pkcs8.as_ref(), &rng)
            .expect("parse p256");

    let artifact_v1 = b"wasm-plugin-binary-v1.0.0";
    let manifest_v1 = br#"{"plugin_id":"decapod.sample","version":"1.0.0"}"#;
    let allowed_builders = vec![
        "https://github.com/DecapodLabs/plugin-builder/.github/workflows/release.yml@refs/tags/v1"
            .to_string(),
    ];

    let mut allowed_caps = BTreeSet::new();
    allowed_caps.insert("read_workspace".to_string());

    let base_payload = PluginReleaseProvenancePayload {
        schema: PLUGIN_RELEASE_PROVENANCE_SCHEMA.to_string(),
        plugin_id: "decapod.sample".to_string(),
        plugin_version: "1.0.0".to_string(),
        workflow_rev: "refs/tags/v1".to_string(),
        source_commit: "a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2".to_string(),
        builder_identity: allowed_builders[0].clone(),
        dependencies_digest: sha256_prefixed(b"deps-lock-v1"),
        target_triple: "aarch64-apple-darwin".to_string(),
        artifact_digest: sha256_prefixed(artifact_v1),
        manifest_digest: sha256_prefixed(manifest_v1),
        capabilities: vec!["read_workspace".to_string()],
        inventory_ref: "inventory/plugins/v1".to_string(),
        conformance_digest: sha256_prefixed(b"conformance-v1"),
        conformance_passed: true,
        build_status: PluginBuildStatus::Succeeded,
        key_id: "prod-release-k1".to_string(),
        key_epoch: 2,
        sig_alg: "ed25519".to_string(),
        issued_at_epoch: 5000,
        expires_at_epoch: 6000,
    };

    let base_req = PluginReleaseVerificationRequest {
        expected_plugin_id: "decapod.sample".to_string(),
        expected_target_triple: "aarch64-apple-darwin".to_string(),
        expected_artifact_bytes_digest: sha256_prefixed(artifact_v1),
        expected_manifest_bytes_digest: sha256_prefixed(manifest_v1),
        allowed_capabilities: allowed_caps.clone(),
        expected_inventory_ref: Some("inventory/plugins/v1".to_string()),
        production_mode: true,
        now_epoch: 5100,
        max_clock_skew_secs: 60,
    };

    // 5a. Valid Ed25519 signed provenance envelope stages cleanly.
    let (ed_trust, ed_env) = build_ed25519_trust_and_envelope(
        &ed_kp,
        base_payload.clone(),
        false,
        allowed_builders.clone(),
    );
    let prior_accepted = verify_and_stage_plugin_install(
        &ed_env,
        &ed_trust,
        &base_req,
        artifact_v1,
        manifest_v1,
        &install_root,
        None,
    )
    .expect("valid Ed25519 plugin install");
    assert_prior_install_intact(&prior_accepted, artifact_v1, manifest_v1);

    // 5b. Valid ECDSA P-256 signed provenance envelope stages cleanly.
    let artifact_v2 = b"wasm-plugin-binary-v2.0.0-p256";
    let manifest_v2 = br#"{"plugin_id":"decapod.sample","version":"2.0.0"}"#;
    let mut p256_payload = base_payload.clone();
    p256_payload.plugin_version = "2.0.0".to_string();
    p256_payload.artifact_digest = sha256_prefixed(artifact_v2);
    p256_payload.manifest_digest = sha256_prefixed(manifest_v2);
    p256_payload.key_id = "prod-p256-k2".to_string();
    p256_payload.sig_alg = "ecdsa_p256_sha256".to_string();
    let mut p256_req = base_req.clone();
    p256_req.expected_artifact_bytes_digest = sha256_prefixed(artifact_v2);
    p256_req.expected_manifest_bytes_digest = sha256_prefixed(manifest_v2);

    let (p256_trust, p256_env) =
        build_p256_trust_and_envelope(&p256_kp, &rng, p256_payload, allowed_builders.clone());
    let installed_p256 = verify_and_stage_plugin_install(
        &p256_env,
        &p256_trust,
        &p256_req,
        artifact_v2,
        manifest_v2,
        &install_root,
        Some(&prior_accepted),
    )
    .expect("valid P-256 plugin install");
    assert_eq!(installed_p256.plugin_version, "2.0.0");

    // 5c. Test-key rejection in production mode.
    let (test_trust, test_env) = build_ed25519_trust_and_envelope(
        &ed_kp,
        base_payload.clone(),
        true,
        allowed_builders.clone(),
    );
    let err = verify_and_stage_plugin_install(
        &test_env,
        &test_trust,
        &base_req,
        artifact_v1,
        manifest_v1,
        &install_root,
        Some(&prior_accepted),
    )
    .expect_err("test key rejected in production mode");
    assert_eq!(err.code(), "PLUGIN_TEST_KEY_REJECTED_IN_PRODUCTION");
    assert_prior_install_intact(&prior_accepted, artifact_v1, manifest_v1);

    // 5d. Mutated artifact bytes rejected.
    let err = verify_and_stage_plugin_install(
        &ed_env,
        &ed_trust,
        &base_req,
        b"tampered-artifact-bytes",
        manifest_v1,
        &install_root,
        Some(&prior_accepted),
    )
    .expect_err("mutated artifact rejected");
    assert_eq!(err.code(), "PLUGIN_ARTIFACT_DIGEST_MISMATCH");
    assert_prior_install_intact(&prior_accepted, artifact_v1, manifest_v1);

    // 5e. Mutated manifest bytes rejected.
    let err = verify_and_stage_plugin_install(
        &ed_env,
        &ed_trust,
        &base_req,
        artifact_v1,
        br#"{"plugin_id":"decapod.sample","version":"9.9.9"}"#,
        &install_root,
        Some(&prior_accepted),
    )
    .expect_err("mutated manifest rejected");
    assert_eq!(err.code(), "PLUGIN_MANIFEST_DIGEST_MISMATCH");
    assert_prior_install_intact(&prior_accepted, artifact_v1, manifest_v1);

    // 5f. Target triple mismatch rejected.
    let mut wrong_target_req = base_req.clone();
    wrong_target_req.expected_target_triple = "x86_64-unknown-linux-gnu".to_string();
    let err = verify_and_stage_plugin_install(
        &ed_env,
        &ed_trust,
        &wrong_target_req,
        artifact_v1,
        manifest_v1,
        &install_root,
        Some(&prior_accepted),
    )
    .expect_err("wrong target rejected");
    assert!(
        err.code().contains("TARGET"),
        "expected target mismatch error, got {}",
        err.code()
    );
    assert_prior_install_intact(&prior_accepted, artifact_v1, manifest_v1);

    // 5g. Untrusted builder identity rejected.
    let mut bad_builder_payload = base_payload.clone();
    bad_builder_payload.builder_identity = "https://evil.example/workflow.yml".to_string();
    let (bad_b_trust, bad_b_env) = build_ed25519_trust_and_envelope(
        &ed_kp,
        bad_builder_payload,
        false,
        allowed_builders.clone(),
    );
    let err = verify_and_stage_plugin_install(
        &bad_b_env,
        &bad_b_trust,
        &base_req,
        artifact_v1,
        manifest_v1,
        &install_root,
        Some(&prior_accepted),
    )
    .expect_err("untrusted builder rejected");
    assert_eq!(err.code(), "PLUGIN_BUILDER_IDENTITY_UNTRUSTED");
    assert_prior_install_intact(&prior_accepted, artifact_v1, manifest_v1);

    // 5h. Cancelled build rejected.
    let mut cancelled_payload = base_payload.clone();
    cancelled_payload.build_status = PluginBuildStatus::Cancelled;
    let (c_trust, c_env) = build_ed25519_trust_and_envelope(
        &ed_kp,
        cancelled_payload,
        false,
        allowed_builders.clone(),
    );
    let err = verify_and_stage_plugin_install(
        &c_env,
        &c_trust,
        &base_req,
        artifact_v1,
        manifest_v1,
        &install_root,
        Some(&prior_accepted),
    )
    .expect_err("cancelled build rejected");
    assert!(
        err.code().contains("CANCELLED"),
        "expected cancelled error, got {}",
        err.code()
    );
    assert_prior_install_intact(&prior_accepted, artifact_v1, manifest_v1);

    // 5i. Withdrawn build rejected.
    let mut withdrawn_payload = base_payload.clone();
    withdrawn_payload.build_status = PluginBuildStatus::Withdrawn;
    let (w_trust, w_env) = build_ed25519_trust_and_envelope(
        &ed_kp,
        withdrawn_payload,
        false,
        allowed_builders.clone(),
    );
    let err = verify_and_stage_plugin_install(
        &w_env,
        &w_trust,
        &base_req,
        artifact_v1,
        manifest_v1,
        &install_root,
        Some(&prior_accepted),
    )
    .expect_err("withdrawn build rejected");
    assert!(
        err.code().contains("WITHDRAWN"),
        "expected withdrawn error, got {}",
        err.code()
    );
    assert_prior_install_intact(&prior_accepted, artifact_v1, manifest_v1);

    // 5j. Stale/expired attestation rejected.
    let mut stale_req = base_req.clone();
    stale_req.now_epoch = 6001;
    let err = verify_and_stage_plugin_install(
        &ed_env,
        &ed_trust,
        &stale_req,
        artifact_v1,
        manifest_v1,
        &install_root,
        Some(&prior_accepted),
    )
    .expect_err("stale attestation rejected");
    assert_eq!(err.code(), "PLUGIN_PROVENANCE_STALE");
    assert_prior_install_intact(&prior_accepted, artifact_v1, manifest_v1);
}
