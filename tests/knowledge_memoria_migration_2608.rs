//! Executable parity, migration, shadow-read, and verified rollback tests
//! updated for repository-owned `<repo>/.decapod/memoria/` (`#2608` -> `#2622`/`#2623`).

use decapod::core::db;
use decapod::core::store::{Store, StoreKind};
use decapod::plugins::knowledge::{
    self, AddKnowledgeParams, EngineeringLessonRecord, KnowledgeConflictPolicy,
    KnowledgePromotionEventInput, KnowledgeTemporalMetadata, LessonProvenanceClass, LessonQuery,
    VerificationRecipeRef,
};
use decapod::plugins::memoria_bridge::{
    self, AuthoritativeWriter, MemoriaKnowledgeRecord, MigrationStage, RepoMemoriaStore,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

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
    fs::write(path.join("README.md"), "repo source v1\n").unwrap();
    run(&["add", "README.md"]);
    run(&["commit", "-q", "-m", "init"]);
}

fn setup_store() -> (TempDir, Store) {
    let dir = TempDir::new().unwrap();
    init_git_repo(dir.path());
    let data_root = dir.path().join(".decapod").join("data");
    fs::create_dir_all(&data_root).unwrap();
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
    assert_eq!(
        inv.canonical_store_boundary,
        "<repository-root>/.decapod/memoria/"
    );
    assert_eq!(inv.standalone_cli_package, "memoria-ai");
    assert_eq!(inv.standalone_cli_executable, "memoria");
    assert!(
        !inv.deleted_redundant_machinery.is_empty(),
        "LTAW inventory must document deleted redundant #2608 machinery"
    );
    assert!(
        !inv.retirement_plan.is_empty(),
        "LTAW inventory must document temporary migration retirement plan"
    );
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
fn worktree_binding_fork_isolation_and_no_ambient_personal_store() {
    let main_repo = TempDir::new().unwrap();
    init_git_repo(main_repo.path());

    let wt_parent = TempDir::new().unwrap();
    let wt_path = wt_parent.path().join("wt1");
    let out = Command::new("git")
        .arg("-C")
        .arg(main_repo.path())
        .args([
            "worktree",
            "add",
            "-q",
            "-b",
            "wt-branch",
            wt_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(out.status.success());

    let main_id = memoria_bridge::canonical_repo_identity(main_repo.path()).unwrap();
    let wt_id = memoria_bridge::canonical_repo_identity(&wt_path).unwrap();
    assert_eq!(
        main_id, wt_id,
        "linked worktree must bind to the same portable repository identity"
    );
    assert!(
        main_id.starts_with("git-root:"),
        "portable identity must use Git root commit, never machine paths"
    );

    // Distinct independent repository must have a distinct identity
    let other_repo = TempDir::new().unwrap();
    Command::new("git")
        .arg("-C")
        .arg(other_repo.path())
        .args(["init", "-q"])
        .status()
        .unwrap();
    Command::new("git")
        .arg("-C")
        .arg(other_repo.path())
        .args(["config", "user.name", "Other Test"])
        .status()
        .unwrap();
    Command::new("git")
        .arg("-C")
        .arg(other_repo.path())
        .args(["config", "user.email", "other@decapod.local"])
        .status()
        .unwrap();
    fs::write(other_repo.path().join("OTHER.md"), "distinct repo\n").unwrap();
    Command::new("git")
        .arg("-C")
        .arg(other_repo.path())
        .args(["add", "OTHER.md"])
        .status()
        .unwrap();
    Command::new("git")
        .arg("-C")
        .arg(other_repo.path())
        .args(["commit", "-q", "-m", "distinct init"])
        .status()
        .unwrap();
    let other_id = memoria_bridge::canonical_repo_identity(other_repo.path()).unwrap();
    assert_ne!(main_id, other_id);

    // Ambient personal store path (~/.memoria) is forbidden
    if let Some(home) = std::env::var_os("HOME") {
        let personal = std::path::PathBuf::from(home)
            .join(".memoria")
            .join("test_repo");
        let err = RepoMemoriaStore::open_at(main_repo.path(), &personal)
            .unwrap_err()
            .to_string();
        assert!(err.contains("AMBIENT_PERSONAL_STORE_FORBIDDEN"));
    }
}

#[test]
fn idempotent_migration_shadow_read_parity_and_verified_rollback_without_resurrection() {
    let (dir, store) = setup_store();

    knowledge::add_attested_knowledge(
        &store,
        dir.path(),
        AddKnowledgeParams {
            id: "K_ATTEST_1",
            title: "Build determinism rule",
            content: &"Long repository rationale ".repeat(40),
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

    knowledge::add_scoped_knowledge(
        &store,
        AddKnowledgeParams {
            id: "K_REVOKED_PRE",
            title: "Deprecated retry knob",
            content: "Do not use deprecated retry flag",
            provenance: "cmd:cargo-test",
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
    knowledge::revoke_knowledge_decision(
        &store,
        "K_REVOKED_PRE",
        Some("1797814500Z"),
        "maintainer",
        "obsolete retry flag",
    )
    .unwrap();

    knowledge::record_temporal_metadata(
        &store,
        "K_ATTEST_1",
        &KnowledgeTemporalMetadata {
            event_time: Some("1797814100Z".to_string()),
            observed_at: Some("1797814150Z".to_string()),
            source_revision: Some("abc1234".to_string()),
            decision_effective_at: Some("1797814200Z".to_string()),
            ..Default::default()
        },
        "maintainer",
    )
    .unwrap();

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

    let mut ratings = BTreeMap::new();
    ratings.insert("K_ATTEST_1".to_string(), "helped".to_string());
    knowledge::log_retrieval_feedback_with_item_ratings(
        &store,
        "determinism",
        &["K_ATTEST_1".to_string()],
        &["K_ATTEST_1".to_string()],
        "helped",
        "invocation",
        Some(&ratings),
    )
    .unwrap();

    knowledge::record_promotion_event(
        &store,
        KnowledgePromotionEventInput {
            source_entry_id: "K_ATTEST_1",
            evidence_refs: &["file:README.md".to_string()],
            approved_by: "maintainer",
            actor: "agent-1",
            reason: "verified across builds",
        },
    )
    .unwrap();

    // Open repository-owned Memoria store at `<repo>/.decapod/memoria/`
    let memoria = RepoMemoriaStore::open_project(dir.path()).unwrap();
    assert_eq!(
        memoria.dir,
        dir.path().canonicalize().unwrap().join(".decapod/memoria")
    );

    // 1. First idempotent migration run
    let run1 = memoria_bridge::migrate_idempotent(&store, dir.path(), &memoria).unwrap();
    assert!(run1.entries_written >= 3);
    assert!(run1.events_written >= 4);
    assert_eq!(run1.stage, MigrationStage::ShadowReadActive);

    // 2. Second migration run is strictly idempotent
    let run2 = memoria_bridge::migrate_idempotent(&store, dir.path(), &memoria).unwrap();
    assert_eq!(run2.entries_written, 0);
    assert_eq!(run2.events_written, 0);

    // 3. Shadow-read parity check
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
        &["determinism", "retry", ""],
        Some(&lq),
    )
    .unwrap();
    assert!(
        diff.equivalent,
        "shadow-read parity must be equivalent: {diff:?}"
    );

    // 4. Cut over atomically to Memoria as single authoritative writer
    let cutover = memoria_bridge::cutover_to_memoria(&memoria, &diff).unwrap();
    assert_eq!(cutover.stage, MigrationStage::MemoriaAuthoritative);
    assert_eq!(cutover.authoritative_writer, AuthoritativeWriter::Memoria);

    // 5. Post-cutover write & revocation through Memoria
    let post_rec = MemoriaKnowledgeRecord {
        id: "K_POST_CUTOVER".to_string(),
        title: "Post-cutover discovery".to_string(),
        content: "Captured directly in repository-owned .decapod/memoria/".to_string(),
        provenance: "file:README.md".to_string(),
        claim_id: None,
        tags: String::new(),
        created_at: "1797815000Z".to_string(),
        updated_at: Some("1797815000Z".to_string()),
        dir_path: ".decapod/memoria".to_string(),
        scope: "root".to_string(),
        status: "active".to_string(),
        merge_key: String::new(),
        supersedes_id: None,
        ttl_policy: "persistent".to_string(),
        expires_ts: None,
        post_cutover_write: true,
        restricted: false,
        semantic: None,
    };
    let st_after_write = memoria
        .write_entry_authoritative(post_rec, Some(cutover.generation))
        .unwrap();
    assert_eq!(st_after_write.generation, cutover.generation + 1);

    // Version skew guard rejects stale generation
    let skew_err = memoria
        .write_entry_authoritative(
            MemoriaKnowledgeRecord {
                id: "K_SKEW".to_string(),
                title: "Stale".to_string(),
                content: "Stale".to_string(),
                provenance: "file:README.md".to_string(),
                claim_id: None,
                tags: String::new(),
                created_at: "1797815001Z".to_string(),
                updated_at: None,
                dir_path: ".decapod/memoria".to_string(),
                scope: "root".to_string(),
                status: "active".to_string(),
                merge_key: String::new(),
                supersedes_id: None,
                ttl_policy: "persistent".to_string(),
                expires_ts: None,
                post_cutover_write: true,
                restricted: false,
                semantic: None,
            },
            Some(cutover.generation),
        )
        .unwrap_err()
        .to_string();
    assert!(skew_err.contains("VERSION_SKEW_DETECTED"));

    // Post-cutover revocation
    memoria
        .revoke_entry_authoritative(
            "K_ATTEST_1",
            "maintainer",
            "superseded post-cutover",
            "1797815100Z",
        )
        .unwrap();

    // 6. Verified rollback back to Legacy SQLite preserves post-cutover write & enforces revocations
    let rb = memoria_bridge::rollback_to_legacy_sqlite(&store, &memoria).unwrap();
    assert_eq!(rb.resurrected_revoked_entries, 0);
    assert_eq!(rb.stage, MigrationStage::RolledBackToLegacy);
    assert_eq!(rb.authoritative_writer, AuthoritativeWriter::LegacySqlite);

    let post_in_sqlite = knowledge::get_knowledge(&store, "K_POST_CUTOVER")
        .unwrap()
        .expect("post-cutover write must be preserved on rollback");
    assert_eq!(post_in_sqlite.status, "active");

    let revoked_pre = knowledge::get_knowledge(&store, "K_REVOKED_PRE")
        .unwrap()
        .unwrap();
    assert_eq!(revoked_pre.status, "deprecated");
    let revoked_post = knowledge::get_knowledge(&store, "K_ATTEST_1")
        .unwrap()
        .unwrap();
    assert_eq!(revoked_post.status, "deprecated");
}
