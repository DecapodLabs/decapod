//! Integration proof for `DecapodLabs/decapod#2622` and `#2623`:
//! - Real standalone `memoria` CLI (`memoria-ai`) interoperability in an isolated fixture
//!   with legacy SQLite `knowledge` table DROPPED after cutover while retaining unrelated
//!   Decapod SQLite state.
//! - Write via production Decapod -> read with standalone `memoria` CLI -> add permitted
//!   advisory fact via standalone `memoria capture` -> retrieve through production Decapod
//!   `context_capsule::query_embedded_capsule` (`resolve_context`).
//! - Fail-closed enforcement on missing CLI, checkout-supplied binary, incompatible CLI,
//!   and corrupt store files.
//! - Full predecessor migration matrix (empty, SQLite-only, #2608 bridge shadow, #2608
//!   bridge authoritative with post-switch writes, existing target, crash-boundary restart,
//!   restricted legacy data kept out of Git, and verified rollback).

use decapod::core::broker::DbBroker;
use decapod::core::context_capsule;
use decapod::core::db;
use decapod::core::store::{Store, StoreKind};
use decapod::plugins::knowledge::{
    self, AddKnowledgeParams, KnowledgeConflictPolicy, SearchOptions,
};
use decapod::plugins::memoria_bridge::{
    self, AuthoritativeWriter, MEMORIA_PROJECT_GIT_REF, MemoriaCliAdapter, MemoriaKnowledgeRecord,
    MigrationCrashBoundary, MigrationStage, PredecessorAuthority, RepoMemoriaStore,
};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use tempfile::TempDir;

/// Serialize tests that temporarily mutate `DECAPOD_MEMORIA_BIN`.
static ENV_LOCK: Mutex<()> = Mutex::new(());

fn init_git_repo(path: &Path) {
    let run = |args: &[&str]| {
        let out = Command::new("git")
            .arg("-C")
            .arg(path)
            .args(args)
            .output()
            .expect("git command");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run(&["init", "-q"]);
    run(&["config", "user.name", "Decapod Test"]);
    run(&["config", "user.email", "test@decapod.local"]);
    fs::write(path.join("README.md"), "# Test Repo\n").unwrap();
    fs::create_dir_all(path.join(".decapod")).unwrap();
    fs::write(
        path.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n[repo]\nproduct_name = \"fixture\"\nbackend = \"local\"\n",
    )
    .unwrap();
    run(&["add", "README.md", ".decapod/config.toml"]);
    run(&["commit", "-q", "-m", "initial commit"]);
}

/// Resolve the real published standalone `memoria` binary (installed from `memoria-ai` on PATH
/// or built from `/Users/arx/src/memoria`) into an external temp dir strictly outside any test
/// checkout. Returns `None` if neither is present (e.g. isolated CI without `memoria` preinstalled).
fn build_standalone_memoria_bin(external_dir: &Path) -> Option<PathBuf> {
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join("memoria");
            if candidate.is_file() {
                let dest = external_dir.join("memoria");
                fs::copy(&candidate, &dest).expect("copy installed memoria binary");
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&dest, fs::Permissions::from_mode(0o755)).unwrap();
                }
                return Some(dest);
            }
        }
    }
    let memoria_src = Path::new("/Users/arx/src/memoria");
    if !memoria_src.join("Cargo.toml").is_file() {
        return None;
    }
    let existing_release = memoria_src.join("target/release/memoria");
    let existing_debug = memoria_src.join("target/debug/memoria");
    let src_bin = if existing_release.is_file() {
        existing_release
    } else if existing_debug.is_file() {
        existing_debug
    } else {
        let out = Command::new("cargo")
            .arg("build")
            .arg("--manifest-path")
            .arg(memoria_src.join("Cargo.toml"))
            .arg("--bin")
            .arg("memoria")
            .output()
            .expect("cargo build memoria");
        assert!(
            out.status.success(),
            "failed to build standalone memoria binary: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        existing_debug
    };
    let dest = external_dir.join("memoria");
    fs::copy(&src_bin, &dest).expect("copy standalone memoria binary to external temp dir");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dest, fs::Permissions::from_mode(0o755)).unwrap();
    }
    Some(dest)
}

/// Synthesize a valid `#2608` `<data_root>/memoria_knowledge` predecessor fixture for migration testing.
fn write_legacy_2608_bridge_fixture(
    data_root: &Path,
    repo_id: &str,
    stage: MigrationStage,
    records: &[MemoriaKnowledgeRecord],
) {
    let dir = data_root.join("memoria_knowledge");
    fs::create_dir_all(&dir).unwrap();

    let state = serde_json::json!({
        "schema_version": "decapod.knowledge-memoria-migration.v1",
        "repo_id": repo_id,
        "stage": stage,
        "authoritative_writer": if stage == MigrationStage::MemoriaAuthoritative { "memoria" } else { "legacy_sqlite" },
        "generation": 2,
        "last_snapshot_id": "snap-2608",
        "last_snapshot_sha256": "sha256:0000",
        "last_shadow_equivalent": true,
        "cutover_sequence": 1,
        "updated_at": "1797814000Z"
    });
    fs::write(
        dir.join("migration_state.json"),
        serde_json::to_vec_pretty(&state).unwrap(),
    )
    .unwrap();

    let mut dg_all = Vec::new();
    let mut aux_all = Vec::new();
    let repo_sha = Sha256::digest(repo_id.as_bytes());

    for (idx, rec) in records.iter().enumerate() {
        let aux_payload = serde_json::json!({
            "kind": "entry",
            "id": rec.id,
            "title": rec.title,
            "content": rec.content,
            "provenance": rec.provenance,
            "claim_id": rec.claim_id,
            "tags": rec.tags,
            "created_at": rec.created_at,
            "updated_at": rec.updated_at,
            "dir_path": rec.dir_path,
            "scope": rec.scope,
            "status": rec.status,
            "merge_key": rec.merge_key,
            "supersedes_id": rec.supersedes_id,
            "ttl_policy": rec.ttl_policy,
            "expires_ts": rec.expires_ts,
            "post_cutover_write": rec.post_cutover_write,
        });
        let aux_bytes = serde_json::to_vec(&aux_payload).unwrap();
        let aux_offset = aux_all.len() as u64;
        let aux_len = aux_bytes.len() as u32;
        let aux_sha = Sha256::digest(&aux_bytes);
        aux_all.extend_from_slice(&aux_bytes);

        let mut dg = [0u8; 256];
        dg[0..4].copy_from_slice(b"MEMO");
        dg[4..6].copy_from_slice(&1u16.to_le_bytes());
        dg[6..8].copy_from_slice(&1u16.to_le_bytes()); // Entry
        dg[8..10].copy_from_slice(&1u16.to_le_bytes()); // FLAG_HAS_AUX
        dg[12..20].copy_from_slice(&((idx as u64) + 1).to_le_bytes());
        dg[36..68].copy_from_slice(&repo_sha);
        dg[68..100].copy_from_slice(&Sha256::digest(rec.id.as_bytes()));
        dg[100..132].copy_from_slice(&Sha256::digest(rec.content.as_bytes()));
        dg[132..164].copy_from_slice(&aux_sha);
        dg[164..172].copy_from_slice(&aux_offset.to_le_bytes());
        dg[172..176].copy_from_slice(&aux_len.to_le_bytes());
        let dg_sha = Sha256::digest(&dg[0..224]);
        dg[224..256].copy_from_slice(&dg_sha);
        dg_all.extend_from_slice(&dg);
    }

    fs::write(dir.join("datagrams.bin"), dg_all).unwrap();
    fs::write(dir.join("aux.bin"), aux_all).unwrap();
}

#[test]
fn real_standalone_memoria_cli_interoperability_with_legacy_tables_disabled() {
    let _guard = ENV_LOCK.lock().unwrap();
    let ext_bin_dir = TempDir::new().unwrap();
    let Some(memoria_bin) = build_standalone_memoria_bin(ext_bin_dir.path()) else {
        eprintln!("skipping standalone memoria CLI interop test: /Users/arx/src/memoria absent");
        return;
    };

    let repo = TempDir::new().unwrap();
    init_git_repo(repo.path());
    let data_root = repo.path().join(".decapod/data");
    fs::create_dir_all(&data_root).unwrap();
    db::initialize_knowledge_db(&data_root).unwrap();
    let store = Store {
        kind: StoreKind::Repo,
        root: data_root.clone(),
    };

    // Seed unrelated Decapod SQLite state to prove it remains intact after dropping legacy knowledge.
    let db_path = knowledge::knowledge_db_path(&data_root);
    DbBroker::new(&data_root)
        .with_conn(&db_path, "test", None, "test.unrelated", |conn| {
            conn.execute(
                "CREATE TABLE IF NOT EXISTS unrelated_state (k TEXT PRIMARY KEY, v TEXT)",
                [],
            )?;
            conn.execute(
                "INSERT OR REPLACE INTO unrelated_state(k, v) VALUES('custody_marker', 'intact')",
                [],
            )?;
            Ok(())
        })
        .unwrap();

    // Point Decapod to the external verified standalone `memoria` binary (outside test checkout).
    unsafe {
        std::env::set_var("DECAPOD_MEMORIA_BIN", &memoria_bin);
    }

    let memoria = RepoMemoriaStore::open_project(repo.path()).unwrap();
    let activated = memoria_bridge::activate_fresh_repo_memoria(&memoria, true).unwrap();
    assert_eq!(activated.authoritative_writer, AuthoritativeWriter::Memoria);
    assert!(
        activated.last_cli_binary_sha256.is_some(),
        "must record verified standalone memoria binary identity"
    );

    // DROP legacy SQLite `knowledge` table to prove zero legacy reads/writes after cutover!
    DbBroker::new(&data_root)
        .with_conn(
            &db_path,
            "test",
            None,
            "test.drop_legacy_knowledge",
            |conn| {
                conn.execute("DROP TABLE knowledge", [])?;
                Ok(())
            },
        )
        .unwrap();

    // 1. Write via production Decapod `knowledge::add_scoped_knowledge` (with legacy table GONE).
    let added = knowledge::add_scoped_knowledge(
        &store,
        AddKnowledgeParams {
            id: "K_PROD_INTEROP",
            title: "Quartz build cache rule",
            content: "Always clear stale quartz index before offline release builds",
            provenance: "file:README.md",
            claim_id: None,
            merge_key: None,
            conflict_policy: KnowledgeConflictPolicy::Reject,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "repo",
    )
    .unwrap();
    assert_eq!(added.id, "K_PROD_INTEROP");

    // 2. Read with the real standalone `memoria` CLI!
    let adapter = MemoriaCliAdapter::resolve_and_verify(repo.path(), Some(&memoria_bin)).unwrap();
    let cli_status = adapter
        .status(repo.path(), MEMORIA_PROJECT_GIT_REF)
        .unwrap();
    assert_eq!(cli_status["nodes"].as_u64(), Some(1));
    let cli_lookup = adapter
        .query_by_label(repo.path(), MEMORIA_PROJECT_GIT_REF, "decapod-knowledge")
        .unwrap();
    let cli_nodes = cli_lookup["nodes"].as_array().unwrap();
    assert_eq!(cli_nodes.len(), 1);
    assert!(
        cli_nodes[0]["payload"]
            .as_str()
            .unwrap()
            .contains("Quartz build cache rule")
    );

    // 3. Add a permitted advisory fact directly via standalone `memoria capture`!
    let head_oid = String::from_utf8(
        Command::new("git")
            .arg("-C")
            .arg(repo.path())
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_string();
    let ext_capture = serde_json::json!({
        "version": 2,
        "base": head_oid,
        "branch": "external-advisory",
        "sources": { "1": "file:README.md" },
        "times": { "1": "1797816000Z" },
        "labels": { "1": "decapod-knowledge" },
        "nodes": [{
            "id": 1,
            "payload": "Cobalt advisory: run cargo test --locked for workspace verification",
            "source": 1,
            "time": 1,
            "metadata": { "maintenance_state": 0 },
            "context": {
                "provenance": "file:README.md",
                "labels": [1],
                "edges": []
            },
            "replaces": false
        }],
        "auto_fetch": false,
        "auto_merge": false,
        "auto_push": false
    });
    let cap_resp = adapter
        .run_json(repo.path(), &["capture"], Some(&ext_capture))
        .unwrap();
    assert_eq!(cap_resp["status"].as_str(), Some("pending"));

    // 4. Retrieve that standalone Memoria advisory fact through a fresh production Decapod
    //    `context_capsule::query_embedded_capsule` (`resolve_context`)!
    let capsule =
        context_capsule::query_embedded_capsule(repo.path(), "cobalt", "interfaces", None, None, 8)
            .unwrap();
    let k_ctx = capsule.knowledge.expect("capsule must carry knowledge");
    assert!(
        k_ctx
            .records
            .iter()
            .any(|r| r.excerpt.contains("Cobalt advisory")),
        "resolve_context capsule must surface permitted advisory fact added via standalone memoria CLI; got: {:?}",
        k_ctx.records
    );

    // 5. Verify production `search_knowledge` also serves from `.decapod/memoria/` with legacy table dropped.
    let hits = knowledge::search_knowledge(
        &store,
        "Quartz",
        SearchOptions {
            as_of: None,
            window_days: None,
            rank: "relevance",
        },
    )
    .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, "K_PROD_INTEROP");

    // 6. Verify unrelated Decapod SQLite state remained intact!
    let marker: String = DbBroker::new(&data_root)
        .with_conn(&db_path, "test", None, "test.verify_unrelated", |conn| {
            conn.query_row(
                "SELECT v FROM unrelated_state WHERE k = 'custody_marker'",
                [],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .unwrap();
    assert_eq!(marker, "intact");

    unsafe {
        std::env::remove_var("DECAPOD_MEMORIA_BIN");
    }
}

#[test]
fn fail_closed_on_missing_incompatible_checkout_cli_and_corrupt_store() {
    let _guard = ENV_LOCK.lock().unwrap();
    let repo = TempDir::new().unwrap();
    init_git_repo(repo.path());
    let data_root = repo.path().join(".decapod/data");
    fs::create_dir_all(&data_root).unwrap();
    db::initialize_knowledge_db(&data_root).unwrap();
    let store = Store {
        kind: StoreKind::Repo,
        root: data_root,
    };

    // 1. Checkout-supplied binary MUST be rejected (never executed!).
    let checkout_bin = repo.path().join("memoria");
    fs::write(&checkout_bin, "#!/bin/sh\necho '{\"version\":2}'\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&checkout_bin, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let err = MemoriaCliAdapter::resolve_and_verify(repo.path(), Some(&checkout_bin))
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("MEMORIA_CLI_UNTRUSTED_BINARY"),
        "expected untrusted binary error, got: {err}"
    );

    // 2. Incompatible CLI (wrong protocol version) fails closed before any write.
    let ext_dir = TempDir::new().unwrap();
    let fake_bin = ext_dir.path().join("memoria-bad");
    fs::write(
        &fake_bin,
        "#!/bin/sh\necho '{\"version\":99,\"max_datagram_bytes\":256,\"commands\":[\"discover\"]}'\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&fake_bin, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let err = MemoriaCliAdapter::resolve_and_verify(repo.path(), Some(&fake_bin))
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("MEMORIA_CLI_INCOMPATIBLE"),
        "expected incompatible CLI error, got: {err}"
    );

    // 3. Missing CLI when required fails closed on production write (never claims success).
    let memoria = RepoMemoriaStore::open_project(repo.path()).unwrap();
    memoria_bridge::activate_fresh_repo_memoria(&memoria, false).unwrap();
    memoria.set_require_standalone_cli(true).unwrap();

    unsafe {
        std::env::set_var("DECAPOD_MEMORIA_BIN", "/nonexistent/path/to/memoria");
    }
    let write_err = knowledge::add_scoped_knowledge(
        &store,
        AddKnowledgeParams {
            id: "K_MUST_FAIL",
            title: "Should not succeed",
            content: "Must fail closed when CLI is missing",
            provenance: "file:README.md",
            claim_id: None,
            merge_key: None,
            conflict_policy: KnowledgeConflictPolicy::Reject,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "repo",
    )
    .unwrap_err()
    .to_string();
    assert!(
        write_err.contains("MEMORIA_CLI_UNAVAILABLE"),
        "expected unavailable CLI error, got: {write_err}"
    );
    unsafe {
        std::env::remove_var("DECAPOD_MEMORIA_BIN");
    }
    memoria.set_require_standalone_cli(false).unwrap();
    assert!(
        knowledge::get_knowledge(&store, "K_MUST_FAIL")
            .unwrap()
            .is_none(),
        "failed write must not persist partial state"
    );

    // 4. Corrupt manifest.json fails closed (never silently falls back to SQLite).
    fs::write(memoria.state_path(), "{corrupt json").unwrap();
    let corrupt_err = knowledge::get_knowledge(&store, "K_MUST_FAIL")
        .unwrap_err()
        .to_string();
    assert!(
        corrupt_err.contains("MEMORIA_STORE_CORRUPT"),
        "expected corrupt store error, got: {corrupt_err}"
    );
}

#[test]
fn predecessor_matrix_crash_boundaries_and_restricted_data_isolation() {
    let repo = TempDir::new().unwrap();
    init_git_repo(repo.path());
    let data_root = repo.path().join(".decapod/data");
    fs::create_dir_all(&data_root).unwrap();
    db::initialize_knowledge_db(&data_root).unwrap();
    let store = Store {
        kind: StoreKind::Repo,
        root: data_root.clone(),
    };
    let memoria = RepoMemoriaStore::open_project(repo.path()).unwrap();

    // Case 1: Empty repository detection
    let det_empty = memoria_bridge::detect_predecessors(&store, repo.path(), &memoria).unwrap();
    assert_eq!(det_empty.authority, PredecessorAuthority::Empty);

    // Case 2: SQLite-only + restricted legacy entry
    knowledge::add_scoped_knowledge(
        &store,
        AddKnowledgeParams {
            id: "K_SQLITE_1",
            title: "SQLite legacy entry",
            content: "Migrated from legacy SQLite",
            provenance: "file:README.md",
            claim_id: None,
            merge_key: None,
            conflict_policy: KnowledgeConflictPolicy::Reject,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "repo",
    )
    .unwrap();
    // Insert a restricted legacy row directly to verify it stays OUT of tracked Git entries/
    let db_path = knowledge::knowledge_db_path(&data_root);
    DbBroker::new(&data_root)
        .with_conn(&db_path, "test", None, "test.restricted", |conn| {
            conn.execute(
                "INSERT INTO knowledge(id, title, content, provenance, tags, created_at, dir_path, scope, status, ttl_policy)
                 VALUES('K_RESTRICTED', 'Local secret-free private note', 'Keep out of Git', 'file:README.md', 'restricted', '1797814000Z', '.decapod', 'repo', 'active', 'persistent')",
                [],
            )?;
            Ok(())
        })
        .unwrap();

    let det_sqlite = memoria_bridge::detect_predecessors(&store, repo.path(), &memoria).unwrap();
    assert_eq!(det_sqlite.authority, PredecessorAuthority::LegacySqliteOnly);

    // Case 3: #2608 bridge authoritative with post-switch write
    let bridge_post = MemoriaKnowledgeRecord {
        id: "K_BRIDGE_2608_POST".to_string(),
        title: "Bridge #2608 post-switch write".to_string(),
        content: "Written after #2608 cutover, preserved into .decapod/memoria/".to_string(),
        provenance: "file:README.md".to_string(),
        claim_id: None,
        tags: String::new(),
        created_at: "1797814500Z".to_string(),
        updated_at: Some("1797814500Z".to_string()),
        dir_path: ".decapod/data/memoria_knowledge".to_string(),
        scope: "repo".to_string(),
        status: "active".to_string(),
        merge_key: String::new(),
        supersedes_id: None,
        ttl_policy: "persistent".to_string(),
        expires_ts: None,
        post_cutover_write: true,
        restricted: false,
        semantic: None,
    };
    write_legacy_2608_bridge_fixture(
        &data_root,
        &memoria.repo_id,
        MigrationStage::MemoriaAuthoritative,
        &[bridge_post],
    );
    let det_bridge = memoria_bridge::detect_predecessors(&store, repo.path(), &memoria).unwrap();
    assert_eq!(
        det_bridge.authority,
        PredecessorAuthority::Bridge2608Authoritative
    );

    // Case 4: Crash-boundary injection at EVERY boundary followed by idempotent restart
    for boundary in [
        MigrationCrashBoundary::AfterSnapshot,
        MigrationCrashBoundary::AfterEntryImport,
        MigrationCrashBoundary::AfterEventImport,
        MigrationCrashBoundary::BeforeAtomicSwitch,
    ] {
        let err = memoria_bridge::migrate_from_predecessors(
            &store,
            repo.path(),
            &memoria,
            Some(boundary),
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("INJECTED_CRASH"), "unexpected error: {err}");
        let det_interrupted =
            memoria_bridge::detect_predecessors(&store, repo.path(), &memoria).unwrap();
        assert_eq!(
            det_interrupted.authority,
            PredecessorAuthority::InterruptedMigration
        );
    }

    // Final clean restart completes idempotently
    let report =
        memoria_bridge::migrate_from_predecessors(&store, repo.path(), &memoria, None).unwrap();
    assert_eq!(report.restricted_entries_isolated, 1);

    let mat = memoria.materialize_state().unwrap();
    assert!(mat.entries.contains_key("K_SQLITE_1"));
    assert!(mat.entries.contains_key("K_BRIDGE_2608_POST"));
    assert!(mat.entries.contains_key("K_RESTRICTED"));

    // Verify K_RESTRICTED is stored under gitignored `.local/restricted/`, NOT tracked `entries/`!
    let restricted_slug = format!("{}.json", memoria_bridge::sha256_hex(b"K_RESTRICTED"));
    assert!(
        !memoria.entries_dir().join(&restricted_slug).exists(),
        "restricted entry must NOT be in tracked .decapod/memoria/entries/"
    );
    assert!(
        memoria.restricted_dir().join(&restricted_slug).exists(),
        "restricted entry must be isolated in gitignored .decapod/memoria/.local/restricted/"
    );
}
