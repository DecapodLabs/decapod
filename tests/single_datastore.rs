use decapod::core::db::Connection;
use decapod::core::{broker::DbBroker, db, events, migration, schemas, todo};
use tempfile::tempdir;

#[test]
fn fresh_subsystems_share_one_local_database() {
    let temp = tempdir().unwrap();
    let data = temp.path().join("data");

    todo::initialize_todo_db(&data).unwrap();
    decapod::plugins::health::initialize_health_db(&data).unwrap();
    decapod::plugins::federation::initialize_federation_db(&data).unwrap();
    #[cfg(feature = "legacy-bundled-plugins")]
    {
        decapod::plugins::cron::initialize_cron_db(&data).unwrap();
        decapod::plugins::reflex::initialize_reflex_db(&data).unwrap();
        decapod::plugins::lcm::initialize_lcm_db(&data).unwrap();
        decapod::plugins::aptitude::initialize_aptitude_db(&data).unwrap();
    }

    let local = data.join(schemas::LOCAL_DB_NAME);
    assert!(local.is_file());
    for legacy_name in [
        schemas::TODO_DB_NAME,
        schemas::GOVERNANCE_DB_NAME,
        schemas::MEMORY_DB_NAME,
        schemas::AUTOMATION_DB_NAME,
        schemas::LCM_DB_NAME,
    ] {
        assert!(
            !data.join(legacy_name).exists(),
            "unexpected legacy file: {legacy_name}"
        );
    }

    let conn = Connection::open(local).unwrap();
    // Consolidated surface (#1126–#1131): unified events, agents, node_edges.
    for table in [
        "meta",
        "tasks",
        "task_tags",
        "agents",
        "claims",
        "nodes",
        "node_edges",
        "events",
    ] {
        let exists = conn.has_table(table).unwrap();
        assert!(exists, "missing table {table}");
    }
    #[cfg(feature = "legacy-bundled-plugins")]
    for table in ["cron_jobs", "reflexes", "preferences", "originals_index"] {
        let exists = conn.has_table(table).unwrap();
        assert!(exists, "missing table {table}");
    }
    // Per-stream event tables and folded graph/agent satellites must not bootstrap.
    for table in [
        "broker_events",
        "todo_events",
        "federation_events",
        "task_events",
        "edges",
        "sources",
        "patterns",
        "agent_presence",
        "agent_trust",
        "agent_expertise",
        "agent_category_claims",
    ] {
        let exists = conn.has_table(table).unwrap();
        assert!(!exists, "unexpected deprecated table {table}");
    }
}

#[test]
fn legacy_jsonl_is_imported_idempotently_without_new_jsonl_writes() {
    let temp = tempdir().unwrap();
    let decapod_root = temp.path().join(".decapod");
    let data = decapod_root.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let legacy = data.join(schemas::TODO_EVENTS_NAME);
    let legacy_content = "{\"event_id\":\"legacy-todo-1\",\"ts\":\"2026-01-01T00:00:00Z\",\"event_type\":\"task.add\",\"task_id\":\"feat_legacy\",\"payload\":{\"title\":\"legacy\"},\"actor\":\"migration\"}\n";
    std::fs::write(&legacy, legacy_content).unwrap();

    migration::check_and_migrate(&decapod_root).unwrap();
    migration::check_and_migrate(&decapod_root).unwrap();

    let conn = db::db_connect(&data.join(schemas::LOCAL_DB_NAME).to_string_lossy()).unwrap();
    let (count, seq, payload): (i64, i64, String) = conn
        .query_row(
            "SELECT COUNT(*), MAX(seq), MAX(payload) FROM events WHERE stream='todo' AND event_id='legacy-todo-1'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(count, 1);
    assert_eq!(seq, 1);
    assert!(payload.contains("legacy"));
    // Live JSONL is retired after one-shot import; content lives only in SQLite.
    assert!(!legacy.exists(), "live todo.events.jsonl must be retired");
    let retired = data
        .join(events::RETIRED_JSONL_DIR)
        .join(schemas::TODO_EVENTS_NAME);
    assert!(
        retired.exists(),
        "retired copy should exist under .retired-jsonl"
    );
    assert_eq!(std::fs::read_to_string(&retired).unwrap(), legacy_content);
    assert!(events::table_for_stream(events::TODO).is_some());
}

#[test]
fn legacy_stream_sequences_are_normalized_around_existing_unique_index() {
    let temp = tempdir().unwrap();
    let decapod_root = temp.path().join(".decapod");
    let data = decapod_root.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let local = data.join(schemas::LOCAL_DB_NAME);
    let conn = Connection::open(&local).unwrap();
    conn.execute_batch(schemas::EVENTS_TABLE_SCHEMA).unwrap();
    conn.execute(
        "CREATE UNIQUE INDEX events_stream_seq ON events(stream, seq)",
        [],
    )
    .unwrap();
    conn.execute_batch(
        "CREATE TABLE other_stream (stream TEXT, seq INTEGER);
         CREATE UNIQUE INDEX other_stream_seq ON other_stream(stream, seq);",
    )
    .unwrap();
    conn.execute(
        "INSERT INTO events(event_id, ts, seq, stream, event_type, payload, actor)
         VALUES('canonical-1', '2026-01-01T00:00:00Z', 1, 'broker', 'op', '{}', 'test')",
        [],
    )
    .unwrap();
    conn.execute(
        "CREATE TABLE broker_events(
            event_id TEXT PRIMARY KEY,
            ts TEXT NOT NULL,
            seq INTEGER NOT NULL,
            event_type TEXT NOT NULL,
            payload TEXT NOT NULL,
            actor TEXT NOT NULL
        )",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO broker_events(event_id, ts, seq, event_type, payload, actor)
         VALUES('legacy-1', '2026-01-02T00:00:00Z', 1, 'op', '{}', 'migration')",
        [],
    )
    .unwrap();

    events::ensure_tables(&conn).unwrap();

    let rows = events::query(&data, events::BROKER, usize::MAX).unwrap();
    assert_eq!(
        rows.len(),
        2,
        "legacy row must not be dropped on seq collision"
    );
    let mut seqs = rows.iter().map(|row| row.seq).collect::<Vec<_>>();
    seqs.sort_unstable();
    assert_eq!(seqs, vec![1, 2]);
    let schema = conn.inspect_schema().unwrap();
    assert!(schema.indexes.iter().any(|index| {
        index.name == "idx_events_stream_seq_unique"
            && index.unique
            && index.columns == ["stream", "seq"]
    }));
    assert!(schema.indexes.iter().any(|index| {
        index.name == "other_stream_seq" && index.table == "other_stream" && index.unique
    }));
}

#[test]
fn canonical_duplicate_sequences_are_normalized_without_legacy_tables_or_unique_index() {
    let temp = tempdir().unwrap();
    let data = temp.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let local = data.join(schemas::LOCAL_DB_NAME);
    let conn = Connection::open(&local).unwrap();
    conn.execute_batch(schemas::EVENTS_TABLE_SCHEMA).unwrap();

    assert!(!conn.has_table("broker_events").unwrap());
    assert!(
        !conn
            .inspect_schema()
            .unwrap()
            .indexes
            .iter()
            .any(|index| { index.unique && index.columns == ["stream", "seq"] })
    );

    // Match the #1280 reporter's canonical-only shape: 17,392 broker rows,
    // 16,151 distinct sequences, 1,240 duplicate groups, and no legacy table.
    conn.execute_batch(
        r#"
        WITH RECURSIVE base(seq) AS (
            SELECT 1
            UNION ALL
            SELECT seq + 1 FROM base WHERE seq < 16151
        )
        INSERT INTO events(event_id, ts, seq, stream, event_type, payload, actor)
        SELECT printf('base-%05d', seq), printf('178668%05dZ', seq), seq,
               'broker', 'test', '{}', 'test'
        FROM base;

        WITH RECURSIVE duplicates(seq) AS (
            SELECT 10040
            UNION ALL
            SELECT seq + 1 FROM duplicates WHERE seq < 11279
        )
        INSERT INTO events(event_id, ts, seq, stream, event_type, payload, actor)
        SELECT printf('duplicate-%05d', seq), printf('178669%05dZ', seq), seq,
               'broker', 'test', '{}', 'test'
        FROM duplicates;

        INSERT INTO events(event_id, ts, seq, stream, event_type, payload, actor)
        VALUES('duplicate-extra', '17866999999Z', 10040, 'broker', 'test', '{}', 'test');
        "#,
    )
    .unwrap();

    let before: (i64, i64, i64) = conn
        .query_row(
            "SELECT COUNT(*), COUNT(DISTINCT seq),
                    (SELECT COUNT(*) FROM (
                        SELECT seq FROM events WHERE stream = 'broker'
                        GROUP BY seq HAVING COUNT(*) > 1
                    ))
             FROM events WHERE stream = 'broker'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(before, (17_392, 16_151, 1_240));

    events::ensure_tables(&conn).unwrap();

    let after: (i64, i64, i64, i64) = conn
        .query_row(
            "SELECT COUNT(*), COUNT(DISTINCT seq), MIN(seq), MAX(seq)
             FROM events WHERE stream = 'broker'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(after, (17_392, 17_392, 1, 17_392));
    assert!(conn.inspect_schema().unwrap().indexes.iter().any(|index| {
        index.name == "idx_events_stream_seq_unique"
            && index.unique
            && index.columns == ["stream", "seq"]
    }));
}

#[test]
fn normalization_reports_residual_duplicates_before_creating_unique_index() {
    let temp = tempdir().unwrap();
    let data = temp.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let local = data.join(schemas::LOCAL_DB_NAME);
    let conn = Connection::open(&local).unwrap();
    conn.execute_batch(schemas::EVENTS_TABLE_SCHEMA).unwrap();
    conn.execute(
        "INSERT INTO events(event_id, ts, seq, stream, event_type, payload, actor)
         VALUES('first', '1Z', 1, 'broker', 'test', '{}', 'test'),
               ('second', '2Z', 1, 'broker', 'test', '{}', 'test')",
        [],
    )
    .unwrap();
    conn.execute(
        "CREATE TRIGGER preserve_second_sequence
         BEFORE UPDATE OF seq ON events
         WHEN OLD.event_id = 'second'
         BEGIN
             SELECT RAISE(IGNORE);
         END",
        [],
    )
    .unwrap();

    let error = events::ensure_tables(&conn).unwrap_err().to_string();
    assert!(
        error.contains("EVENT_SEQUENCE_NORMALIZATION_INCOMPLETE")
            && error.contains("1 duplicate (stream, seq) group"),
        "unexpected normalization error: {error}"
    );
    assert!(
        !conn
            .inspect_schema()
            .unwrap()
            .indexes
            .iter()
            .any(|index| { index.name == "idx_events_stream_seq_unique" })
    );
}

#[test]
fn unbounded_event_queries_page_large_streams_newest_first() {
    let temp = tempdir().unwrap();
    let data = temp.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let local = data.join(schemas::LOCAL_DB_NAME);
    let conn = Connection::open(&local).unwrap();
    events::ensure_tables(&conn).unwrap();
    conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    for index in 0..4096 {
        events::append_on_conn(
            &conn,
            events::BROKER,
            &serde_json::json!({
                "event_id": format!("broker-{index:04}"),
                "ts": "2026-01-01T00:00:00Z",
                "event_type": "test",
                "payload": {"index": index},
                "actor": "test"
            }),
        )
        .unwrap();
    }
    conn.execute_batch("COMMIT").unwrap();

    let rows = events::query(&data, events::BROKER, usize::MAX).unwrap();
    assert_eq!(rows.len(), 4096);
    assert_eq!(rows.first().unwrap().seq, 4096);
    assert_eq!(rows.last().unwrap().seq, 1);
}

#[test]
fn broker_replay_handles_the_reported_20384_event_scale() {
    let temp = tempdir().unwrap();
    let data = temp.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let local = data.join(schemas::LOCAL_DB_NAME);
    let conn = Connection::open(&local).unwrap();
    events::ensure_tables(&conn).unwrap();

    // Match #1281's 9,785 pending and 10,599 success rows. Every pending
    // operation is followed by its terminal event; the remaining successes
    // represent operations whose pending rows predate the retained fixture.
    conn.execute_batch(
        r#"
        WITH RECURSIVE pairs(id) AS (
            SELECT 1
            UNION ALL
            SELECT id + 1 FROM pairs WHERE id < 9785
        )
        INSERT INTO events(event_id, ts, seq, stream, event_type, payload, actor)
        SELECT printf('pending-%05d', id), '1786700000Z', (id * 2) - 1,
               'broker', 'test.write',
               printf('{"ts":"1786700000Z","event_id":"pending-%05d","actor":"test","intent_ref":"intent-%05d","op":"test.write","db_id":"decapod.db","status":"pending"}', id, id),
               'test'
        FROM pairs
        UNION ALL
        SELECT printf('success-%05d', id), '1786700000Z', id * 2,
               'broker', 'test.write',
               printf('{"ts":"1786700000Z","event_id":"success-%05d","actor":"test","intent_ref":"intent-%05d","op":"test.write","db_id":"decapod.db","status":"success"}', id, id),
               'test'
        FROM pairs;

        WITH RECURSIVE extra_successes(id) AS (
            SELECT 1
            UNION ALL
            SELECT id + 1 FROM extra_successes WHERE id < 814
        )
        INSERT INTO events(event_id, ts, seq, stream, event_type, payload, actor)
        SELECT printf('extra-success-%04d', id), '1786700000Z', 19570 + id,
               'broker', 'test.write',
               printf('{"ts":"1786700000Z","event_id":"extra-success-%04d","actor":"test","intent_ref":"extra-intent-%04d","op":"test.write","db_id":"decapod.db","status":"success"}', id, id),
               'test'
        FROM extra_successes;
        "#,
    )
    .unwrap();

    let report = DbBroker::new(&data).verify_replay().unwrap();
    assert_eq!(report.total_events, 20_384);
    assert!(
        report.divergences.is_empty(),
        "paired broker events must replay without divergence: {:?}",
        report.divergences
    );
}

#[test]
fn legacy_databases_are_copied_into_the_canonical_database() {
    let temp = tempdir().unwrap();
    let decapod_root = temp.path().join(".decapod");
    let data = decapod_root.join("data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(data.join("operator-notes")).unwrap();
    std::fs::write(
        data.join("operator-notes").join("retention.txt"),
        "preserve this artifact",
    )
    .unwrap();

    let legacy_todo = data.join(schemas::TODO_DB_NAME);
    let conn = Connection::open(&legacy_todo).unwrap();
    conn.execute_batch(
        "CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
         INSERT INTO meta(key, value) VALUES('schema_version', '15');",
    )
    .unwrap();
    conn.execute(schemas::TODO_DB_SCHEMA_TASKS, []).unwrap();
    conn.execute(
        "INSERT INTO tasks(id, hash, title, created_at, updated_at, dir_path, scope)
         VALUES('feat_abcdefghijklmnop', 'abcdef', 'legacy task', '1Z', '1Z', '', 'root')",
        [],
    )
    .unwrap();
    let legacy_governance = Connection::open(data.join(schemas::GOVERNANCE_DB_NAME)).unwrap();
    legacy_governance
        .execute(schemas::HEALTH_DB_SCHEMA_CLAIMS, [])
        .unwrap();
    legacy_governance
        .execute(
            "INSERT INTO claims(id, subject, kind, created_at) VALUES('claim-1', 'legacy', 'test', '1Z')",
            [],
        )
        .unwrap();
    let legacy_memory = Connection::open(data.join(schemas::MEMORY_DB_NAME)).unwrap();
    legacy_memory
        .execute(schemas::MEMORY_DB_SCHEMA_NODES, [])
        .unwrap();
    legacy_memory
        .execute(
            "INSERT INTO nodes(id, node_type, title, created_at, updated_at, dir_path)
             VALUES('node-1', 'observation', 'legacy node', '1Z', '1Z', '')",
            [],
        )
        .unwrap();

    migration::check_and_migrate(&decapod_root).unwrap();

    let local = data.join(schemas::LOCAL_DB_NAME);
    assert!(local.is_file());
    assert!(!legacy_todo.exists());
    assert_eq!(
        std::fs::read_to_string(data.join("operator-notes").join("retention.txt")).unwrap(),
        "preserve this artifact"
    );
    let conn = db::db_connect(&local.to_string_lossy()).unwrap();
    let title: String = conn
        .query_row(
            "SELECT title FROM tasks WHERE id='feat_abcdefghijklmnop'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(title, "legacy task");
    let claim_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM claims WHERE id='claim-1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(claim_count, 1);
    let node_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM nodes WHERE id='node-1'", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(node_count, 1);
    let namespace: String = conn
        .query_row(
            "SELECT namespace FROM meta WHERE key='schema_version'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(namespace, schemas::TODO_META_NAMESPACE);
}

#[test]
fn stale_legacy_sqlite_sidecars_are_migrated_without_touching_unknown_files() {
    let temp = tempdir().unwrap();
    let decapod_root = temp.path().join(".decapod");
    let data = decapod_root.join("data");

    todo::initialize_todo_db(&data).unwrap();
    std::fs::write(data.join("todo.db-wal"), "stale sidecar").unwrap();
    std::fs::write(data.join("operator-note.txt"), "keep").unwrap();

    migration::check_and_migrate_with_backup(&decapod_root, |_| Ok(())).unwrap();

    assert!(!data.join("todo.db-wal").exists());
    assert_eq!(
        std::fs::read_to_string(data.join("operator-note.txt")).unwrap(),
        "keep"
    );
    assert!(data.join(schemas::LOCAL_DB_NAME).is_file());
}

#[test]
fn legacy_feedback_and_dot_broker_dedupe_migrate_losslessly_into_single_datastore() {
    let temp = tempdir().unwrap();
    let decapod_root = temp.path().join(".decapod");
    let data = decapod_root.join("data");
    std::fs::create_dir_all(&data).unwrap();

    // Seed legacy feedback.db and broker.dedupe.db (dot-separated legacy filename)
    {
        let fb = db::db_connect(&data.join(schemas::FEEDBACK_DB_NAME).to_string_lossy()).unwrap();
        fb.execute_batch(schemas::FEEDBACK_DB_SCHEMA).unwrap();
        fb.execute(
            "INSERT INTO feedback(id, source, text, links, created_at) VALUES(?1, ?2, ?3, ?4, ?5)",
            db::params![
                "fb_01",
                "operator",
                "keep single sqlite",
                "",
                "2026-11-22T00:00:00Z"
            ],
        )
        .unwrap();
    }
    {
        let dedupe = db::db_connect(&data.join("broker.dedupe.db").to_string_lossy()).unwrap();
        dedupe
            .execute_batch(
                "CREATE TABLE request_dedupe (
                    request_id TEXT PRIMARY KEY,
                    payload_hash TEXT NOT NULL,
                    status TEXT NOT NULL,
                    commit_marker TEXT,
                    result_envelope TEXT NOT NULL,
                    retry_after_ms_hint INTEGER,
                    created_at TEXT NOT NULL
                );",
            )
            .unwrap();
        dedupe
            .execute(
                "INSERT INTO request_dedupe(request_id, payload_hash, status, result_envelope, created_at)
                 VALUES(?1, ?2, ?3, ?4, ?5)",
                db::params![
                    "req_01",
                    "sha256:abc",
                    "committed",
                    "{\"ok\":true}",
                    "2026-11-22T00:00:00Z"
                ],
            )
            .unwrap();
    }

    migration::check_and_migrate_with_backup(&decapod_root, |_| Ok(())).unwrap();
    // Re-running migration must be idempotent.
    migration::check_and_migrate_with_backup(&decapod_root, |_| Ok(())).unwrap();

    assert!(data.join(schemas::LOCAL_DB_NAME).is_file());
    assert!(!data.join(schemas::FEEDBACK_DB_NAME).exists());
    assert!(!data.join("broker.dedupe.db").exists());

    let conn = db::db_connect(&data.join(schemas::LOCAL_DB_NAME).to_string_lossy()).unwrap();
    let fb_text: String = conn
        .query_row("SELECT text FROM feedback WHERE id = 'fb_01'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(fb_text, "keep single sqlite");

    let dedupe_status: String = conn
        .query_row(
            "SELECT status FROM request_dedupe WHERE request_id = 'req_01'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(dedupe_status, "committed");

    // Plugin schemas must advertise canonical decapod.db, not legacy sidecars.
    #[cfg(feature = "legacy-bundled-plugins")]
    {
        let fb_schema = decapod::plugins::feedback::schema();
        assert_eq!(fb_schema["storage"], serde_json::json!(["decapod.db"]));
        let decide_schema = decapod::plugins::decide::schema();
        assert_eq!(decide_schema["storage"], serde_json::json!(["decapod.db"]));
    }
}

#[test]
fn all_subsystems_share_single_db_with_reconciled_table_inventory() {
    let temp = tempdir().unwrap();
    let decapod_root = temp.path().join(".decapod");
    let data = decapod_root.join("data");
    std::fs::create_dir_all(&data).unwrap();

    // Run initial migration fold first (as on repo startup), then initialize every active subsystem (#1118, #2277).
    todo::initialize_todo_db(&data).unwrap();
    migration::check_and_migrate(&decapod_root).unwrap();

    todo::initialize_todo_db(&data).unwrap();
    decapod::plugins::health::initialize_health_db(&data).unwrap();
    decapod::plugins::federation::initialize_federation_db(&data).unwrap();
    #[cfg(feature = "legacy-bundled-plugins")]
    {
        decapod::plugins::decide::initialize_decide_db(&data).unwrap();
        decapod::plugins::cron::initialize_cron_db(&data).unwrap();
        decapod::plugins::reflex::initialize_reflex_db(&data).unwrap();
        decapod::plugins::lcm::initialize_lcm_db(&data).unwrap();
        decapod::plugins::aptitude::initialize_aptitude_db(&data).unwrap();
        decapod::plugins::archive::initialize_archive_db(&data).unwrap();
        decapod::plugins::feedback::initialize_feedback_db(&data).unwrap();
    }
    decapod::plugins::policy::initialize_policy_db(&data).unwrap();
    decapod::core::obligation::initialize_obligation_db(&data).unwrap();
    db::initialize_knowledge_db(&data).unwrap();

    // Ensure repository_scope and events/legacy_event_imports before compaction.
    {
        let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
        decapod::core::storage_scope::ensure(&conn, &data).unwrap();
        events::ensure_tables(&conn).unwrap();
    }

    // Ensure compaction storage tables exist as in live production stores.
    decapod::core::storage_compaction::compact_datastore_lossless(&data, false, false).unwrap();

    // Verify ONLY canonical decapod.db (plus optional lock/WAL sidecars) exists in data/ — zero legacy *.db or *.events.jsonl files.
    let mut non_canonical_dbs = Vec::new();
    let mut jsonl_files = Vec::new();
    for entry in std::fs::read_dir(&data).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        if name.ends_with(".db") && name != schemas::LOCAL_DB_NAME {
            non_canonical_dbs.push(name);
        } else if name.ends_with(".events.jsonl") {
            jsonl_files.push(name);
        }
    }
    assert!(
        non_canonical_dbs.is_empty(),
        "unexpected per-subsystem .db files: {non_canonical_dbs:?}"
    );
    assert!(
        jsonl_files.is_empty(),
        "unexpected .events.jsonl files: {jsonl_files:?}"
    );

    // Compare discovered runtime catalog against active/lazy sets in docs/datastore-v2/logical_contract_v1.json (#1132, #2277).
    let contract: serde_json::Value = serde_json::from_str(include_str!(
        "../docs/datastore-v2/logical_contract_v1.json"
    ))
    .unwrap();
    let mut active_contract_tables = std::collections::BTreeSet::new();
    let mut lazy_contract_tables = std::collections::BTreeSet::new();
    for table in contract["tables"].as_array().unwrap() {
        let name = table["logical_name"].as_str().unwrap().to_string();
        if table.get("bootstrap").and_then(|v| v.as_str()) == Some("lazy") {
            lazy_contract_tables.insert(name);
        } else {
            active_contract_tables.insert(name);
        }
    }
    assert!(
        !active_contract_tables.is_empty(),
        "contract must enumerate active runtime tables"
    );

    let discover_runtime_tables = || -> std::collections::BTreeSet<String> {
        let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
        let mut stmt = conn
            .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")
            .unwrap();
        stmt.query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };

    // All active contract tables must be present after startup migration + subsystem initialization,
    // and every discovered runtime table must belong to the reconciled active+lazy contract set.
    let all_contract_tables: std::collections::BTreeSet<String> = active_contract_tables
        .union(&lazy_contract_tables)
        .cloned()
        .collect();
    let startup_runtime_tables = discover_runtime_tables();
    #[cfg(feature = "legacy-bundled-plugins")]
    assert!(
        active_contract_tables.is_subset(&startup_runtime_tables),
        "missing active contract tables: {:?}",
        active_contract_tables
            .difference(&startup_runtime_tables)
            .collect::<Vec<_>>()
    );
    assert!(
        startup_runtime_tables.is_subset(&all_contract_tables),
        "unexpected runtime tables absent from logical_contract_v1.json: {:?}",
        startup_runtime_tables
            .difference(&all_contract_tables)
            .collect::<Vec<_>>()
    );

    // Exercise live lazy request_dedupe initialization through kernel action admission as well,
    // and assert exact full-catalog equality across active + lazy tables.
    let ctx = decapod::core::action_admission::KernelCustodyContext {
        project_root: temp.path().to_path_buf(),
        store_root: data.clone(),
        agent_id: "single-datastore-audit".to_string(),
        active_session_token: None,
        task_id: None,
        now_epoch: 1_796_000_000,
    };
    let _ = decapod::core::action_admission::execute_mediated_workspace_write(
        &ctx,
        "lazy_probe.txt",
        "probe",
        "exercise lazy request_dedupe table creation",
        None,
    );
    {
        let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
        decapod::core::causal_graph::ensure_causal_graph_tables(&conn).unwrap();
    }

    let full_runtime_tables = discover_runtime_tables();
    #[cfg(feature = "legacy-bundled-plugins")]
    assert_eq!(
        full_runtime_tables, all_contract_tables,
        "full initialized SQLite catalog (active + lazy) must match logical_contract_v1.json exactly"
    );
    #[cfg(not(feature = "legacy-bundled-plugins"))]
    assert!(
        full_runtime_tables.is_subset(&all_contract_tables),
        "slim kernel SQLite tables must be a strict subset of logical_contract_v1.json: {:?}",
        full_runtime_tables
            .difference(&all_contract_tables)
            .collect::<Vec<_>>()
    );
}
