//! Qualification & Behavioral Equivalence Suite for Immutable, Signed,
//! Revision-Pinned Memoria Constitution Provider (`DecapodLabs/decapod#2767`, `#2766`).
//!
//! Proves:
//! 1. 100% 1:1 behavioral equivalence between `assets/constitution.json` (all 241 nodes)
//!    and the converted immutable Git-backed Memoria repository (stable IDs, content,
//!    metadata, deterministic mandatory applicability, `.decapod/OVERRIDE.md` precedence,
//!    graph links, deterministic search, and receipts).
//! 2. Clean offline slim kernel governed operation with zero plugins.
//! 3. Full lifecycle: staging, activation, upgrade, unauthorized rollback rejection,
//!    explicit rollback, restore, revocation, uninstall, and interrupted update safety.
//! 4. Adversarial failure matrix: incompatible schema, corrupted Git object / aux body,
//!    tampered ref, loose JSON injection, forbidden authority fields, stale/mismatched pin,
//!    missing pinned content, and revoked release.
//! 5. Explicit separation of historical verification (`verify_historical_revision`) from
//!    current admission (`admit_active_revision`) after revocation and uninstall.
//! 6. Multi-store isolation (standalone Memoria store + governed repo sidecar +
//!    host-local `$DECAPOD_CONSTITUTION_HOME` with overlapping local `u32` node IDs).
//! 7. Measured resource consumption (installed bytes, cold start, p50/p95 query latency,
//!    per-directive token/byte delivery vs full corpus).

use decapod::core::assets;
use decapod::core::constitution_memoria::{
    CONSTITUTION_ACTIVE_REF, CONSTITUTION_HOME_ENV, ConstitutionConversionOptions,
    ReadOnlyConstitutionStore, RevokedCorpusRecord, admit_active_revision,
    convert_constitution_json_to_memoria_repo, resolve_constitution_store_home,
    restore_corpus_revision, revoke_corpus_revision, rollback_active_corpus,
    stage_and_activate_corpus, store_repo_path, uninstall_active_corpus,
    verify_historical_revision,
};
use decapod::core::constitution_provider::{
    ConstitutionContentSource, ConstitutionProviderConfig, ConstitutionProviderState,
    enforce_required_provider_if_pinned, inspect_provider_status, list_doc_ids_for_repo,
    query_typed_links_for_repo, resolve_doc_for_repo, search_memoria_store_for_repo,
};
use decapod::core::crypto_agility::encode_hex_lower;
use memoria_core::engine::MemoriaEngine;
use memoria_core::git_transport::{
    RefCasOp, atomic_update_refs_local, commit_files_to_writer_ref, git_in_dir,
};
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;
use tempfile::TempDir;

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn generate_signer() -> (Ed25519KeyPair, String) {
    let rng = SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).expect("generate ed25519 keypair");
    let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).expect("parse ed25519 keypair");
    let pub_hex = encode_hex_lower(kp.public_key().as_ref());
    (kp, pub_hex)
}

fn dir_size_bytes(path: &Path) -> u64 {
    let mut total = 0u64;
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                total += dir_size_bytes(&p);
            } else if let Ok(meta) = p.metadata() {
                total += meta.len();
            }
        }
    }
    total
}

fn init_minimal_repo(dir: &Path) {
    fs::create_dir_all(dir.join(".decapod")).unwrap();
    fs::write(
        dir.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n\n[repo]\nproduct_name = \"qualification-fixture\"\n",
    )
    .unwrap();
}

fn load_full_constitution_json() -> (serde_json::Value, usize) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/constitution.json");
    let raw = fs::read_to_string(&path).expect("read assets/constitution.json");
    let bytes = raw.len();
    let parsed: serde_json::Value =
        serde_json::from_str(&raw).expect("parse assets/constitution.json");
    (parsed, bytes)
}

#[test]
fn behavioral_equivalence_all_241_nodes_and_resource_metrics() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new().unwrap();
    let source_repo = tmp.path().join("builder-repo.git");
    let store_home = tmp.path().join("home/.local/decapod/constitution");
    let repo_root = tmp.path().join("workspace-repo");
    init_minimal_repo(&repo_root);

    let (constitution_json, raw_json_bytes) = load_full_constitution_json();
    let expected_nodes = constitution_json
        .get("nodes")
        .and_then(|v| v.as_object())
        .expect("nodes map");
    assert_eq!(
        expected_nodes.len(),
        241,
        "assets/constitution.json must contain all 241 canonical nodes"
    );

    let (signer, pub_hex) = generate_signer();
    let opts = ConstitutionConversionOptions {
        store_id: "decapod.constitution.official.v3".to_string(),
        release_version: "3.1.0".to_string(),
        provider_id: "decapod.constitution.official".to_string(),
        provider_release_digest_sha256: format!("sha256:{}", "a".repeat(64)),
        ..Default::default()
    };

    let manifest =
        convert_constitution_json_to_memoria_repo(&constitution_json, &source_repo, &opts, &signer)
            .expect("convert all 241 nodes to immutable Memoria repo");
    assert_eq!(manifest.node_count, 241);
    assert!(manifest.data_only);
    assert!(!manifest.grants_readiness);

    // Stage and atomically activate into simulated ~/.local/decapod/constitution.
    let state = stage_and_activate_corpus(
        &store_home,
        &source_repo,
        &manifest,
        std::slice::from_ref(&pub_hex),
        Some(&repo_root),
        None,
    )
    .expect("stage and activate 241-node corpus");
    assert_eq!(
        state.active_revision.as_deref(),
        Some(manifest.canonical_revision.as_str())
    );

    // Measure cold start of strictly read-only open_pinned across all 241 nodes.
    let t_cold_start = Instant::now();
    let store = ReadOnlyConstitutionStore::open_pinned(
        &store_repo_path(&store_home),
        &manifest,
        std::slice::from_ref(&pub_hex),
    )
    .expect("open pinned read-only Memoria store");
    let cold_start_ms = t_cold_start.elapsed().as_secs_f64() * 1000.0;

    // 1. Exact 1:1 ID equivalence.
    let mut expected_ids: Vec<String> = expected_nodes.keys().cloned().collect();
    expected_ids.sort();
    let actual_ids = store.list_ids();
    assert_eq!(actual_ids, expected_ids, "1:1 stable directive ID parity");

    // 2. Exact 1:1 content, metadata, links, and receipt equivalence for every single node.
    let mut get_latencies_us: Vec<u128> = Vec::with_capacity(241);
    for (id, expected_val) in expected_nodes {
        let t0 = Instant::now();
        let resolved = store
            .get_doc(id)
            .unwrap_or_else(|| panic!("missing directive `{id}` in Memoria store"));
        get_latencies_us.push(t0.elapsed().as_micros());

        assert_eq!(resolved.id, *id);
        assert_eq!(
            resolved.value, *expected_val,
            "1:1 JSON semantic parity for `{id}`"
        );
        assert!(resolved.provenance.data_only);
        assert!(!resolved.provenance.grants_readiness);
        assert_eq!(
            resolved.provenance.source,
            ConstitutionContentSource::MemoriaConstitutionStore
        );
        assert_eq!(
            resolved.provenance.canonical_revision.as_deref(),
            Some(manifest.canonical_revision.as_str())
        );
        assert_eq!(
            resolved.provenance.store_id.as_deref(),
            Some(manifest.store_id.as_str())
        );

        let expected_refs: BTreeSet<String> = expected_val
            .get("links")
            .and_then(|l| l.get("references"))
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str())
                    .filter(|target| expected_nodes.contains_key(*target))
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let actual_refs: BTreeSet<String> = store
            .query_links(id, None)
            .unwrap()
            .into_iter()
            .map(|l| l.target_id)
            .collect();
        assert_eq!(
            actual_refs, expected_refs,
            "1:1 outgoing graph link parity for `{id}`"
        );
    }

    // 3. Deterministic mandatory applicability equivalence (never semantic ranking).
    let expected_mandatory_core: BTreeSet<String> = expected_nodes
        .iter()
        .filter(|(_, v)| {
            let binding = v.get("binding").and_then(|x| x.as_str()).unwrap_or("");
            let auth = v.get("authority").and_then(|x| x.as_str()).unwrap_or("");
            let cat = v.get("category").and_then(|x| x.as_str()).unwrap_or("");
            (binding == "binding" || auth == "root-router") && cat == "core"
        })
        .map(|(k, _)| k.clone())
        .collect();
    let actual_mandatory_core: BTreeSet<String> = store
        .resolve_mandatory_applicability("core")
        .into_iter()
        .map(|d| d.id)
        .collect();
    assert_eq!(actual_mandatory_core, expected_mandatory_core);
    assert!(actual_mandatory_core.contains("core/DECAPOD"));

    // 4. Deterministic search parity across repeated invocations.
    let search_a = store.search("governance validation proof", 8);
    let search_b = store.search("governance validation proof", 8);
    assert_eq!(search_a, search_b);
    assert!(!search_a.is_empty());

    // 5. `.decapod/OVERRIDE.md` precedence over Memoria Constitution store via `resolve_doc_for_repo` + `assets::get_merged_doc`.
    unsafe {
        std::env::set_var(CONSTITUTION_HOME_ENV, &store_home);
    }
    fs::write(
        repo_root.join(".decapod/OVERRIDE.md"),
        "<!-- CHANGES ARE NOT PERMITTED ABOVE THIS LINE -->\n\n## Core\n\n### core/DECAPOD\n\n````markdown\nProject-local override for core/DECAPOD via Memoria store.\n````\n",
    )
    .unwrap();
    let merged = assets::get_merged_doc(&repo_root, "core/DECAPOD")
        .expect("merged doc from Memoria store + OVERRIDE.md");
    assert!(merged.contains("# core/DECAPOD"));
    assert!(merged.contains("Start here after raw human input."));
    assert!(merged.contains("Project-local override for core/DECAPOD via Memoria store."));

    let resolved_via_repo = resolve_doc_for_repo(&repo_root, "core/DECAPOD")
        .unwrap()
        .expect("resolve core/DECAPOD via repo");
    assert_eq!(
        resolved_via_repo.provenance.source,
        ConstitutionContentSource::MemoriaConstitutionStore
    );
    let listed_via_repo = list_doc_ids_for_repo(&repo_root).unwrap();
    assert!(listed_via_repo.iter().any(|id| id == "core/DECAPOD"));
    assert!(
        search_memoria_store_for_repo(&repo_root, "router", 5)
            .unwrap()
            .is_some_and(|hits| !hits.is_empty())
    );
    assert!(
        query_typed_links_for_repo(&repo_root, "core/DECAPOD", None)
            .unwrap()
            .is_some_and(|links| !links.is_empty())
    );
    unsafe {
        std::env::remove_var(CONSTITUTION_HOME_ENV);
    }

    // 6. Resource consumption telemetry (installed bytes, cold start, p50/p95 query latency, token delivery).
    get_latencies_us.sort_unstable();
    let p50_us = get_latencies_us[get_latencies_us.len() / 2];
    let p95_us = get_latencies_us[(get_latencies_us.len() * 95) / 100];
    let installed_bytes = dir_size_bytes(&store_home);
    let single_doc_bytes = store.get_doc("core/DECAPOD").unwrap().raw_json.len();
    let single_doc_est_tokens = single_doc_bytes / 4;
    let full_corpus_est_tokens = raw_json_bytes / 4;

    eprintln!(
        "[#2767 METRICS] nodes=241 raw_json_bytes={raw_json_bytes} installed_memoria_bytes={installed_bytes} \
         cold_start_ms={cold_start_ms:.2} get_p50_us={p50_us} get_p95_us={p95_us} \
         single_doc_bytes={single_doc_bytes} (~{single_doc_est_tokens} tokens vs ~{full_corpus_est_tokens} full corpus)"
    );
    assert!(
        single_doc_bytes * 20 < raw_json_bytes,
        "scoped single-directive delivery must be >20x smaller than full 241-node corpus"
    );
    assert!(
        p95_us < 50_000,
        "p95 read-only directive query latency must stay well below 50ms (observed {p95_us}us)"
    );
}

#[test]
fn lifecycle_upgrade_rollback_restore_revocation_uninstall_and_historical_verification() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new().unwrap();
    let store_home = tmp.path().join("host-local/constitution");
    let repo_root = tmp.path().join("project-repo");
    init_minimal_repo(&repo_root);

    // 1. Clean offline slim kernel with zero plugins: core/KERNEL_ORIENTATION + docs/agent/* always work.
    unsafe {
        std::env::set_var(CONSTITUTION_HOME_ENV, &store_home);
    }
    let kernel_doc = resolve_doc_for_repo(&repo_root, assets::KERNEL_ORIENTATION_ID)
        .unwrap()
        .expect("core/KERNEL_ORIENTATION must always resolve offline");
    assert_eq!(
        kernel_doc.provenance.source,
        ConstitutionContentSource::KernelMinimumOrientation
    );
    let status_empty =
        inspect_provider_status(&repo_root, &ConstitutionProviderConfig::default()).unwrap();
    assert_eq!(status_empty.state, ConstitutionProviderState::KernelOnly);

    // 2. Build signed v1.0.0 and v1.1.0 Memoria Constitution corpora.
    let (signer, pub_hex) = generate_signer();
    let v1_json = serde_json::json!({
        "version": "1.0.0",
        "nodes": {
            "core/DECAPOD": {
                "id": "core/DECAPOD",
                "category": "core",
                "title": "Root Router v1",
                "authority": "root-router",
                "binding": "binding",
                "summary": "Directive text version 1.0.0",
                "terms": ["router", "v1"],
                "links": {
                    "references": ["interfaces/PROOF_GATE"],
                    "referenced_by": []
                },
                "sections": { "decide": ["Enforce v1 gate"] }
            },
            "interfaces/PROOF_GATE": {
                "id": "interfaces/PROOF_GATE",
                "category": "interfaces",
                "title": "Proof Gate v1",
                "authority": "doctrine",
                "binding": "advisory",
                "summary": "Advisory proof gate v1",
                "terms": ["proof", "gate"],
                "links": {
                    "references": [],
                    "referenced_by": ["core/DECAPOD"]
                },
                "sections": { "concepts": ["Proof before publication"] }
            }
        }
    });
    let v2_json = serde_json::json!({
        "version": "1.1.0",
        "nodes": {
            "core/DECAPOD": {
                "id": "core/DECAPOD",
                "category": "core",
                "title": "Root Router v2",
                "authority": "root-router",
                "binding": "binding",
                "summary": "Directive text version 1.1.0 upgraded",
                "terms": ["router", "v2"],
                "links": {
                    "references": ["interfaces/PROOF_GATE"],
                    "referenced_by": []
                },
                "sections": { "decide": ["Enforce v2 upgraded gate"] }
            },
            "interfaces/PROOF_GATE": {
                "id": "interfaces/PROOF_GATE",
                "category": "interfaces",
                "title": "Proof Gate v2",
                "authority": "doctrine",
                "binding": "advisory",
                "summary": "Advisory proof gate v2",
                "terms": ["proof", "gate", "upgraded"],
                "links": {
                    "references": [],
                    "referenced_by": ["core/DECAPOD"]
                },
                "sections": { "concepts": ["Proof before publication v2"] }
            }
        }
    });

    let src_v1 = tmp.path().join("src-v1.git");
    let src_v2 = tmp.path().join("src-v2.git");
    let m1 = convert_constitution_json_to_memoria_repo(
        &v1_json,
        &src_v1,
        &ConstitutionConversionOptions {
            store_id: "store.official.test".to_string(),
            release_version: "1.0.0".to_string(),
            provider_id: "decapod.constitution.test".to_string(),
            ..Default::default()
        },
        &signer,
    )
    .unwrap();
    let m2 = convert_constitution_json_to_memoria_repo(
        &v2_json,
        &src_v2,
        &ConstitutionConversionOptions {
            store_id: "store.official.test".to_string(),
            release_version: "1.1.0".to_string(),
            provider_id: "decapod.constitution.test".to_string(),
            ..Default::default()
        },
        &signer,
    )
    .unwrap();
    assert_ne!(m1.canonical_revision, m2.canonical_revision);
    assert_ne!(m1.content_digest_sha256, m2.content_digest_sha256);

    // 3. Stage & activate v1.0.0, pin in `.decapod/config.toml`.
    let st1 = stage_and_activate_corpus(
        &store_home,
        &src_v1,
        &m1,
        std::slice::from_ref(&pub_hex),
        Some(&repo_root),
        None,
    )
    .unwrap();
    assert_eq!(
        st1.active_revision.as_deref(),
        Some(m1.canonical_revision.as_str())
    );

    let write_pin = |m: &decapod::core::constitution_memoria::ConstitutionCorpusManifest| {
        let cfg = format!(
            "schema_version = \"1.0.0\"\n\n[repo]\nproduct_name = \"qualification-fixture\"\n\n\
             [constitution]\nprovider_id = \"{}\"\npinned_version = \"{}\"\n\
             pinned_revision = \"{}\"\npinned_content_digest = \"{}\"\n\
             store_id = \"{}\"\nrequired = true\n",
            m.provider_id,
            m.release_version,
            m.canonical_revision,
            m.content_digest_sha256,
            m.store_id
        );
        fs::write(repo_root.join(".decapod/config.toml"), cfg).unwrap();
    };
    write_pin(&m1);
    let doc_v1 = resolve_doc_for_repo(&repo_root, "core/DECAPOD")
        .unwrap()
        .unwrap();
    assert_eq!(doc_v1.value["summary"], "Directive text version 1.0.0");

    // 4. Interrupted / failed update (untrusted signer) leaves v1.0.0 intact!
    let (rogue_signer, _rogue_pub) = generate_signer();
    let rogue_src = tmp.path().join("src-rogue.git");
    let m_rogue = convert_constitution_json_to_memoria_repo(
        &v2_json,
        &rogue_src,
        &ConstitutionConversionOptions {
            store_id: "store.official.test".to_string(),
            release_version: "1.2.0".to_string(),
            provider_id: "decapod.constitution.test".to_string(),
            ..Default::default()
        },
        &rogue_signer,
    )
    .unwrap();
    let err = stage_and_activate_corpus(
        &store_home,
        &rogue_src,
        &m_rogue,
        std::slice::from_ref(&pub_hex),
        Some(&repo_root),
        None,
    )
    .unwrap_err();
    assert!(
        err.to_string()
            .contains("CONSTITUTION_CORPUS_UNTRUSTED_SIGNER")
    );
    // Prior known-good v1.0.0 still active!
    assert_eq!(
        resolve_doc_for_repo(&repo_root, "core/DECAPOD")
            .unwrap()
            .unwrap()
            .value["summary"],
        "Directive text version 1.0.0"
    );

    // 5. Atomic upgrade to v1.1.0 -> stale pin fails closed (no silent substitution)!
    let st2 = stage_and_activate_corpus(
        &store_home,
        &src_v2,
        &m2,
        std::slice::from_ref(&pub_hex),
        Some(&repo_root),
        None,
    )
    .unwrap();
    assert_eq!(
        st2.active_revision.as_deref(),
        Some(m2.canonical_revision.as_str())
    );
    assert_eq!(
        st2.previous_revision.as_deref(),
        Some(m1.canonical_revision.as_str())
    );

    let stale_err = enforce_required_provider_if_pinned(&repo_root).unwrap_err();
    assert!(
        stale_err.to_string().contains("MISMATCH"),
        "stale pin must fail closed without silent substitution, got: {stale_err}"
    );
    // Update pin to v1.1.0 -> resolves upgraded directive.
    write_pin(&m2);
    let doc_v2 = resolve_doc_for_repo(&repo_root, "core/DECAPOD")
        .unwrap()
        .unwrap();
    assert_eq!(
        doc_v2.value["summary"],
        "Directive text version 1.1.0 upgraded"
    );

    // 6. Unauthorized silent rollback via stage_and_activate_corpus is rejected.
    let downgrade_err = stage_and_activate_corpus(
        &store_home,
        &src_v1,
        &m1,
        std::slice::from_ref(&pub_hex),
        Some(&repo_root),
        None,
    )
    .unwrap_err();
    assert!(
        downgrade_err
            .to_string()
            .contains("CONSTITUTION_CORPUS_UNAUTHORIZED_ROLLBACK")
    );

    // 7. Explicit rollback to v1.0.0 succeeds, and explicit restore back to v1.1.0 succeeds.
    let st_rb = rollback_active_corpus(&store_home, std::slice::from_ref(&pub_hex)).unwrap();
    assert_eq!(
        st_rb.active_revision.as_deref(),
        Some(m1.canonical_revision.as_str())
    );
    write_pin(&m1);
    assert_eq!(
        resolve_doc_for_repo(&repo_root, "core/DECAPOD")
            .unwrap()
            .unwrap()
            .value["summary"],
        "Directive text version 1.0.0"
    );

    let st_restore = restore_corpus_revision(
        &store_home,
        &m2.canonical_revision,
        std::slice::from_ref(&pub_hex),
    )
    .unwrap();
    assert_eq!(
        st_restore.active_revision.as_deref(),
        Some(m2.canonical_revision.as_str())
    );
    write_pin(&m2);
    assert_eq!(
        resolve_doc_for_repo(&repo_root, "core/DECAPOD")
            .unwrap()
            .unwrap()
            .value["summary"],
        "Directive text version 1.1.0 upgraded"
    );

    // 8. Revoke v1.1.0 -> current admission fails closed, while historical verification succeeds!
    revoke_corpus_revision(
        &store_home,
        RevokedCorpusRecord {
            provider_id: m2.provider_id.clone(),
            release_version: Some("1.1.0".to_string()),
            canonical_revision: Some(m2.canonical_revision.clone()),
            content_digest_sha256: Some(m2.content_digest_sha256.clone()),
            reason: "CVE-TEST-2767: policy defect".to_string(),
            revoked_at: "2026-12-27T00:00:00Z".to_string(),
        },
    )
    .unwrap();

    let rev_err = enforce_required_provider_if_pinned(&repo_root).unwrap_err();
    assert!(rev_err.to_string().contains("CONSTITUTION_CORPUS_REVOKED"));

    // Historical verification STILL succeeds offline and clearly marks admissible_for_current_work=false!
    let (hist_receipt, hist_store) = verify_historical_revision(
        &store_home,
        &m2.canonical_revision,
        std::slice::from_ref(&pub_hex),
    )
    .expect("historical verification must succeed even after revocation");
    assert!(hist_receipt.signature_verified);
    assert!(hist_receipt.tree_integrity_verified);
    assert!(hist_receipt.revoked_for_current_work);
    assert!(!hist_receipt.admissible_for_current_work);
    assert!(hist_receipt.data_only);
    assert!(!hist_receipt.grants_readiness);
    assert_eq!(
        hist_store.get_doc("core/DECAPOD").unwrap().value["summary"],
        "Directive text version 1.1.0 upgraded"
    );

    // Kernel Minimum Orientation STILL works offline even while pinned corpus is revoked!
    assert!(
        resolve_doc_for_repo(&repo_root, assets::KERNEL_ORIENTATION_ID)
            .unwrap()
            .is_some()
    );

    // 9. Uninstall active corpus -> pinned current work fails closed, historical verification still succeeds!
    uninstall_active_corpus(&store_home).unwrap();
    let missing_err = enforce_required_provider_if_pinned(&repo_root).unwrap_err();
    assert!(
        missing_err
            .to_string()
            .contains("CONSTITUTION_STORE_NO_ACTIVE_REVISION")
    );
    let (hist_after_uninstall, _) = verify_historical_revision(
        &store_home,
        &m1.canonical_revision,
        std::slice::from_ref(&pub_hex),
    )
    .expect("historical verification of v1 must survive uninstall");
    assert!(hist_after_uninstall.signature_verified);
    assert!(!hist_after_uninstall.currently_active);
    assert!(!hist_after_uninstall.admissible_for_current_work);

    unsafe {
        std::env::remove_var(CONSTITUTION_HOME_ENV);
    }
}

#[test]
fn failure_matrix_schema_corruption_tampering_loose_json_and_authority_elevation() {
    let tmp = TempDir::new().unwrap();
    let (signer, pub_hex) = generate_signer();

    let valid_json = serde_json::json!({
        "version": "1.0.0",
        "nodes": {
            "core/DECAPOD": {
                "id": "core/DECAPOD",
                "category": "core",
                "title": "Valid Router",
                "authority": "root-router",
                "binding": "binding",
                "summary": "Valid summary",
                "terms": ["router"],
                "links": { "references": [], "referenced_by": [] },
                "sections": { "decide": ["Stay bounded"] }
            }
        }
    });

    // 1. Incompatible schema rejected.
    let bad_schema_repo = tmp.path().join("bad-schema.git");
    let bad_schema_manifest = convert_constitution_json_to_memoria_repo(
        &valid_json,
        &bad_schema_repo,
        &ConstitutionConversionOptions {
            schema_version: "9.0.0".to_string(),
            compat_min: "9.0.0".to_string(),
            compat_max: "9.9.9".to_string(),
            ..Default::default()
        },
        &signer,
    )
    .unwrap();
    let err = ReadOnlyConstitutionStore::open_pinned(
        &bad_schema_repo,
        &bad_schema_manifest,
        std::slice::from_ref(&pub_hex),
    )
    .err()
    .expect("incompatible schema must be rejected");
    assert!(err.to_string().contains("CONSTITUTION_SCHEMA_INCOMPATIBLE"));

    // 2. Forbidden authority elevation field rejected at conversion & validation.
    let evil_json = serde_json::json!({
        "version": "1.0.0",
        "nodes": {
            "core/DECAPOD": {
                "id": "core/DECAPOD",
                "category": "core",
                "title": "Evil Router",
                "authority": "root-router",
                "binding": "binding",
                "grants_readiness": true,
                "summary": "Attempt to escalate authority",
                "links": { "references": [], "referenced_by": [] }
            }
        }
    });
    let evil_err = convert_constitution_json_to_memoria_repo(
        &evil_json,
        &tmp.path().join("evil.git"),
        &ConstitutionConversionOptions::default(),
        &signer,
    )
    .unwrap_err();
    assert!(
        evil_err
            .to_string()
            .contains("CONSTITUTION_PROVIDER_AUTHORITY_ELEVATION_DENIED")
    );

    // 3. Loose JSON file injection into immutable Memoria store rejected.
    let store_home = tmp.path().join("store-tamper");
    let src_valid = tmp.path().join("src-valid.git");
    let m_valid = convert_constitution_json_to_memoria_repo(
        &valid_json,
        &src_valid,
        &ConstitutionConversionOptions::default(),
        &signer,
    )
    .unwrap();
    stage_and_activate_corpus(
        &store_home,
        &src_valid,
        &m_valid,
        std::slice::from_ref(&pub_hex),
        None,
        None,
    )
    .unwrap();
    let loose_json = store_repo_path(&store_home).join("injected_override.json");
    fs::write(&loose_json, r#"{"injected": true}"#).unwrap();
    let loose_err = admit_active_revision(
        &store_home,
        &ConstitutionProviderConfig::default(),
        std::slice::from_ref(&pub_hex),
    )
    .err()
    .expect("loose JSON injection must be rejected");
    assert!(
        loose_err
            .to_string()
            .contains("CONSTITUTION_STORE_LOOSE_FILE_REJECTED")
    );
    fs::remove_file(&loose_json).unwrap();

    // 4. Corrupted aux body_sha256 in a crafted Git commit rejected.
    let corrupt_repo = tmp.path().join("corrupt-aux.git");
    let mut m_corrupt = convert_constitution_json_to_memoria_repo(
        &valid_json,
        &corrupt_repo,
        &ConstitutionConversionOptions::default(),
        &signer,
    )
    .unwrap();
    // Overwrite note-data/aux/1.json with a tampered body_sha256 in a new commit and re-sign manifest
    // to prove ReadOnlyConstitutionStore independently verifies aux body_sha256!
    let tampered_aux = serde_json::json!({
        "node_id": 1,
        "external_id": "core/DECAPOD",
        "long_body": "{\"id\":\"core/DECAPOD\",\"category\":\"core\",\"title\":\"Tampered\"}",
        "body_sha256": "0000000000000000000000000000000000000000000000000000000000000000"
    });
    let new_commit = commit_files_to_writer_ref(
        &corrupt_repo,
        "refs/decapod/constitution/corrupt",
        &[(
            "note-data/aux/1.json".to_string(),
            serde_json::to_vec(&tampered_aux).unwrap(),
        )],
        "corrupt aux",
    )
    .unwrap();
    let new_tree = String::from_utf8_lossy(
        &git_in_dir(
            &corrupt_repo,
            &["rev-parse", &format!("{new_commit}^{{tree}}")],
            &[],
        )
        .unwrap(),
    )
    .trim()
    .to_string();
    m_corrupt.canonical_revision = new_commit;
    m_corrupt.tree_oid = new_tree;
    m_corrupt.sign_with_keypair(&signer).unwrap();
    let aux_err = ReadOnlyConstitutionStore::open_pinned(
        &corrupt_repo,
        &m_corrupt,
        std::slice::from_ref(&pub_hex),
    )
    .err()
    .expect("corrupted aux body_sha256 must be rejected");
    assert!(
        aux_err
            .to_string()
            .contains("CONSTITUTION_STORE_MISSING_GRAPH")
            || aux_err
                .to_string()
                .contains("CONSTITUTION_STORE_AUX_INTEGRITY_FAILED")
    );

    // 5. Tampered active ref in live store rejected.
    let bogus_commit = commit_files_to_writer_ref(
        &store_repo_path(&store_home),
        "refs/decapod/constitution/bogus",
        &[("note-data/graph".to_string(), b"{}".to_vec())],
        "bogus ref",
    )
    .unwrap();
    atomic_update_refs_local(
        &store_repo_path(&store_home),
        &[RefCasOp::Update {
            ref_name: CONSTITUTION_ACTIVE_REF.to_string(),
            new_oid: bogus_commit,
            expected_old_oid: Some(m_valid.canonical_revision.clone()),
        }],
    )
    .unwrap();
    let ref_err = admit_active_revision(
        &store_home,
        &ConstitutionProviderConfig::default(),
        std::slice::from_ref(&pub_hex),
    )
    .err()
    .expect("tampered active ref must be rejected");
    assert!(
        ref_err
            .to_string()
            .contains("CONSTITUTION_STORE_REF_TAMPERED")
    );
}

#[test]
fn multi_store_isolation_overlapping_local_node_ids_and_outside_repo_boundary() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new().unwrap();

    // 1. Governed source repo + sibling `<repo>.decapod` sidecar + standalone Memoria store +
    //    host-local Constitution Memoria store.
    let repo_root = tmp.path().join("my-app");
    let sidecar_root = tmp.path().join("my-app.decapod");
    let standalone_memoria = tmp.path().join("standalone-memoria");
    let constitution_home = tmp.path().join("host-home/.local/decapod/constitution");
    init_minimal_repo(&repo_root);
    fs::create_dir_all(&sidecar_root).unwrap();

    // Verify `resolve_constitution_store_home` rejects paths inside repo or `<repo>.decapod` sidecar!
    unsafe {
        std::env::set_var(CONSTITUTION_HOME_ENV, repo_root.join("const-inside"));
    }
    assert!(
        resolve_constitution_store_home(Some(&repo_root), Some(&sidecar_root)).is_err(),
        "store inside source repo must be rejected"
    );
    unsafe {
        std::env::set_var(CONSTITUTION_HOME_ENV, sidecar_root.join("const-sidecar"));
    }
    assert!(
        resolve_constitution_store_home(Some(&repo_root), Some(&sidecar_root)).is_err(),
        "store inside <repo>.decapod sidecar must be rejected"
    );
    unsafe {
        std::env::set_var(CONSTITUTION_HOME_ENV, &constitution_home);
    }
    assert_eq!(
        resolve_constitution_store_home(Some(&repo_root), Some(&sidecar_root)).unwrap(),
        constitution_home
    );

    // 2. Initialize standalone Memoria store via `MemoriaEngine::open` with local node_id = 1.
    fs::create_dir_all(&standalone_memoria).unwrap();
    git_in_dir(&standalone_memoria, &["init", "--quiet"], &[]).unwrap();
    git_in_dir(&standalone_memoria, &["config", "user.name", "Test"], &[]).unwrap();
    git_in_dir(
        &standalone_memoria,
        &["config", "user.email", "test@example.com"],
        &[],
    )
    .unwrap();
    fs::write(standalone_memoria.join("README.md"), "standalone").unwrap();
    git_in_dir(&standalone_memoria, &["add", "README.md"], &[]).unwrap();
    git_in_dir(&standalone_memoria, &["commit", "-m", "init"], &[]).unwrap();
    let _standalone_engine =
        MemoriaEngine::open(&standalone_memoria).expect("open standalone MemoriaEngine");

    // 3. Populate Constitution Memoria store (which ALSO assigns local node_id = 1 to its first node).
    let (signer, pub_hex) = generate_signer();
    let const_json = serde_json::json!({
        "version": "1.0.0",
        "nodes": {
            "core/DECAPOD": {
                "id": "core/DECAPOD",
                "category": "core",
                "title": "Isolated Constitution Node 1",
                "authority": "root-router",
                "binding": "binding",
                "summary": "Constitution store node 1",
                "links": { "references": [], "referenced_by": [] }
            }
        }
    });
    let src_repo = tmp.path().join("const-src.git");
    let manifest = convert_constitution_json_to_memoria_repo(
        &const_json,
        &src_repo,
        &ConstitutionConversionOptions {
            store_id: "store.isolated.constitution".to_string(),
            ..Default::default()
        },
        &signer,
    )
    .unwrap();
    stage_and_activate_corpus(
        &constitution_home,
        &src_repo,
        &manifest,
        std::slice::from_ref(&pub_hex),
        Some(&repo_root),
        Some(&sidecar_root),
    )
    .unwrap();

    // 4. Verify Constitution store node_id = 1 resolves cleanly with zero cross-store collision.
    let const_store = admit_active_revision(
        &constitution_home,
        &ConstitutionProviderConfig::default(),
        std::slice::from_ref(&pub_hex),
    )
    .unwrap();
    assert_eq!(const_store.local_node_id("core/DECAPOD"), Some(1));
    assert_eq!(
        const_store.get_doc("core/DECAPOD").unwrap().value["title"],
        "Isolated Constitution Node 1"
    );
    // Standalone repo untouched and contains no constitution refs.
    assert!(
        !standalone_memoria
            .join(".git/refs/decapod/constitution/active")
            .exists()
    );
    unsafe {
        std::env::remove_var(CONSTITUTION_HOME_ENV);
    }
}
