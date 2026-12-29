// Moved from src/decapod/core/migration.rs
use super::*;
use std::collections::HashSet;
use tempfile::tempdir;

#[test]
fn event_index_v2_upgrade_records_once_and_preserves_checkpoint_bytes() {
    let root = tempdir().unwrap();
    check_and_migrate(root.path()).unwrap();
    crate::core::todo::initialize_todo_db(&root.path().join("data")).unwrap();
    let path = root.path().join("data").join(schemas::LOCAL_DB_NAME);
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(schemas::EVENTS_TABLE_SCHEMA).unwrap();
    let event = serde_json::json!({"event_id":"index-upgrade-proof", "event_type":"task.journal.checkpoint", "task_id":"feat_fixture00000001", "payload":{"task_revision":7,"proof_ref":"sha256:unchanged"}});
    let seq = events::append_on_conn(&conn, events::TODO, &event).unwrap();
    let before: String = conn
        .query_row(
            "SELECT payload FROM events WHERE event_id='index-upgrade-proof'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    // Reconstruct the immediately preceding applied ledger in this disposable
    // fixture only; historical migration definitions remain unchanged.
    let mut ledger = load_applied_migrations(root.path()).unwrap();
    ledger
        .entries
        .retain(|m| m.id != "events.compact_sequence_index.v002");
    store_applied_migrations(root.path(), &ledger).unwrap();
    let first = check_and_migrate_with_backup_report(root.path(), |_| Ok(())).unwrap();
    assert_eq!(
        first.applied_migrations,
        ["events.compact_sequence_index.v002"]
    );
    let second = check_and_migrate_with_backup_report(root.path(), |_| Ok(())).unwrap();
    assert!(second.applied_migrations.is_empty());
    let after: (u64, String) = conn
        .query_row(
            "SELECT seq,payload FROM events WHERE event_id='index-upgrade-proof'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(after, (seq, before));
    assert!(
        conn.inspect_schema()
            .unwrap()
            .indexes
            .iter()
            .all(|i| i.name != "idx_events_stream_seq")
    );
}

#[test]
fn pending_migration_plan_is_versioned_and_ledger_aware() {
    let migrations = all_migrations();
    let mut applied = HashSet::new();
    applied.insert(migrations[0].id.to_string());

    let pending = plan_pending_migrations(DECAPOD_VERSION, &migrations, &applied).unwrap();

    assert!(
        pending
            .iter()
            .all(|migration| migration.id != migrations[0].id)
    );
    assert!(
        pending
            .windows(2)
            .all(|pair| pair[0].sequence < pair[1].sequence)
    );
}

#[test]
fn migration_ledger_records_application_metadata_without_execution() {
    let migrations = all_migrations();
    let mut ledger = AppliedMigrationLedger {
        schema_version: "1.0.0".to_string(),
        entries: Vec::new(),
    };

    ledger.record(&migrations[0]);

    assert_eq!(ledger.entries.len(), 1);
    assert_eq!(ledger.entries[0].id, migrations[0].id);
    assert_eq!(ledger.entries[0].sequence, migrations[0].sequence);
    assert!(!ledger.entries[0].applied_at.is_empty());
}

#[test]
fn migration_report_warns_once_after_a_version_transition() {
    let root = tempdir().unwrap();
    fs::create_dir_all(root.path().join("managed/migrations")).unwrap();
    fs::write(
        root.path().join("managed/version_counter.json"),
        serde_json::json!({
            "schema_version": "1.0.0",
            "version_count": 3,
            "initialized_with_version": "0.95.0",
            "last_seen_version": "0.96.13",
            "updated_at": "2026-08-01T00:00:00Z"
        })
        .to_string(),
    )
    .unwrap();

    let mut ledger = AppliedMigrationLedger {
        schema_version: "1.0.0".to_string(),
        entries: Vec::new(),
    };
    for migration in all_migrations() {
        ledger.record(&migration);
    }
    store_applied_migrations(root.path(), &ledger).unwrap();

    let first = check_and_migrate_with_backup_report(root.path(), |_| Ok(())).unwrap();
    assert_eq!(first.previous_version.as_deref(), Some("0.96.13"));
    assert!(first.version_changed);
    assert!(first.applied_migrations.is_empty());
    assert!(first.agent_instruction().is_some());

    let second = check_and_migrate_with_backup_report(root.path(), |_| Ok(())).unwrap();
    assert!(!second.version_changed);
    assert!(second.agent_instruction().is_none());
}

#[test]
fn proven_consolidation_copies_forward_and_retires_recreated_databases() {
    let root = tempdir().unwrap();
    let data_root = root.path().join("data");
    fs::create_dir_all(&data_root).unwrap();
    let target = Connection::open(data_root.join(schemas::LOCAL_DB_NAME)).unwrap();
    initialize_single_datastore_schema(&target).unwrap();
    drop(target);
    Connection::open(data_root.join(schemas::GOVERNANCE_DB_NAME)).unwrap();
    fs::write(
        data_root.join("watcher.events.jsonl"),
        "{\"event_id\":\"already-imported\",\"event_type\":\"watcher.run\"}\n",
    )
    .unwrap();
    store_applied_migrations(
        root.path(),
        &AppliedMigrationLedger {
            schema_version: "1.0.0".to_string(),
            entries: vec![AppliedMigrationEntry {
                id: "db.consolidate.single_datastore.v001".to_string(),
                sequence: 500,
                scope: "global".to_string(),
                kind: "rust".to_string(),
                script_path: None,
                min_version: "0.89.1".to_string(),
                target_version: "0.89.1".to_string(),
                applied_at: "2026-08-01T00:00:00Z".to_string(),
                applied_by_version: "0.92.0".to_string(),
            }],
        },
    )
    .unwrap();

    reconcile_post_consolidation_artifacts(root.path()).unwrap();

    assert!(!data_root.join(schemas::GOVERNANCE_DB_NAME).exists());
    let target = Connection::open(data_root.join(schemas::LOCAL_DB_NAME)).unwrap();
    let receipt: String = target
        .query_row(
            "SELECT content_hash FROM legacy_event_imports WHERE filename = 'watcher.events.jsonl'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(receipt, "proven-by:db.consolidate.single_datastore.v001");
}

#[cfg(unix)]
#[test]
fn backup_restore_and_ledgers_keep_safe_modes_under_permissive_umask() {
    use std::os::unix::fs::PermissionsExt;
    if std::env::var_os("DECAPOD_MIGRATION_PERMISSION_CHILD").is_none() {
        let output = std::process::Command::new("sh")
            .args(["-c", "umask 000; exec \"$@\"", "migration-child"])
            .arg(std::env::current_exe().unwrap())
            .args(["--exact", "core::migration::tests::backup_restore_and_ledgers_keep_safe_modes_under_permissive_umask", "--nocapture", "--test-threads=1"])
            .env("DECAPOD_MIGRATION_PERMISSION_CHILD", "1")
            .env_remove(crate::core::fs_permissions::SHARED_STORAGE_ENV)
            .output().unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let root = tempdir().unwrap();
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let data = root.path().join("data");
    crate::core::fs_permissions::ensure_storage_dir(&data).unwrap();
    let database = data.join("decapod.db");
    let conn = db::db_connect(database.to_str().unwrap()).unwrap();
    conn.execute_batch(
        "CREATE TABLE retained (value TEXT); INSERT INTO retained VALUES ('original')",
    )
    .unwrap();
    drop(conn);
    // Replacement must preserve the physical-owner exclusion inode. Removing
    // it while held would let another process elect an owner on a new inode.
    let maintenance = crate::core::storage_lock::StorageLock::acquire(
        &database,
        crate::core::storage_lock::StorageLockMode::Exclusive,
        std::time::Duration::from_secs(1),
    )
    .unwrap();
    use std::os::unix::fs::MetadataExt;
    let lock_inode = fs::metadata(maintenance.path()).unwrap().ino();
    let runtime = data.join("broker-runtime");
    crate::core::fs_permissions::ensure_storage_dir(&runtime).unwrap();
    let runtime_inode = fs::metadata(&runtime).unwrap().ino();
    let backup = create_data_backup(&data).unwrap().unwrap();
    assert!(!backup.join("decapod.db.lock").exists());
    assert!(!backup.join("broker-runtime").exists());
    // A historical backup from an older binary must not replace the lock.
    fs::write(backup.join("decapod.db.lock"), b"historical marker").unwrap();
    assert_eq!(
        fs::metadata(&backup).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(backup.join("decapod.db"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    restore_data_backup(&data, &backup).unwrap();
    assert_eq!(fs::metadata(maintenance.path()).unwrap().ino(), lock_inode);
    assert_eq!(fs::metadata(&runtime).unwrap().ino(), runtime_inode);
    drop(maintenance);
    assert_eq!(
        fs::metadata(&database).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let conn = db::db_connect(database.to_str().unwrap()).unwrap();
    let value: String = conn
        .query_row("SELECT value FROM retained", [], |row| row.get(0))
        .unwrap();
    assert_eq!(value, "original");
    drop(conn);
    let ledger = AppliedMigrationLedger {
        schema_version: "1.0.0".to_string(),
        entries: vec![],
    };
    store_applied_migrations(root.path(), &ledger).unwrap();
    store_applied_migrations(root.path(), &ledger).unwrap();
    touch_generated_version_counter(root.path()).unwrap();
    touch_generated_migration_catalog(root.path(), &all_migrations()).unwrap();
    for name in [
        GENERATED_APPLIED_MIGRATIONS,
        GENERATED_VERSION_COUNTER,
        GENERATED_MIGRATION_CATALOG,
    ] {
        assert_eq!(
            fs::metadata(root.path().join(name))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
}

#[test]
fn empty_legacy_todo_is_preserved_without_reopening_or_changing_journal() {
    let root = tempdir().unwrap();
    check_and_migrate(root.path()).unwrap();
    let data = root.path().join("data");
    crate::core::todo::initialize_todo_db(&data).unwrap();
    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
    // A real task baseline, including the journal's complete projection.
    conn.execute("INSERT INTO tasks(id,hash,title,status,created_at,updated_at,dir_path,scope) VALUES('feat_empty_legacy','hash:fixture','preserve custody','open','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z','.','repo')", []).unwrap();
    drop(conn);
    crate::core::todo::task_journal_checkpoint(&data, None).unwrap();
    let before = crate::core::todo::task_journal_verify(&data).unwrap();
    let legacy = data.join(schemas::TODO_DB_NAME);
    fs::write(&legacy, []).unwrap();
    for other_legacy in [false, true, false] {
        if other_legacy {
            Connection::open(data.join(schemas::GOVERNANCE_DB_NAME)).unwrap();
        }
        check_and_migrate_with_backup_report(root.path(), |_| Ok(())).unwrap();
        assert_eq!(fs::read(&legacy).unwrap(), Vec::<u8>::new());
        assert_eq!(
            crate::core::todo::task_journal_verify(&data).unwrap(),
            before
        );
    }
}

#[test]
fn uncertain_legacy_todo_remains_guarded_before_import_or_removal() {
    for suffix in ["populated", "-wal", "-shm", "-journal"] {
        let root = tempdir().unwrap();
        check_and_migrate(root.path()).unwrap();
        let data = root.path().join("data");
        crate::core::todo::initialize_todo_db(&data).unwrap();
        let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
        conn.execute("INSERT INTO tasks(id,hash,title,status,created_at,updated_at,dir_path,scope) VALUES('feat_uncertain_legacy','hash:fixture','preserve journal','open','1Z','1Z','.','repo')", []).unwrap();
        drop(conn);
        crate::core::todo::task_journal_checkpoint(&data, None).unwrap();
        let canonical_before = crate::core::todo::task_journal_verify(&data).unwrap();
        let legacy = data.join(schemas::TODO_DB_NAME);
        fs::write(
            &legacy,
            if suffix == "populated" {
                b"untrusted".as_slice()
            } else {
                b"".as_slice()
            },
        )
        .unwrap();
        if suffix != "populated" {
            fs::write(
                data.join(format!("{}{suffix}", schemas::TODO_DB_NAME)),
                b"evidence",
            )
            .unwrap();
        }
        let before = fs::read(&legacy).unwrap();
        let error = check_and_migrate_with_backup_report(root.path(), |_| Ok(())).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("TASK_JOURNAL_MIGRATION_REQUIRED"),
            "{suffix}: {error}"
        );
        assert_eq!(fs::read(&legacy).unwrap(), before);
        if suffix != "populated" {
            assert_eq!(
                fs::read(data.join(format!("{}{suffix}", schemas::TODO_DB_NAME))).unwrap(),
                b"evidence"
            );
        }
        assert_eq!(
            crate::core::todo::task_journal_verify(&data).unwrap(),
            canonical_before
        );
    }
}

#[cfg(unix)]
#[test]
fn legacy_todo_symlink_is_never_classified_as_an_empty_placeholder() {
    let root = tempdir().unwrap();
    fs::write(root.path().join("outside"), []).unwrap();
    std::os::unix::fs::symlink(
        root.path().join("outside"),
        root.path().join(schemas::TODO_DB_NAME),
    )
    .unwrap();
    assert!(!inert_legacy_todo_placeholder(root.path()));
    assert!(legacy_database_artifact_exists(
        root.path(),
        schemas::TODO_DB_NAME
    ));
    fs::remove_file(root.path().join("outside")).unwrap();
    assert!(!inert_legacy_todo_placeholder(root.path()));
    assert!(legacy_database_artifact_exists(
        root.path(),
        schemas::TODO_DB_NAME
    ));
}

#[test]
fn migration_report_agent_instruction_reports_cli_and_resolved_decapod_root() {
    let resolved_root = PathBuf::from("/tmp/main-repo/.decapod");
    let steady = MigrationReport {
        decapod_root: resolved_root.clone(),
        previous_version: Some(DECAPOD_VERSION.to_string()),
        current_version: DECAPOD_VERSION.to_string(),
        version_changed: false,
        applied_migrations: Vec::new(),
    };
    assert_eq!(steady.agent_instruction(), None);

    let report = MigrationReport {
        decapod_root: resolved_root.clone(),
        previous_version: Some("0.143.2".to_string()),
        current_version: DECAPOD_VERSION.to_string(),
        version_changed: true,
        applied_migrations: vec!["events.compact_sequence_index.v002".to_string()],
    };
    let instruction = report.agent_instruction().expect("expected notice");
    assert!(instruction.contains("Decapod migration notice"));
    assert!(instruction.contains("0.143.2"));
    assert!(instruction.contains("events.compact_sequence_index.v002"));
    assert!(instruction.contains("decapod system migrations --format json"));
    assert!(instruction.contains(&resolved_root.display().to_string()));
    assert!(
        instruction.contains(
            &resolved_root
                .join(GENERATED_APPLIED_MIGRATIONS)
                .display()
                .to_string()
        )
    );
    assert!(
        instruction.contains(
            &resolved_root
                .join(GENERATED_MIGRATION_CATALOG)
                .display()
                .to_string()
        )
    );
}

#[test]
fn inspect_migration_state_at_reports_pending_notice_and_migrations_without_mutating() {
    let workspace = tempdir().unwrap();
    let decapod_root = workspace.path().join(".decapod");
    check_and_migrate(&decapod_root).unwrap();

    let mut ledger = load_applied_migrations(&decapod_root).unwrap();
    ledger
        .entries
        .retain(|m| m.id != "events.compact_sequence_index.v002");
    store_applied_migrations(&decapod_root, &ledger).unwrap();

    let counter_path = decapod_root.join(GENERATED_VERSION_COUNTER);
    let mut counter: serde_json::Value =
        serde_json::from_slice(&fs::read(&counter_path).unwrap()).unwrap();
    counter["last_seen_version"] = serde_json::json!("0.143.2");
    fs::write(&counter_path, serde_json::to_vec_pretty(&counter).unwrap()).unwrap();

    let counter_before = fs::read(&counter_path).unwrap();
    let applied_before = fs::read(decapod_root.join(GENERATED_APPLIED_MIGRATIONS)).unwrap();
    let catalog_before = fs::read(decapod_root.join(GENERATED_MIGRATION_CATALOG)).unwrap();

    let report = inspect_migration_state_at(workspace.path(), workspace.path(), &decapod_root)
        .expect("inspect migration state");
    assert!(report.action_required);
    assert!(!report.differs_from_workspace_decapod);
    assert_eq!(
        report.version_counter.status,
        MigrationArtifactStatus::Observed
    );
    assert!(report.version_counter.version_changed_from_binary);
    assert_eq!(
        report.version_counter.last_seen_version.as_deref(),
        Some("0.143.2")
    );
    assert!(
        report
            .reason_codes
            .contains(&"VERSION_TRANSITION_PENDING".to_string())
    );
    assert!(
        report
            .reason_codes
            .contains(&"MIGRATIONS_PENDING".to_string())
    );
    assert_eq!(report.pending_migrations.len(), 1);
    assert_eq!(
        report.pending_migrations[0].id,
        "events.compact_sequence_index.v002"
    );
    assert!(!report.pending_migrations[0].description.is_empty());

    assert_eq!(fs::read(&counter_path).unwrap(), counter_before);
    assert_eq!(
        fs::read(decapod_root.join(GENERATED_APPLIED_MIGRATIONS)).unwrap(),
        applied_before
    );
    assert_eq!(
        fs::read(decapod_root.join(GENERATED_MIGRATION_CATALOG)).unwrap(),
        catalog_before
    );
}

#[test]
fn inspect_migration_state_at_is_steady_after_migration_and_flags_worktree_root_difference() {
    let workspace = tempdir().unwrap();
    let governance = tempdir().unwrap();
    let decapod_root = governance.path().join(".decapod");
    check_and_migrate(&decapod_root).unwrap();

    let report = inspect_migration_state_at(workspace.path(), governance.path(), &decapod_root)
        .expect("inspect worktree migration state");
    assert!(!report.action_required);
    assert!(report.differs_from_workspace_decapod);
    assert!(report.pending_migrations.is_empty());
    assert!(report.reason_codes.is_empty());
    assert_eq!(report.catalog.status, MigrationArtifactStatus::Observed);
    assert_eq!(report.applied.status, MigrationArtifactStatus::Observed);
    assert_eq!(report.applied.count, all_migrations().len());
    assert_eq!(report.catalog.compiled_count, all_migrations().len());
    assert_eq!(
        fs::canonicalize(&report.decapod_root).unwrap(),
        fs::canonicalize(&decapod_root).unwrap()
    );
}

#[test]
fn inspect_migration_state_at_reports_corrupt_and_symlink_artifacts_safely() {
    let root = tempdir().unwrap();
    let decapod_root = root.path().join(".decapod");
    let applied_path = decapod_root.join(GENERATED_APPLIED_MIGRATIONS);
    fs::create_dir_all(applied_path.parent().unwrap()).unwrap();
    fs::write(&applied_path, b"{broken json").unwrap();

    #[cfg(unix)]
    let outside = root.path().join("outside.json");
    #[cfg(unix)]
    {
        fs::write(&outside, br#"{"last_seen_version":"0.1.0"}"#).unwrap();
        let counter_path = decapod_root.join(GENERATED_VERSION_COUNTER);
        fs::create_dir_all(counter_path.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&outside, &counter_path).unwrap();
    }

    let report = inspect_migration_state_at(root.path(), root.path(), &decapod_root)
        .expect("inspect corrupt state");
    assert!(report.action_required);
    assert!(report.has_blocking_or_corrupt_artifact());
    assert_eq!(report.applied.status, MigrationArtifactStatus::Invalid);
    assert!(
        report
            .reason_codes
            .contains(&"APPLIED_LEDGER_INVALID".to_string())
    );
    #[cfg(unix)]
    {
        assert_eq!(
            report.version_counter.status,
            MigrationArtifactStatus::Unavailable
        );
        assert!(
            report
                .reason_codes
                .contains(&"VERSION_COUNTER_UNAVAILABLE".to_string())
        );
        assert_eq!(
            fs::read(&outside).unwrap(),
            br#"{"last_seen_version":"0.1.0"}"#
        );
    }
}

#[test]
fn record_sidecar_version_transition_advances_once_without_sqlite_and_fails_closed_on_corruption() {
    let root = tempdir().unwrap();
    let project_root = root.path().join("sidecar-unit-repo");
    let decapod_root = project_root.join(".decapod");
    fs::create_dir_all(decapod_root.join("managed")).unwrap();
    fs::write(
        decapod_root.join("config.toml"),
        "schema_version = \"1.0.0\"\n\n[repo]\nbackend = \"local\"\n\n[state]\nbackend = \"sidecar\"\n",
    )
    .unwrap();

    let counter_path = decapod_root.join(GENERATED_VERSION_COUNTER);
    fs::write(
        &counter_path,
        serde_json::json!({
            "schema_version": "1.0.0",
            "version_count": 4,
            "initialized_with_version": "0.205.0",
            "last_seen_version": "0.205.0",
            "updated_at": "1798400000Z"
        })
        .to_string(),
    )
    .unwrap();

    // Read-only inspection flags VERSION_TRANSITION_PENDING without fabricating SQLite migration debt.
    let before = inspect_migration_state_at(&project_root, &project_root, &decapod_root).unwrap();
    assert!(before.action_required);
    assert_eq!(
        before.reason_codes,
        vec!["VERSION_TRANSITION_PENDING".to_string()]
    );
    assert!(before.pending_migrations.is_empty());
    assert!(!before.database_present);
    assert!(!decapod_root.join("data").exists());

    // Sidecar version transition advances counter without creating `.decapod/data` or SQLite.
    let report = record_sidecar_version_transition(&decapod_root).unwrap();
    assert_eq!(report.previous_version.as_deref(), Some("0.205.0"));
    assert_eq!(report.current_version, DECAPOD_VERSION);
    assert!(report.version_changed);
    assert!(report.applied_migrations.is_empty());
    assert!(!decapod_root.join("data").exists());

    // Repeating inspection twice is steady and preserves version_count = 5.
    for _ in 0..2 {
        let after =
            inspect_migration_state_at(&project_root, &project_root, &decapod_root).unwrap();
        assert!(!after.action_required, "expected steady state: {after:?}");
        assert!(after.reason_codes.is_empty());
        assert_eq!(after.version_counter.version_count, Some(5));
        assert_eq!(
            after.version_counter.last_seen_version.as_deref(),
            Some(DECAPOD_VERSION)
        );
        assert!(
            after
                .instructions
                .iter()
                .all(|i| !i.contains("decapod activate")),
            "steady sidecar state must not prescribe decapod activate: {:?}",
            after.instructions
        );
        assert!(!decapod_root.join("data").exists());
    }

    // Re-running record_sidecar_version_transition at steady state is an idempotent no-op.
    let steady_report = record_sidecar_version_transition(&decapod_root).unwrap();
    assert!(!steady_report.version_changed);
    let steady_counter: GeneratedVersionCounter =
        serde_json::from_slice(&fs::read(&counter_path).unwrap()).unwrap();
    assert_eq!(steady_counter.version_count, 5);

    // Genuine pending legacy database warning is preserved when a legacy SQLite artifact appears.
    let data_dir = decapod_root.join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let legacy_db = data_dir.join(schemas::LOCAL_DB_NAME);
    fs::write(&legacy_db, b"legacy-sqlite-bytes").unwrap();
    let with_legacy =
        inspect_migration_state_at(&project_root, &project_root, &decapod_root).unwrap();
    assert!(with_legacy.action_required);
    assert!(with_legacy.database_present);
    assert!(
        with_legacy
            .reason_codes
            .contains(&"LEGACY_DATABASES_PRESENT".to_string())
    );
    assert!(
        with_legacy
            .pending_legacy_databases
            .contains(&schemas::LOCAL_DB_NAME.to_string())
    );
    fs::remove_dir_all(&data_dir).unwrap();

    // Corrupt version_counter.json fails closed without overwriting corrupt bytes.
    fs::write(&counter_path, b"{corrupt version counter").unwrap();
    let err = record_sidecar_version_transition(&decapod_root).unwrap_err();
    assert!(
        err.to_string().contains("VERSION_COUNTER_INVALID"),
        "expected VERSION_COUNTER_INVALID, got: {err}"
    );
    assert_eq!(
        fs::read(&counter_path).unwrap(),
        b"{corrupt version counter"
    );
    assert!(!decapod_root.join("data").exists());

    // Restore valid version counter, then verify corrupt applied.json also fails closed.
    fs::write(
        &counter_path,
        serde_json::json!({
            "schema_version": "1.0.0",
            "version_count": 5,
            "initialized_with_version": "0.205.0",
            "last_seen_version": "0.205.0",
            "updated_at": "1798400000Z"
        })
        .to_string(),
    )
    .unwrap();
    let applied_path = decapod_root.join(GENERATED_APPLIED_MIGRATIONS);
    fs::create_dir_all(applied_path.parent().unwrap()).unwrap();
    fs::write(&applied_path, b"{corrupt applied ledger").unwrap();
    let applied_err = record_sidecar_version_transition(&decapod_root).unwrap_err();
    assert!(
        applied_err.to_string().contains("APPLIED_LEDGER_INVALID"),
        "expected APPLIED_LEDGER_INVALID, got: {applied_err}"
    );
    assert_eq!(fs::read(&applied_path).unwrap(), b"{corrupt applied ledger");
    let still_old: GeneratedVersionCounter =
        serde_json::from_slice(&fs::read(&counter_path).unwrap()).unwrap();
    assert_eq!(
        still_old.last_seen_version, "0.205.0",
        "failing closed on corrupt applied.json must not partially mutate version_counter.json"
    );
    assert!(!decapod_root.join("data").exists());

    // Symlink version_counter.json fails closed without following or modifying link target.
    #[cfg(unix)]
    {
        fs::remove_file(&applied_path).unwrap();
        fs::remove_file(&counter_path).unwrap();
        let outside = root.path().join("outside-sidecar-counter.json");
        fs::write(&outside, b"{\"last_seen_version\":\"0.205.0\"}").unwrap();
        std::os::unix::fs::symlink(&outside, &counter_path).unwrap();
        let sym_err = record_sidecar_version_transition(&decapod_root).unwrap_err();
        assert!(
            sym_err.to_string().contains("VERSION_COUNTER_UNAVAILABLE"),
            "expected VERSION_COUNTER_UNAVAILABLE, got: {sym_err}"
        );
        assert_eq!(
            fs::read(&outside).unwrap(),
            b"{\"last_seen_version\":\"0.205.0\"}"
        );
    }
}
