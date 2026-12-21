//! Executable parity, migration, shadow-read, and verified rollback tests for
//! `DecapodLabs/decapod#2608`.

use decapod::core::db;
use decapod::core::store::{Store, StoreKind};
use decapod::plugins::knowledge::{
    self, AddKnowledgeParams, EngineeringLessonRecord, KnowledgeConflictPolicy,
    KnowledgePromotionEventInput, KnowledgeTemporalMetadata, LessonProvenanceClass, LessonQuery,
    VerificationRecipeRef,
};
use decapod::plugins::memoria_bridge::{
    self, AuthoritativeWriter, DatagramKind, MEMORIA_DATAGRAM_BYTES, MEMORIA_WIRE_VERSION,
    MemoriaDatagram, MemoriaKnowledgeRecord, MemoriaRepoStore, MigrationStage,
};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use tempfile::TempDir;

fn setup_store() -> (TempDir, Store) {
    let dir = TempDir::new().unwrap();
    let data_root = dir.path().join(".decapod").join("data");
    fs::create_dir_all(&data_root).unwrap();
    fs::write(dir.path().join("README.md"), "repo source v1\n").unwrap();
    db::initialize_knowledge_db(&data_root).unwrap();
    let store = Store {
        kind: StoreKind::Repo,
        root: data_root,
    };
    (dir, store)
}

#[test]
fn inventory_maps_all_required_issues_and_surfaces() {
    let inv = memoria_bridge::compatibility_inventory();
    assert_eq!(inv.primary_module, "src/decapod/plugins/knowledge.rs");
    let mapped_issues: Vec<&str> = inv
        .issue_mappings
        .iter()
        .map(|m| m.issue_id.as_str())
        .collect();
    for required in [
        "#657", "#2023", "#2040", "#2045", "#2051", "#2401", "#2493", "#2557",
    ] {
        assert!(
            mapped_issues.contains(&required),
            "inventory missing required issue mapping {required}"
        );
    }
    assert!(
        inv.retained_in_decapod
            .iter()
            .any(|s| s.contains("governance.json"))
    );
}

#[test]
fn datagram_256_byte_wire_roundtrip_and_corruption_rejection() {
    let dg = MemoriaDatagram {
        version: MEMORIA_WIRE_VERSION,
        kind: DatagramKind::Entry,
        flags: memoria_bridge::FLAG_HAS_AUX,
        sequence: 7,
        recorded_epoch_secs: 1_797_814_000,
        expires_epoch_secs: 0,
        repo_id_sha256: [1u8; 32],
        entry_id_sha256: [2u8; 32],
        content_sha256: [3u8; 32],
        aux_digest_sha256: [4u8; 32],
        aux_offset: 512,
        aux_len: 1024,
        inline_id_prefix: [b'K'; 48],
    };
    let encoded = dg.encode();
    assert_eq!(encoded.len(), MEMORIA_DATAGRAM_BYTES);
    let decoded = MemoriaDatagram::decode(&encoded).unwrap();
    assert_eq!(decoded, dg);

    // Truncation rejected
    assert!(MemoriaDatagram::decode(&encoded[..200]).is_err());

    // Single-bit corruption rejected
    let mut corrupted = encoded;
    corrupted[42] ^= 0x01;
    let err = MemoriaDatagram::decode(&corrupted).unwrap_err().to_string();
    assert!(err.contains("MEMORIA_WIRE_CHECKSUM_MISMATCH"));
}

#[test]
fn worktree_binding_fork_isolation_and_no_ambient_personal_store() {
    let main_repo = TempDir::new().unwrap();
    let git_dir = main_repo.path().join(".git");
    let wt_gitdir = git_dir.join("worktrees").join("wt1");
    fs::create_dir_all(&wt_gitdir).unwrap();

    let worktree = TempDir::new().unwrap();
    fs::write(
        worktree.path().join(".git"),
        format!("gitdir: {}\n", wt_gitdir.display()),
    )
    .unwrap();

    let main_id = memoria_bridge::canonical_repo_identity(main_repo.path()).unwrap();
    let wt_id = memoria_bridge::canonical_repo_identity(worktree.path()).unwrap();
    assert_eq!(
        main_id, wt_id,
        "worktree must bind to its parent repository identity"
    );

    // Distinct fork must be isolated
    let fork_repo = TempDir::new().unwrap();
    fs::create_dir_all(fork_repo.path().join(".git")).unwrap();
    let fork_id = memoria_bridge::canonical_repo_identity(fork_repo.path()).unwrap();
    assert_ne!(main_id, fork_id);

    // Opening a store created for main_repo from fork_repo fails isolation check
    let shared_dir = TempDir::new().unwrap();
    let _main_store = MemoriaRepoStore::open_at(main_repo.path(), shared_dir.path()).unwrap();
    let fork_err = MemoriaRepoStore::open_at(fork_repo.path(), shared_dir.path())
        .unwrap_err()
        .to_string();
    assert!(fork_err.contains("MEMORIA_FORK_ISOLATION_VIOLATION"));

    // Ambient personal store path (~/.memoria) is forbidden
    if let Some(home) = std::env::var_os("HOME") {
        let personal = std::path::PathBuf::from(home)
            .join(".memoria")
            .join("test_repo");
        let err = MemoriaRepoStore::open_at(main_repo.path(), &personal)
            .unwrap_err()
            .to_string();
        assert!(err.contains("AMBIENT_PERSONAL_STORE_FORBIDDEN"));
    }
}

#[test]
fn idempotent_migration_shadow_read_parity_and_verified_rollback_without_resurrection() {
    let (dir, store) = setup_store();

    // Seed rich lifecycle fixtures covering #657, #2023, #2040, #2051, #2401, #2493
    knowledge::add_attested_knowledge(
        &store,
        dir.path(),
        AddKnowledgeParams {
            id: "K_ATTEST_1",
            title: "Build determinism rule",
            content: &"Long repository rationale ".repeat(40), // > 256 bytes!
            provenance: "file:README.md",
            claim_id: Some("claim:det-1"),
            merge_key: Some("det:rule"),
            conflict_policy: KnowledgeConflictPolicy::Supersede,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "root",
    )
    .unwrap();

    // Entry that will be revoked BEFORE cutover (#2051)
    knowledge::add_attested_knowledge(
        &store,
        dir.path(),
        AddKnowledgeParams {
            id: "K_REVOKE_PRE",
            title: "Deprecated pre-cutover guidance",
            content: "Old guidance that was revoked prior to cutover",
            provenance: "file:README.md",
            claim_id: None,
            merge_key: None,
            conflict_policy: KnowledgeConflictPolicy::Reject,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "root",
    )
    .unwrap();
    knowledge::record_temporal_metadata(
        &store,
        "K_REVOKE_PRE",
        &KnowledgeTemporalMetadata {
            event_time: Some("2026-12-01T00:00:00Z".to_string()),
            source_revision: Some("commit:abc123".to_string()),
            ..Default::default()
        },
        "agent-1",
    )
    .unwrap();
    knowledge::revoke_knowledge_decision(
        &store,
        "K_REVOKE_PRE",
        Some("1797814100Z"),
        "superseded by security policy",
        "human-reviewer",
    )
    .unwrap();

    // Entry that will be revoked AFTER cutover
    knowledge::add_scoped_knowledge(
        &store,
        AddKnowledgeParams {
            id: "K_REVOKE_POST",
            title: "Guidance revoked after cutover",
            content: "Active during cutover, revoked while Memoria is authoritative",
            provenance: "file:README.md",
            claim_id: None,
            merge_key: None,
            conflict_policy: KnowledgeConflictPolicy::Reject,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "root",
    )
    .unwrap();

    // Engineering lesson & recipe (#2401)
    let lesson = EngineeringLessonRecord {
        schema_version: knowledge::LESSON_SCHEMA_VERSION.to_string(),
        provenance_class: LessonProvenanceClass::MeasuredOutcome,
        symptom_or_requirement: "cargo test determinism check".to_string(),
        accepted_resolution: "pin target directory and verify clean fixtures".to_string(),
        applicability_scope: vec!["src/decapod/plugins".to_string()],
        negative_scope: vec![],
        failed_alternatives: vec![],
        source_revision: "commit:abc123".to_string(),
        claim_or_evidence_refs: vec!["check:cargo-test".to_string()],
        limits: vec![],
        advisory_only: true,
        old_proof_applies_to_new_candidate: false,
        verification_recipe: Some(VerificationRecipeRef {
            check_kind: "cargo_test_target".to_string(),
            target_identifier: "knowledge_memoria_migration_2608".to_string(),
            expected_signal: "all assertions pass".to_string(),
            grants_execution_permission: false,
            old_proof_applies_to_new_candidate: false,
        }),
    };
    knowledge::add_engineering_lesson(
        &store,
        "K_LESSON_1",
        "Determinism lesson",
        "file:README.md",
        Some("claim:lesson-1"),
        None,
        "root",
        "persistent",
        None,
        KnowledgeConflictPolicy::Reject,
        &lesson,
    )
    .unwrap();

    // Per-item feedback (#2493) + promotion event (#657)
    let mut ratings = BTreeMap::new();
    ratings.insert("K_LESSON_1".to_string(), "helped".to_string());
    knowledge::log_retrieval_feedback_with_item_ratings(
        &store,
        "determinism",
        &["K_LESSON_1".to_string()],
        &["K_LESSON_1".to_string()],
        "helped",
        "invocation",
        Some(&ratings),
    )
    .unwrap();
    knowledge::record_promotion_event(
        &store,
        KnowledgePromotionEventInput {
            source_entry_id: "K_ATTEST_1",
            evidence_refs: &["proof:1".to_string()],
            approved_by: "human-maintainer",
            actor: "agent-1",
            reason: "verified across CI",
        },
    )
    .unwrap();

    let memoria = MemoriaRepoStore::open(dir.path(), &store.root).unwrap();

    // Cannot write directly to Memoria while LegacySqlite is authoritative
    let single_writer_err = memoria
        .write_entry_authoritative(
            MemoriaKnowledgeRecord {
                id: "K_BLOCKED".to_string(),
                title: "Blocked".to_string(),
                content: "Blocked".to_string(),
                provenance: "file:README.md".to_string(),
                claim_id: None,
                tags: String::new(),
                created_at: "1797814200Z".to_string(),
                updated_at: None,
                dir_path: store.root.to_string_lossy().to_string(),
                scope: "root".to_string(),
                status: "active".to_string(),
                merge_key: String::new(),
                supersedes_id: None,
                ttl_policy: "persistent".to_string(),
                expires_ts: None,
                post_cutover_write: true,
            },
            None,
        )
        .unwrap_err()
        .to_string();
    assert!(single_writer_err.contains("SINGLE_WRITER_VIOLATION"));

    // First idempotent migration run
    let run1 = memoria_bridge::migrate_idempotent(&store, dir.path(), &memoria).unwrap();
    assert_eq!(run1.entries_written, 4);
    assert!(run1.events_written >= 3);
    assert_eq!(run1.stage, MigrationStage::ShadowReadActive);

    // Simulate interrupted partial tail frame and verify recovery + idempotent re-run
    {
        let mut f = OpenOptions::new()
            .append(true)
            .open(memoria.datagram_log_path())
            .unwrap();
        f.write_all(&[0xDE, 0xAD, 0xBE, 0xEF, 0x01]).unwrap();
    }
    let run2 = memoria_bridge::migrate_idempotent(&store, dir.path(), &memoria).unwrap();
    assert_eq!(run2.entries_written, 0);
    assert_eq!(run2.entries_skipped_idempotent, 4);
    assert_eq!(run2.events_written, 0);

    // Shadow-read comparison must report exact equivalence
    let lq = LessonQuery {
        symptom_or_query: "determinism".to_string(),
        target_scopes: vec!["src/decapod/plugins".to_string()],
        current_revision: Some("commit:abc123".to_string()),
        as_of_epoch_z: None,
        include_external_advisory: true,
        max_results: 8,
        max_capsule_bytes: 8_192,
    };
    let diff = memoria_bridge::shadow_read_compare(
        &store,
        dir.path(),
        &memoria,
        &["determinism", "guidance", ""],
        Some(&lq),
    )
    .unwrap();
    assert!(
        diff.equivalent,
        "shadow-read diff should be equivalent: {diff:?}"
    );
    assert!(diff.lesson_parity_equivalent);

    // Cutover to Memoria
    let cutover_state = memoria_bridge::cutover_to_memoria(&memoria, &diff).unwrap();
    assert_eq!(cutover_state.stage, MigrationStage::MemoriaAuthoritative);
    assert_eq!(
        cutover_state.authoritative_writer,
        AuthoritativeWriter::Memoria
    );

    // Version-skew check: stale generation rejected
    let skew_err = memoria
        .write_entry_authoritative(
            MemoriaKnowledgeRecord {
                id: "K_SKEW".to_string(),
                title: "Skew".to_string(),
                content: "Skew".to_string(),
                provenance: "file:README.md".to_string(),
                claim_id: None,
                tags: String::new(),
                created_at: "1797814250Z".to_string(),
                updated_at: None,
                dir_path: store.root.to_string_lossy().to_string(),
                scope: "root".to_string(),
                status: "active".to_string(),
                merge_key: String::new(),
                supersedes_id: None,
                ttl_policy: "persistent".to_string(),
                expires_ts: None,
                post_cutover_write: true,
            },
            Some(cutover_state.generation.saturating_sub(1)),
        )
        .unwrap_err()
        .to_string();
    assert!(skew_err.contains("VERSION_SKEW_DETECTED"));

    // Accept a post-cutover write AND a post-cutover revocation while Memoria is authoritative
    memoria
        .write_entry_authoritative(
            MemoriaKnowledgeRecord {
                id: "K_POST_CUTOVER_NEW".to_string(),
                title: "Post-cutover discovery".to_string(),
                content: "Must survive verified rollback to Legacy SQLite".to_string(),
                provenance: "file:README.md".to_string(),
                claim_id: None,
                tags: String::new(),
                created_at: "1797814300Z".to_string(),
                updated_at: None,
                dir_path: store.root.to_string_lossy().to_string(),
                scope: "root".to_string(),
                status: "active".to_string(),
                merge_key: String::new(),
                supersedes_id: None,
                ttl_policy: "persistent".to_string(),
                expires_ts: None,
                post_cutover_write: true,
            },
            Some(cutover_state.generation),
        )
        .unwrap();

    memoria
        .revoke_entry_authoritative(
            "K_REVOKE_POST",
            "human-reviewer",
            "revoked post-cutover",
            "1797814310Z",
        )
        .unwrap();

    // Perform verified rollback to Legacy SQLite
    let rollback = memoria_bridge::rollback_to_legacy_sqlite(&store, &memoria).unwrap();
    assert_eq!(rollback.stage, MigrationStage::RolledBackToLegacy);
    assert_eq!(
        rollback.authoritative_writer,
        AuthoritativeWriter::LegacySqlite
    );
    assert_eq!(
        rollback.resurrected_revoked_entries, 0,
        "rollback must never resurrect revoked entries"
    );
    assert!(rollback.post_cutover_entries_reconciled >= 2);
    assert!(rollback.revocations_enforced >= 2);

    // Verify post-cutover write survived in Legacy SQLite
    let survived = knowledge::get_knowledge(&store, "K_POST_CUTOVER_NEW")
        .unwrap()
        .expect("post-cutover entry must be preserved in SQLite after rollback");
    assert_eq!(survived.status, "active");
    assert_eq!(
        survived.content,
        "Must survive verified rollback to Legacy SQLite"
    );

    // Verify neither pre-cutover nor post-cutover revoked entry was resurrected
    let pre_rev = knowledge::get_knowledge(&store, "K_REVOKE_PRE")
        .unwrap()
        .unwrap();
    assert_ne!(pre_rev.status, "active");
    let post_rev = knowledge::get_knowledge(&store, "K_REVOKE_POST")
        .unwrap()
        .unwrap();
    assert_ne!(post_rev.status, "active");
}
