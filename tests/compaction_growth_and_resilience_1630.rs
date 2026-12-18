//! Issue #1630 proofs: measured before/after lifecycle growth and tail-latency
//! reporting, interrupted migration rollback + idempotent recovery, backup/restore
//! compaction parity, old reader/writer compatibility floors, and reachable-history
//! component garbage collection.

use decapod::core::{
    db::Connection,
    events, schemas,
    storage_compaction::{
        DATA_GROWTH_MEASUREMENT_SCHEMA_VERSION, MeasurementFidelity,
        STORAGE_COMPACTION_CODEC_VERSION, apply_v2_compaction_migration,
        build_data_growth_comparison_report, check_storage_format_compatibility_for_version,
        compact_datastore_lossless, compute_latency_percentiles_us, gc_unreferenced_components,
        measure_datastore_growth_snapshot, verify_backup_restore_compaction_parity,
    },
    todo,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::time::Instant;

fn seed_realistic_uncompacted_store(
    store_root: &Path,
    task_count: usize,
    events_per_task: usize,
    duplicate_prompts: usize,
) -> (u64, Vec<u64>) {
    std::fs::create_dir_all(store_root).expect("create store root");
    todo::initialize_todo_db(store_root).expect("initialize canonical todo db");
    let db_path = events::canonical_db_path(store_root);
    let conn = Connection::open(&db_path).expect("open canonical db");
    conn.execute_batch(schemas::APTITUDE_DB_SCHEMA_AGENT_PROMPTS)
        .expect("ensure agent_prompts table");
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS meta(namespace TEXT NOT NULL, key TEXT NOT NULL, value TEXT NOT NULL, PRIMARY KEY(namespace, key))",
    )
    .expect("ensure meta table");

    let shared_description =
        "Long-lived governed task specification with repeated architecture invariants, proof obligations, and recovery boundaries. "
            .repeat(18);
    let shared_prompt =
        "Always orient via decapod docs ingest and verify claims against exact measured outputs. "
            .repeat(24);

    let mut operation_samples_us = Vec::with_capacity(task_count * events_per_task);
    let mut seq_base: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(seq), 0) FROM events WHERE stream = 'todo'",
            [],
            |r| r.get(0),
        )
        .expect("query max todo seq");

    for t in 0..task_count {
        let task_id = format!("feat_1630_task_{t:04}");
        let hash = format!("hash_{t:04}");
        let now = format!("2026-12-17T00:{:02}:{:02}Z", (t / 60) % 60, t % 60);
        conn.execute(
            "INSERT INTO tasks(id, hash, title, description, status, priority, created_at, updated_at, dir_path, scope)
             VALUES(?1, ?2, ?3, ?4, 'in_progress', 'high', ?5, ?5, 'src/decapod/core', 'repo')",
            decapod::params![
                task_id,
                hash,
                format!("Task #{t} lifecycle verification"),
                shared_description,
                now
            ],
        )
        .expect("insert task");

        for e in 0..events_per_task {
            let started = Instant::now();
            seq_base += 1;
            let event_id = format!("ev_1630_{t:04}_{e:04}");
            let ts = format!(
                "2026-12-17T01:{:02}:{:02}Z",
                (seq_base / 60) % 60,
                seq_base % 60
            );
            // Legacy verbose envelope carrying redundant outer metadata fields
            // (event_id, ts, event_type, actor, task_id) that v2 compaction
            // strips losslessly while reconstructing identically on read.
            let verbose_payload = json!({
                "event_id": event_id,
                "ts": ts,
                "event_type": "task.update",
                "actor": "agent-1630",
                "task_id": task_id,
                "status": "in_progress",
                "step": e,
                "note": "Repeated lifecycle checkpoint payload without changing task identity.",
                "description_snapshot": shared_description,
            })
            .to_string();
            conn.execute(
                "INSERT INTO events(event_id, ts, seq, stream, subject_kind, subject_id, event_type, payload, actor)
                 VALUES(?1, ?2, ?3, 'todo', 'task', ?4, 'task.update', ?5, 'agent-1630')",
                decapod::params![event_id, ts, seq_base, task_id, verbose_payload],
            )
            .expect("insert legacy verbose event");
            operation_samples_us.push(started.elapsed().as_micros().max(1) as u64);
        }
    }

    for p in 0..duplicate_prompts {
        conn.execute(
            "INSERT INTO agent_prompts(id, context, prompt_text, priority, active, usage_count, created_at)
             VALUES(?1, 'orientation', ?2, 100, 1, 1, '2026-12-17T00:00:00Z')",
            decapod::params![format!("prompt_dup_{p:04}"), shared_prompt],
        )
        .expect("insert duplicate prompt");
    }

    let total_ops = (task_count * events_per_task + duplicate_prompts) as u64;
    (total_ops, operation_samples_us)
}

#[test]
fn measured_before_after_lifecycle_growth_and_latency_report_is_lossless_and_pinned() {
    let temp = tempfile::tempdir().expect("tempdir");
    let store_root = temp.path().join("data");
    let task_count = 16usize;
    let events_per_task = 12usize;
    let duplicate_prompts = 60usize;

    let (total_ops, op_samples_us) = seed_realistic_uncompacted_store(
        &store_root,
        task_count,
        events_per_task,
        duplicate_prompts,
    );

    let before = measure_datastore_growth_snapshot(
        &store_root,
        "lifecycle_repeated_updates_and_prompts",
        task_count as u64,
        total_ops,
    )
    .expect("measure before snapshot");
    assert_eq!(before.growth.fidelity, MeasurementFidelity::Exact);
    assert!(before.events_logical_count >= (task_count * events_per_task) as u64);

    // Dry-run must report exact candidates without mutating bytes or logical digest.
    let dry_run = compact_datastore_lossless(&store_root, true, true).expect("dry-run compact");
    assert!(dry_run.dry_run);
    assert!(!dry_run.reclaim_executed);
    assert!(dry_run.lossless_verified);
    assert!(dry_run.events_compacted >= (task_count * events_per_task) as u64);
    assert_eq!(dry_run.prompts_deduplicated, duplicate_prompts - 1);

    let mut compaction_samples_us = Vec::new();
    let started = Instant::now();
    let compacted =
        compact_datastore_lossless(&store_root, false, true).expect("lossless compact + reclaim");
    compaction_samples_us.push(started.elapsed().as_micros().max(1) as u64);

    assert!(!compacted.dry_run);
    assert!(compacted.reclaim_executed);
    assert!(compacted.lossless_verified);
    assert_eq!(compacted.hosted_backend_status, "unavailable_local_only");
    assert!(compacted.events_logical_count >= before.events_logical_count);
    assert!(compacted.events_compacted >= (task_count * events_per_task) as u64);
    assert_eq!(compacted.prompts_deduplicated, duplicate_prompts - 1);
    assert!(compacted.manifest_sha256.is_some());

    let after = measure_datastore_growth_snapshot(
        &store_root,
        "lifecycle_repeated_updates_and_prompts",
        task_count as u64,
        total_ops,
    )
    .expect("measure after snapshot");

    let comparison = build_data_growth_comparison_report(
        "lifecycle_repeated_updates_and_prompts",
        &before,
        &after,
        &op_samples_us,
        &compaction_samples_us,
    )
    .expect("build comparison report");

    assert_eq!(
        comparison.schema_version,
        DATA_GROWTH_MEASUREMENT_SCHEMA_VERSION
    );
    assert_eq!(comparison.binary_version, env!("CARGO_PKG_VERSION"));
    assert_eq!(
        comparison.storage_format_version,
        schemas::STORAGE_FORMAT_VERSION
    );
    assert_eq!(comparison.codec_version, STORAGE_COMPACTION_CODEC_VERSION);
    assert_eq!(comparison.backend_scope, "local_sqlite");
    assert_eq!(comparison.hosted_backend_status, "unavailable_local_only");
    assert!(comparison.lossless_verified);
    assert_eq!(
        comparison.events_logical_sha256,
        before.events_logical_sha256
    );
    assert!(
        comparison.main_db_bytes_delta < 0,
        "expected physical main_db_bytes reduction after deduplicating prompts, compacting verbose envelopes, and reclaiming pages; before={} after={}",
        comparison.before_bytes.main_db_bytes,
        comparison.after_bytes.main_db_bytes
    );
    assert!(
        comparison.after_growth.bytes_per_operation_x100
            < comparison.before_growth.bytes_per_operation_x100,
        "expected per-operation retained footprint to drop; before={} after={}",
        comparison.before_growth.bytes_per_operation_x100,
        comparison.after_growth.bytes_per_operation_x100
    );

    // Exact tail latency percentiles must be monotonic and never fabricated on empty input.
    assert_eq!(
        comparison.operation_latency_us.fidelity,
        MeasurementFidelity::Exact
    );
    assert_eq!(
        comparison.operation_latency_us.sample_count,
        op_samples_us.len()
    );
    assert!(comparison.operation_latency_us.min_us <= comparison.operation_latency_us.p50_us);
    assert!(comparison.operation_latency_us.p50_us <= comparison.operation_latency_us.p95_us);
    assert!(comparison.operation_latency_us.p95_us <= comparison.operation_latency_us.p99_us);
    assert!(comparison.operation_latency_us.p99_us <= comparison.operation_latency_us.max_us);
    assert_eq!(
        compute_latency_percentiles_us(&[]).fidelity,
        MeasurementFidelity::Unavailable
    );

    // Host CPU and peak RSS must be explicitly marked Unavailable rather than estimated.
    assert_eq!(
        comparison.cpu_time_us.fidelity,
        MeasurementFidelity::Unavailable
    );
    assert!(comparison.cpu_time_us.value.is_none());
    assert_eq!(
        comparison.peak_rss_bytes.fidelity,
        MeasurementFidelity::Unavailable
    );
    assert!(comparison.peak_rss_bytes.value.is_none());

    // Negative control: divergent logical digest fails closed.
    let mut tampered_after = after.clone();
    tampered_after.events_logical_sha256 = "0".repeat(64);
    let err = build_data_growth_comparison_report(
        "tampered",
        &before,
        &tampered_after,
        &op_samples_us,
        &compaction_samples_us,
    )
    .expect_err("tampered digest must fail closed");
    assert!(
        err.to_string().contains("RELATIONAL_COMPACTION_UNSAFE"),
        "unexpected error: {err}"
    );
}

#[test]
fn interrupted_migration_rolls_back_atomically_and_recovers_idempotently() {
    let temp = tempfile::tempdir().expect("tempdir");
    let store_root = temp.path().join("data");
    let (_ops, _samples) = seed_realistic_uncompacted_store(&store_root, 4, 6, 12);
    let before =
        measure_datastore_growth_snapshot(&store_root, "interruption", 4, 36).expect("before");

    let db_path = events::canonical_db_path(&store_root);
    let conn = Connection::open(&db_path).expect("open db");
    // Clear any initial format_version stamp so this fixture simulates an unmigrated v1 store.
    conn.execute(
        "DELETE FROM meta WHERE namespace = ?1 AND key = 'format_version'",
        decapod::params![schemas::STORAGE_FORMAT_META_NAMESPACE],
    )
    .expect("simulate legacy v1 unmigrated store");
    conn.execute_batch(schemas::STORAGE_MIGRATION_MANIFESTS_SCHEMA)
        .expect("precreate manifests table for fault injection");
    // Simulate mid-migration crash right as the migration manifest is committed.
    conn.execute(
        "CREATE TRIGGER fail_mid_migration
         BEFORE INSERT ON storage_migration_manifests
         BEGIN
             SELECT RAISE(ABORT, 'simulated mid-migration crash');
         END",
        [],
    )
    .expect("install fault trigger");

    let interrupted = apply_v2_compaction_migration(&conn);
    assert!(interrupted.is_err(), "fault-injected migration must fail");
    assert!(
        conn.is_autocommit(),
        "failed migration must roll back and restore autocommit"
    );

    // Verify full atomic rollback: no v2 format stamp, all 12 duplicate prompts still present,
    // and logical event digest completely intact.
    let stamped_format: Option<String> = conn
        .query_row(
            "SELECT value FROM meta WHERE namespace = ?1 AND key = 'format_version'",
            decapod::params![schemas::STORAGE_FORMAT_META_NAMESPACE],
            |r| r.get(0),
        )
        .ok();
    assert!(
        stamped_format.is_none(),
        "rolled-back migration must not leave partial format_version stamp"
    );
    let prompt_rows_after_abort: i64 = conn
        .query_row("SELECT COUNT(*) FROM agent_prompts", [], |r| r.get(0))
        .expect("count prompts after abort");
    assert_eq!(prompt_rows_after_abort, 12);
    let after_abort = measure_datastore_growth_snapshot(&store_root, "after_abort", 4, 36)
        .expect("measure after abort");
    assert_eq!(
        after_abort.events_logical_sha256,
        before.events_logical_sha256
    );

    // Clear simulated crash and verify recovery + idempotent re-execution.
    conn.execute_batch("DROP TRIGGER fail_mid_migration")
        .expect("drop fault trigger");
    let recovered_first = apply_v2_compaction_migration(&conn).expect("recover migration cleanly");
    let recovered_second =
        apply_v2_compaction_migration(&conn).expect("second migration call must be idempotent");

    let after_recover = measure_datastore_growth_snapshot(&store_root, "after_recover", 4, 36)
        .expect("measure after recover");
    assert_eq!(
        after_recover.events_logical_sha256,
        before.events_logical_sha256
    );
    assert_eq!(
        recovered_second.events_logical_sha256,
        recovered_first.events_logical_sha256
    );
    assert_eq!(
        recovered_first.format_version,
        schemas::STORAGE_FORMAT_VERSION
    );
    assert_eq!(recovered_second.prompt_dedupe.duplicate_rows_removed, 0);
    assert_eq!(recovered_second.event_compaction.compacted_rows, 0);
    let prompt_rows_recovered: i64 = conn
        .query_row("SELECT COUNT(*) FROM agent_prompts", [], |r| r.get(0))
        .expect("count prompts after recovery");
    assert_eq!(prompt_rows_recovered, 1);
}

#[test]
fn backup_restore_compaction_parity_and_tamper_detection() {
    let temp = tempfile::tempdir().expect("tempdir");
    let src_root = temp.path().join("src_data");
    let restored_root = temp.path().join("restored_data");
    std::fs::create_dir_all(&restored_root).expect("create restored root");

    let (_ops, _samples) = seed_realistic_uncompacted_store(&src_root, 6, 8, 10);
    let compacted =
        compact_datastore_lossless(&src_root, false, true).expect("compact source store");
    assert!(compacted.lossless_verified);

    // Physical SQLite backup via VACUUM INTO to a clean destination file.
    let src_db = events::canonical_db_path(&src_root);
    let restored_db = events::canonical_db_path(&restored_root);
    {
        let conn = Connection::open(&src_db).expect("open source db");
        conn.execute(
            "VACUUM INTO ?1",
            decapod::params![restored_db.to_string_lossy().to_string()],
        )
        .expect("vacuum backup into restored path");
    }

    let parity = verify_backup_restore_compaction_parity(&src_root, &restored_root)
        .expect("backup/restore parity must succeed");
    assert!(parity.parity_verified);
    assert!(parity.restored_integrity_ok);
    assert_eq!(parity.restored_fk_violations, 0);
    // Restored store includes the broker audit row emitted when `data.compact`
    // finished, so its full event count is >= the pre-exit report count and
    // matches the source DB byte-for-byte.
    assert!(parity.events_logical_count >= compacted.events_logical_count);
    assert_eq!(parity.events_logical_sha256.len(), 64);
    assert_eq!(parity.tasks_count, 6);
    assert_eq!(
        parity.format_version.as_deref(),
        Some(schemas::STORAGE_FORMAT_VERSION.to_string().as_str())
    );
    assert!(parity.min_reader_version.is_some());
    assert!(parity.min_writer_version.is_some());

    // Negative control: altering a restored task row must be rejected.
    {
        let conn = Connection::open(&restored_db).expect("open restored db");
        conn.execute(
            "UPDATE tasks SET title = 'tampered-title' WHERE id = 'feat_1630_task_0000'",
            [],
        )
        .expect("tamper task row");
    }
    let err = verify_backup_restore_compaction_parity(&src_root, &restored_root)
        .expect_err("tampered restored store must fail parity check");
    assert!(
        err.to_string().contains("RELATIONAL_COMPACTION_UNSAFE"),
        "unexpected error: {err}"
    );
}

#[test]
fn old_reader_writer_compatibility_floor_and_reachable_history_gc_preservation() {
    let temp = tempfile::tempdir().expect("tempdir");
    let store_root = temp.path().join("data");
    let (_ops, _samples) = seed_realistic_uncompacted_store(&store_root, 2, 4, 4);
    compact_datastore_lossless(&store_root, false, false).expect("compact store");

    let db_path = events::canonical_db_path(&store_root);
    let conn = Connection::open(&db_path).expect("open db");

    // Old reader and old writer below stamped min_reader_version / min_writer_version fail closed.
    let old_reader_err = check_storage_format_compatibility_for_version(&conn, "0.140.0", false)
        .expect_err("old reader below min_reader_version must be rejected");
    assert!(
        old_reader_err
            .to_string()
            .contains("STORAGE_FORMAT_INCOMPATIBLE"),
        "unexpected old reader error: {old_reader_err}"
    );
    let old_writer_err = check_storage_format_compatibility_for_version(&conn, "0.140.0", true)
        .expect_err("old writer below min_writer_version must be rejected");
    assert!(
        old_writer_err
            .to_string()
            .contains("STORAGE_FORMAT_INCOMPATIBLE"),
        "unexpected old writer error: {old_writer_err}"
    );
    check_storage_format_compatibility_for_version(&conn, env!("CARGO_PKG_VERSION"), true)
        .expect("current binary version must satisfy reader/writer compatibility floor");

    // Seed three content-addressed components:
    // 1. Reachable via storage_component_refs
    // 2. Reachable ONLY via an embedded historical task.journal.checkpoint event
    // 3. Unreferenced orphan eligible for GC
    let comp_ref_bytes = b"referenced-via-table".to_vec();
    let comp_ref_sha = format!("{:x}", Sha256::digest(&comp_ref_bytes));
    let comp_hist_bytes = b"referenced-via-checkpoint-event".to_vec();
    let comp_hist_sha = format!("{:x}", Sha256::digest(&comp_hist_bytes));
    let comp_orphan_bytes = b"orphan-unreferenced-payload".to_vec();
    let comp_orphan_sha = format!("{:x}", Sha256::digest(&comp_orphan_bytes));

    for (kind, bytes, sha) in [
        ("description", &comp_ref_bytes, &comp_ref_sha),
        ("checkpoint_blob", &comp_hist_bytes, &comp_hist_sha),
        ("orphan_blob", &comp_orphan_bytes, &comp_orphan_sha),
    ] {
        conn.execute(
            "INSERT INTO storage_components(component_kind, codec_version, byte_len, content_sha256, stored_bytes, created_at)
             VALUES(?1, 1, ?2, ?3, ?4, '2026-12-17T02:00:00Z')",
            decapod::params![kind, bytes.len() as i64, sha, bytes.as_slice()],
        )
        .expect("insert component");
    }

    conn.execute(
        "INSERT INTO storage_component_refs(ref_scope, ref_id, component_kind, codec_version, byte_len, content_sha256)
         VALUES('task', 'feat_1630_task_0000', 'description', 1, ?1, ?2)",
        decapod::params![comp_ref_bytes.len() as i64, comp_ref_sha],
    )
    .expect("insert storage_component_ref");

    let next_seq: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM events WHERE stream = 'todo'",
            [],
            |r| r.get(0),
        )
        .expect("next todo seq");
    let checkpoint_payload = json!({
        "component_refs": {
            "primary": {
                "kind": "checkpoint_blob",
                "codec_version": 1,
                "byte_len": comp_hist_bytes.len(),
                "content_sha256": comp_hist_sha,
            }
        }
    })
    .to_string();
    conn.execute(
        "INSERT INTO events(event_id, ts, seq, stream, subject_kind, subject_id, event_type, payload, actor)
         VALUES('ev_1630_ckpt_ref', '2026-12-17T02:01:00Z', ?1, 'todo', 'task', 'feat_1630_task_0000', 'task.journal.checkpoint', ?2, 'agent-1630')",
        decapod::params![next_seq, checkpoint_payload],
    )
    .expect("insert checkpoint event");

    let dry_gc = gc_unreferenced_components(&conn, true).expect("dry-run component GC");
    assert_eq!(dry_gc.total_components_scanned, 3);
    assert_eq!(dry_gc.referenced_components, 2);
    assert_eq!(dry_gc.unreferenced_components, 1);
    assert_eq!(dry_gc.deleted_components, 0);
    assert_eq!(
        dry_gc.reclaimable_payload_bytes,
        comp_orphan_bytes.len() as u64
    );

    let live_gc = gc_unreferenced_components(&conn, false).expect("live component GC");
    assert_eq!(live_gc.referenced_components, 2);
    assert_eq!(live_gc.unreferenced_components, 1);
    assert_eq!(live_gc.deleted_components, 1);

    // Second GC pass is completely idempotent and preserves both reachable components.
    let second_gc = gc_unreferenced_components(&conn, false).expect("idempotent second GC");
    assert_eq!(second_gc.total_components_scanned, 2);
    assert_eq!(second_gc.referenced_components, 2);
    assert_eq!(second_gc.unreferenced_components, 0);
    assert_eq!(second_gc.deleted_components, 0);
}
