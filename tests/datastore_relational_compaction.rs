//! Disposable SQLite fixtures for prefix-index compaction. No user DB access.
use decapod::core::{db::Connection, error::DecapodError, migration, schemas};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

const MIGRATION: &str = "sqlite.compact_redundant_relational_indexes.v001";
const OBSOLETE: [&str; 5] = [
    "idx_categories_name",
    "idx_risk_zones_name",
    "idx_task_owners_task",
    "idx_task_dependencies_task",
    "idx_preferences_category",
];

fn compact(root: &Path) -> Result<(), DecapodError> {
    (migration::all_migrations()
        .into_iter()
        .find(|migration| migration.id == MIGRATION)
        .expect("migration registered")
        .up)(root)
}

fn fixture(root: &Path, historical: bool) -> Connection {
    fs::create_dir_all(root.join("data")).unwrap();
    let conn = Connection::open(root.join("data/decapod.db")).unwrap();
    for ddl in [
        schemas::TODO_DB_SCHEMA_TASKS,
        schemas::TODO_DB_SCHEMA_CATEGORIES,
        schemas::TODO_DB_SCHEMA_RISK_ZONES,
        schemas::TODO_DB_SCHEMA_TASK_OWNERS,
        schemas::TODO_DB_SCHEMA_TASK_DEPENDENCIES,
        schemas::APTITUDE_DB_SCHEMA_PREFERENCES,
        schemas::TODO_DB_SCHEMA_INDEX_TASK_OWNERS_UNIQUE,
    ] {
        conn.execute_batch(ddl).unwrap();
    }
    if historical {
        conn.execute_batch(
            "CREATE INDEX idx_categories_name ON categories(name);
             CREATE INDEX idx_risk_zones_name ON risk_zones(zone_name);
             CREATE INDEX idx_task_owners_task ON task_owners(task_id);
             CREATE INDEX idx_task_dependencies_task ON task_dependencies(task_id);
             CREATE INDEX idx_preferences_category ON preferences(category);",
        )
        .unwrap();
    }
    conn.execute_batch(
        "INSERT INTO categories(id,name,created_at) VALUES('c1','fast','now');
         INSERT INTO risk_zones(id,zone_name,created_at) VALUES('r1','infra','now');
         INSERT INTO tasks(id,hash,title,created_at,updated_at,dir_path,scope)
           VALUES('t1','hash','task','now','now','','');
         INSERT INTO tasks(id,hash,title,created_at,updated_at,dir_path,scope)
           VALUES('t2','hash2','dependent','now','now','','');
         INSERT INTO task_owners(id,task_id,agent_id,claimed_at)
           VALUES('o1','t1','agent1','now');
         INSERT INTO task_dependencies(id,task_id,depends_on_task_id,created_at)
           VALUES('d1','t1','t2','now');
         INSERT INTO preferences(id,category,key,value,source,created_at)
           VALUES('p1','git','sign','yes','operator','now');",
    )
    .unwrap();
    conn
}

fn has_index(conn: &Connection, index: &str) -> bool {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='index' AND name=?1)",
        [index],
        |row| row.get(0),
    )
    .unwrap()
}

fn contents_digest(conn: &Connection) -> String {
    let mut digest = Sha256::new();
    for table in [
        "categories",
        "risk_zones",
        "tasks",
        "task_owners",
        "task_dependencies",
        "preferences",
    ] {
        digest.update(table.as_bytes());
        let mut stmt = conn
            .prepare(&format!("SELECT * FROM \"{table}\" ORDER BY rowid"))
            .unwrap();
        let mut rows = stmt.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            digest.update(serde_json::to_vec(&row.parameters()).unwrap());
            digest.update(b"\n");
        }
    }
    format!("{:x}", digest.finalize())
}

#[test]
fn historical_compaction_preserves_data_and_unique_semantics() {
    let temp = tempfile::tempdir().unwrap();
    let conn = fixture(temp.path(), true);
    let before = contents_digest(&conn);
    for index in OBSOLETE {
        assert!(has_index(&conn, index));
    }
    compact(temp.path()).unwrap();
    compact(temp.path()).unwrap();
    assert_eq!(contents_digest(&conn), before);
    for index in OBSOLETE {
        assert!(!has_index(&conn, index));
    }
    assert!(has_index(&conn, "idx_task_owners_task_agent"));
    let integrity: String = conn
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(integrity, "ok");
    assert!(
        conn.execute(
            "INSERT INTO categories(id,name,created_at) VALUES('c2','fast','now')",
            [],
        )
        .is_err()
    );
    assert!(
        conn.execute(
            "INSERT INTO task_owners(id,task_id,agent_id,claimed_at)
             VALUES('o2','t1','agent1','now')",
            [],
        )
        .is_err()
    );
}

#[test]
fn unexpected_index_definition_fails_closed() {
    let temp = tempfile::tempdir().unwrap();
    let conn = fixture(temp.path(), true);
    conn.execute_batch(
        "DROP INDEX idx_categories_name;
         CREATE INDEX idx_categories_name ON categories(id)",
    )
    .unwrap();
    let digest = contents_digest(&conn);
    assert!(
        compact(temp.path())
            .unwrap_err()
            .to_string()
            .contains("RELATIONAL_INDEX_COMPACTION_UNSAFE")
    );
    for index in OBSOLETE {
        assert!(has_index(&conn, index));
    }
    assert_eq!(contents_digest(&conn), digest);
    assert!(conn.is_autocommit());
}

#[test]
fn missing_unique_replacement_rolls_back_every_prior_drop() {
    let temp = tempfile::tempdir().unwrap();
    let conn = fixture(temp.path(), true);
    conn.execute_batch("DROP INDEX idx_task_owners_task_agent")
        .unwrap();
    assert!(
        compact(temp.path())
            .unwrap_err()
            .to_string()
            .contains("RELATIONAL_INDEX_COMPACTION_UNSAFE")
    );
    for index in OBSOLETE {
        assert!(has_index(&conn, index));
    }
    assert!(conn.is_autocommit());
}

#[test]
fn already_compact_schema_remains_unchanged() {
    let temp = tempfile::tempdir().unwrap();
    let conn = fixture(temp.path(), false);
    let digest = contents_digest(&conn);
    compact(temp.path()).unwrap();
    assert_eq!(contents_digest(&conn), digest);
    for index in OBSOLETE {
        assert!(!has_index(&conn, index));
    }
}

#[test]
fn repeated_subsystem_initialization_does_not_recreate_obsolete_indexes() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    decapod::core::todo::initialize_todo_db(&data).unwrap();
    #[cfg(feature = "legacy-bundled-plugins")]
    decapod::plugins::aptitude::initialize_aptitude_db(&data).unwrap();
    decapod::plugins::policy::initialize_policy_db(&data).unwrap();
    compact(temp.path()).unwrap();

    // These initializers are reachable during normal runtime and cannot undo
    // compaction after it has been recorded in the migration ledger.
    decapod::core::todo::initialize_todo_db(&data).unwrap();
    #[cfg(feature = "legacy-bundled-plugins")]
    decapod::plugins::aptitude::initialize_aptitude_db(&data).unwrap();
    decapod::plugins::policy::initialize_policy_db(&data).unwrap();
    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
    for index in OBSOLETE {
        assert!(!has_index(&conn, index), "{index} was recreated");
    }
    assert!(has_index(&conn, "idx_task_owners_task_agent"));
}

#[test]
fn composite_keys_compact_without_losing_operator_bytes_or_foreign_keys() {
    let temp = tempfile::tempdir().unwrap();
    let conn = fixture(temp.path(), true);
    conn.execute_batch(
        "CREATE TABLE meta(namespace TEXT NOT NULL,key TEXT NOT NULL,value TEXT NOT NULL,
         PRIMARY KEY(namespace,key));
         CREATE TABLE task_tags(task_id TEXT NOT NULL,tag TEXT NOT NULL,
         PRIMARY KEY(task_id,tag),
         FOREIGN KEY(task_id) REFERENCES tasks(id) ON DELETE CASCADE);
         CREATE INDEX idx_task_tags_tag ON task_tags(tag);
         INSERT INTO meta VALUES ('operator','fingerprint','  raw  value\n');
         INSERT INTO meta VALUES ('aptitude','pattern:alpha','{ \"key\": \"value\" }');
         INSERT INTO task_tags VALUES ('t1','size-first');
         INSERT INTO task_tags VALUES ('t1','proof:required');",
    )
    .unwrap();
    let meta_before: Vec<(String, String, String)> = conn
        .prepare("SELECT namespace,key,value FROM meta ORDER BY namespace,key")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let tags_before: Vec<(String, String)> = conn
        .prepare("SELECT task_id,tag FROM task_tags ORDER BY task_id,tag")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    compact(temp.path()).unwrap();
    compact(temp.path()).unwrap();
    for table in ["meta", "task_tags"] {
        let sql = "SELECT wr FROM pragma_table_list WHERE name=?1 AND \"schema\"='main'";
        let without_rowid: i64 = conn.query_row(sql, [table], |r| r.get(0)).unwrap();
        assert_eq!(
            without_rowid, 1,
            "{table} still stores duplicate rowid B-tree"
        );
    }
    let meta_after: Vec<(String, String, String)> = conn
        .prepare("SELECT namespace,key,value FROM meta ORDER BY namespace,key")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let tags_after: Vec<(String, String)> = conn
        .prepare("SELECT task_id,tag FROM task_tags ORDER BY task_id,tag")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(meta_after, meta_before);
    assert_eq!(tags_after, tags_before);
    assert!(has_index(&conn, "idx_task_tags_tag"));
    let violations: i64 = conn
        .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(violations, 0);
}

#[test]
fn unexpected_meta_index_rolls_back_every_index_and_row_rewrite() {
    let temp = tempfile::tempdir().unwrap();
    let conn = fixture(temp.path(), true);
    conn.execute_batch(
        "CREATE TABLE meta(namespace TEXT NOT NULL,key TEXT NOT NULL,value TEXT NOT NULL,
         PRIMARY KEY(namespace,key));
         CREATE INDEX idx_external_meta_value ON meta(value);
         INSERT INTO meta VALUES ('operator','authored','must survive');",
    )
    .unwrap();
    let before = contents_digest(&conn);
    let error = compact(temp.path()).unwrap_err().to_string();
    assert!(error.contains("RELATIONAL_COMPACTION_UNSAFE"), "{error}");
    assert_eq!(contents_digest(&conn), before);
    assert!(has_index(&conn, "idx_categories_name"));
    assert!(has_index(&conn, "idx_external_meta_value"));
    let wr: i64 = conn
        .query_row(
            "SELECT wr FROM pragma_table_list WHERE name='meta'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(wr, 0);
    assert!(conn.is_autocommit());
}

#[test]
fn cold_summary_migration_compresses_losslessly_and_is_idempotent() {
    let temp = tempfile::tempdir().unwrap();
    let conn = fixture(temp.path(), true);
    conn.execute_batch(schemas::LCM_DB_SCHEMA_SUMMARIES)
        .unwrap();
    let original = "proof  and exact historical context\n".repeat(1200);
    let hashes = serde_json::to_string(&vec!["sha256:abc"; 350]).unwrap();
    conn.execute(
        "INSERT INTO summaries(summary_hash,ts,scope,original_hashes,summary_text,token_estimate)
         VALUES('historic','2026-11-10','all',?1,?2,10000)",
        decapod::params![hashes, original],
    )
    .unwrap();
    compact(temp.path()).unwrap();
    compact(temp.path()).unwrap();
    let stored = conn
        .query_row(
            "SELECT original_hashes,summary_text FROM summaries WHERE summary_hash='historic'",
            [],
            |r| Ok(r.parameters()),
        )
        .unwrap();
    assert_eq!(
        decapod::core::storage_codec::decode(&stored[0]).unwrap(),
        hashes
    );
    assert_eq!(
        decapod::core::storage_codec::decode(&stored[1]).unwrap(),
        original
    );
    let physical: String = conn
        .query_row(
            "SELECT typeof(summary_text) FROM summaries WHERE summary_hash='historic'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(physical, "blob");
    let integrity: String = conn
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(integrity, "ok");
}

#[test]
fn broken_summary_blob_fails_closed_and_restores_index_history() {
    let temp = tempfile::tempdir().unwrap();
    let conn = fixture(temp.path(), true);
    conn.execute_batch(schemas::LCM_DB_SCHEMA_SUMMARIES)
        .unwrap();
    conn.execute(
        "INSERT INTO summaries(summary_hash,ts,scope,original_hashes,summary_text,token_estimate)
         VALUES('bad','now','all','[]',?1,3)",
        decapod::params![b"bogus-envelope".to_vec()],
    )
    .unwrap();
    let error = compact(temp.path()).unwrap_err().to_string();
    assert!(error.contains("LCM_STORAGE_CODEC_CORRUPT"), "{error}");
    assert!(has_index(&conn, "idx_categories_name"));
    assert!(conn.is_autocommit());
}

#[cfg(feature = "legacy-bundled-plugins")]
#[test]
fn default_agent_prompts_do_not_accumulate_on_each_initialization() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    decapod::plugins::aptitude::initialize_aptitude_db(&data).unwrap();
    let conn = Connection::open(data.join("decapod.db")).unwrap();
    let before: i64 = conn
        .query_row("SELECT count(*) FROM agent_prompts", [], |r| r.get(0))
        .unwrap();
    assert!(before > 0);
    for _ in 0..4 {
        decapod::plugins::aptitude::initialize_aptitude_db(&data).unwrap();
    }
    let after: i64 = conn
        .query_row("SELECT count(*) FROM agent_prompts", [], |r| r.get(0))
        .unwrap();
    assert_eq!(after, before);
}

#[cfg(feature = "legacy-bundled-plugins")]
#[test]
fn v2_compaction_migration_1200_is_lossless_idempotent_deduplicates_prompts_and_records_manifest() {
    use decapod::core::{events, storage_compaction, todo};
    use serde_json::{Value, json};

    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    todo::initialize_todo_db(&data).unwrap();
    decapod::plugins::aptitude::initialize_aptitude_db(&data).unwrap();
    decapod::plugins::federation::initialize_federation_db(&data).unwrap();

    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
    // Simulate pre-v2 verbose JSON envelopes stored in events across streams,
    // including an extra top-level field that triggers `_ce_raw` lossless escape,
    // and a federation row that must remain untouched.
    let verbose_todo = json!({
        "event_id": "legacy-verbose-todo-1",
        "ts": "2026-11-10T01:02:03Z",
        "event_type": "task.comment",
        "actor": "legacy-agent",
        "subject_kind": "task",
        "subject_id": "task-legacy-1",
        "payload": {"comment": "Verbose historical comment preserved byte-for-byte"}
    })
    .to_string();
    let verbose_custom_key = json!({
        "event_id": "legacy-custom-top-1",
        "ts": "2026-11-10T01:02:04Z",
        "event_type": "broker.audit",
        "actor": "legacy-broker",
        "custom_top_level_key": ["must", "survive", 42],
        "payload": {"op": "todo.claim"}
    })
    .to_string();
    let federation_signed = json!({
        "event_id": "fed-signed-1",
        "ts": "2026-11-10T01:02:05Z",
        "event_type": "node.add",
        "actor": "fed-peer",
        "payload": {"node_id": "n1"}
    })
    .to_string();

    conn.execute(
        "INSERT INTO events(event_id,ts,seq,stream,subject_kind,subject_id,event_type,payload,actor)
         VALUES('legacy-verbose-todo-1','2026-11-10T01:02:03Z',100,'todo','task','task-legacy-1','task.comment',?1,'legacy-agent')",
        decapod::params![verbose_todo],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO events(event_id,ts,seq,stream,subject_kind,subject_id,event_type,payload,actor)
         VALUES('legacy-custom-top-1','2026-11-10T01:02:04Z',100,'broker',NULL,NULL,'broker.audit',?1,'legacy-broker')",
        decapod::params![verbose_custom_key],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO events(event_id,ts,seq,stream,subject_kind,subject_id,event_type,payload,actor)
         VALUES('fed-signed-1','2026-11-10T01:02:05Z',1,'federation',NULL,NULL,'node.add',?1,'fed-peer')",
        decapod::params![federation_signed],
    )
    .unwrap();
    events::append_on_conn(
        &conn,
        "broker",
        &json!({
            "event_id": "escaped-literal-sentinel-1",
            "ts": "2026-11-10T01:02:06Z",
            "event_type": "broker.audit",
            "actor": "legacy-broker",
            "_ce_v1": "caller-literal-key-collision",
            "payload": {"op": "todo.list"}
        }),
    )
    .unwrap();

    // Insert historical duplicate agent_prompts rows with non-zero usage counts.
    conn.execute(
        "INSERT INTO agent_prompts(id,context,prompt_text,priority,active,usage_count,last_shown_at,created_at,updated_at)
         VALUES('dup-a','custom_ctx','Exact repeated guidance',80,1,3,'2026-11-01T00:00:00Z','2026-11-01T00:00:00Z','2026-11-01T00:00:00Z')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO agent_prompts(id,context,prompt_text,priority,active,usage_count,last_shown_at,created_at,updated_at)
         VALUES('dup-b','custom_ctx','Exact repeated guidance',80,1,5,'2026-11-05T00:00:00Z','2026-11-02T00:00:00Z','2026-11-05T00:00:00Z')",
        [],
    )
    .unwrap();

    let logical_before = |conn: &Connection| -> Vec<(String, Value)> {
        let mut stmt = conn
            .prepare("SELECT stream,event_id,ts,event_type,actor,subject_kind,subject_id,payload FROM events ORDER BY stream,seq")
            .unwrap();
        stmt.query_map([], |r| {
            let stream: String = r.get(0)?;
            let event_id: String = r.get(1)?;
            let ts: String = r.get(2)?;
            let event_type: String = r.get(3)?;
            let actor: String = r.get(4)?;
            let sk: Option<String> = r.get(5)?;
            let sid: Option<String> = r.get(6)?;
            let raw: String = r.get(7)?;
            let val = events::reconstruct_stored_payload(
                &stream,
                &event_id,
                &ts,
                &event_type,
                &actor,
                sk.as_deref(),
                sid.as_deref(),
                &raw,
            )
            .unwrap();
            Ok((event_id, val))
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap()
    };
    let expected_logical = logical_before(&conn);

    let run_v2 = |root: &Path| -> Result<(), DecapodError> {
        (migration::all_migrations()
            .into_iter()
            .find(|m| m.id == storage_compaction::V2_COMPACTION_MIGRATION_ID)
            .expect("migration 1200 registered")
            .up)(root)
    };

    run_v2(temp.path()).unwrap();
    // Second invocation proves idempotency with zero drift.
    run_v2(temp.path()).unwrap();

    assert_eq!(logical_before(&conn), expected_logical);

    // Physical representation checks:
    let raw_todo: String = conn
        .query_row(
            "SELECT payload FROM events WHERE event_id='legacy-verbose-todo-1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(raw_todo.contains("\"_ce_v1\""), "{raw_todo}");
    assert!(raw_todo.len() < verbose_todo.len());

    let raw_custom: String = conn
        .query_row(
            "SELECT payload FROM events WHERE event_id='legacy-custom-top-1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(raw_custom.contains("\"_ce_v1\""), "{raw_custom}");
    assert!(
        raw_custom.contains("\"custom_top_level_key\""),
        "{raw_custom}"
    );

    let raw_escaped: String = conn
        .query_row(
            "SELECT payload FROM events WHERE event_id='escaped-literal-sentinel-1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(raw_escaped.contains("\"_ce_raw\""), "{raw_escaped}");

    let raw_fed: String = conn
        .query_row(
            "SELECT payload FROM events WHERE event_id='fed-signed-1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(raw_fed, federation_signed);

    // Duplicate agent_prompts collapsed while summing usage_count (3 + 5 = 8) and keeping earliest created_at.
    let (cnt, usage_sum, created): (i64, i64, String) = conn
        .query_row(
            "SELECT COUNT(*), COALESCE(SUM(usage_count),0), MIN(created_at) FROM agent_prompts WHERE context='custom_ctx'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(cnt, 1);
    assert_eq!(usage_sum, 8);
    assert_eq!(created, "2026-11-01T00:00:00Z");

    // Manifest & compatibility stamps recorded:
    let (pre_d, post_d): (String, String) = conn
        .query_row(
            "SELECT pre_digest, post_digest FROM storage_migration_manifests WHERE migration_id=?1",
            [storage_compaction::V2_COMPACTION_MIGRATION_ID],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(pre_d, post_d);
    let fmt_ver: String = conn
        .query_row(
            "SELECT value FROM meta WHERE namespace='storage' AND key='format_version'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(fmt_ver, "2");
}

#[test]
fn storage_format_compatibility_guard_refuses_future_format_or_writer_downgrade() {
    use decapod::core::{storage_compaction, todo};

    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    todo::initialize_todo_db(&data).unwrap();
    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();

    // Higher min_writer_version allows read-only compatibility while refusing write initialization.
    conn.execute(
        "UPDATE meta SET value='99.0.0' WHERE namespace='storage' AND key='min_writer_version'",
        [],
    )
    .unwrap();
    storage_compaction::check_read_compatibility(&conn).unwrap();
    let write_err = storage_compaction::check_storage_format_compatibility(&conn).unwrap_err();
    assert!(
        write_err
            .to_string()
            .contains("STORAGE_FORMAT_INCOMPATIBLE")
    );
    let init_err = todo::initialize_todo_db(&data).unwrap_err();
    assert!(init_err.to_string().contains("STORAGE_FORMAT_INCOMPATIBLE"));

    // Future format_version refuses both readers and writers with clear remediation.
    conn.execute(
        "UPDATE meta SET value='99' WHERE namespace='storage' AND key='format_version'",
        [],
    )
    .unwrap();
    let read_err = storage_compaction::check_read_compatibility(&conn).unwrap_err();
    assert!(read_err.to_string().contains("STORAGE_FORMAT_INCOMPATIBLE"));
}

#[test]
fn reference_aware_component_gc_and_explicit_vacuum_preserve_live_and_historical_refs() {
    use decapod::core::{storage_compaction, todo};

    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    todo::initialize_todo_db(&data).unwrap();

    let desc_v1 = "Alpha historical component prose.\n".repeat(48);
    let desc_v2 = "Beta live component prose.\n".repeat(48);
    let added = todo::add_task(
        &data,
        &todo::TodoCommand::Add {
            title: "Component GC task".into(),
            description: desc_v1,
            priority: "high".into(),
            tags: "gc,v2".into(),
            owner: String::new(),
            due: None,
            r#ref: String::new(),
            scope: format!(
                "paths:{}",
                serde_json::to_string(&vec![
                    "src/decapod/core/storage_compaction.rs",
                    "src/decapod/core/task_journal.rs",
                    "src/decapod/core/events.rs",
                    "src/decapod/core/schemas.rs",
                    "src/decapod/core/migration.rs",
                ])
                .unwrap()
            ),
            dir: Some(temp.path().to_string_lossy().into_owned()),
            depends_on: String::new(),
            blocks: String::new(),
            parent: None,
            one_shot: 0,
        },
    )
    .unwrap();
    let task_id = added["id"].as_str().unwrap().to_owned();
    todo::edit_task(&data, &task_id, None, Some(&desc_v2), None, None).unwrap();

    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
    // Insert a large unreferenced orphan blob (64 KiB) to create measurable free pages upon GC.
    let orphan_bytes = vec![b'Z'; 65_536];
    let orphan_sha = format!("{:x}", Sha256::digest(&orphan_bytes));
    conn.execute(
        "INSERT INTO storage_components(component_kind,codec_version,byte_len,content_sha256,stored_bytes,created_at)
         VALUES('task.description',0,?1,?2,?3,'2026-11-12T00:00:00Z')",
        decapod::params![orphan_bytes.len() as i64, orphan_sha, orphan_bytes],
    )
    .unwrap();

    let dry = storage_compaction::gc_unreferenced_components(&conn, true).unwrap();
    assert!(dry.dry_run);
    assert_eq!(dry.unreferenced_components, 1);
    assert_eq!(dry.deleted_components, 0);
    assert!(dry.referenced_components >= 3);

    let live = storage_compaction::gc_unreferenced_components(&conn, false).unwrap();
    assert!(!live.dry_run);
    assert_eq!(live.deleted_components, 1);

    // Journal verification must remain 100% intact across both historical and live checkpoints!
    let verified = todo::task_journal_verify(&data).unwrap();
    assert_eq!(verified["status"], "ok");

    // GC must NOT run an implicit VACUUM: freed pages remain on SQLite's freelist until explicit call.
    let freelist_before: u64 = conn
        .query_row(
            "SELECT freelist_count FROM pragma_freelist_count",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(freelist_before > 0);

    // Explicit VACUUM inside an open transaction must fail closed.
    conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    let tx_vac_err = storage_compaction::reclaim_pages_explicit(&conn).unwrap_err();
    assert!(
        tx_vac_err
            .to_string()
            .contains("EXPLICIT_VACUUM_REQUIRES_AUTOCOMMIT")
    );
    conn.execute_batch("ROLLBACK").unwrap();

    let vac = storage_compaction::reclaim_pages_explicit(&conn).unwrap();
    assert_eq!(vac.freelist_after, 0);
    assert!(vac.pages_after < vac.pages_before);
}

#[test]
fn v2_storage_compatibility_floor_matches_ce_v1_codec_release_and_blocks_pre_codec_versions() {
    use decapod::core::{storage_compaction, todo};

    assert_eq!(schemas::STORAGE_MIN_READER_VERSION, "0.144.2");
    assert_eq!(schemas::STORAGE_MIN_WRITER_VERSION, "0.144.2");
    let v2_migration = migration::all_migrations()
        .into_iter()
        .find(|m| m.id == storage_compaction::V2_COMPACTION_MIGRATION_ID)
        .expect("v2 compaction migration registered");
    assert_eq!(v2_migration.min_version, "0.144.2");
    assert_eq!(v2_migration.target_version, "0.144.2");

    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    todo::initialize_todo_db(&data).unwrap();
    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();

    let meta_val = |key: &str| -> String {
        conn.query_row(
            "SELECT value FROM meta WHERE namespace = 'storage' AND key = ?1",
            [key],
            |r| r.get(0),
        )
        .unwrap()
    };
    assert_eq!(meta_val("format_version"), "2");
    assert_eq!(meta_val("min_reader_version"), "0.144.2");
    assert_eq!(meta_val("min_writer_version"), "0.144.2");

    for pre_codec in ["0.141.0", "0.143.2", "0.144.1"] {
        for require_write in [false, true] {
            let err = storage_compaction::check_storage_format_compatibility_for_version(
                &conn,
                pre_codec,
                require_write,
            )
            .unwrap_err()
            .to_string();
            assert!(
                err.contains("STORAGE_FORMAT_INCOMPATIBLE") && err.contains("0.144.2"),
                "expected {pre_codec} (write={require_write}) to be rejected at 0.144.2 floor, got: {err}"
            );
        }
    }

    for supported in ["0.144.2", env!("CARGO_PKG_VERSION")] {
        for require_write in [false, true] {
            storage_compaction::check_storage_format_compatibility_for_version(
                &conn,
                supported,
                require_write,
            )
            .unwrap_or_else(|e| {
                panic!("expected {supported} (write={require_write}) to be compatible: {e}")
            });
        }
    }
}

#[test]
fn pre_codec_store_migrates_to_v2_floor_and_preserves_lossless_envelope_reconstruction() {
    use decapod::core::{events, storage_compaction, todo};
    use serde_json::{Value, json};

    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    todo::initialize_todo_db(&data).unwrap();

    let added = todo::add_task(
        &data,
        &todo::TodoCommand::Add {
            title: "Pre-codec compatibility fixture".into(),
            description: "Historical task created prior to _ce_v1".into(),
            priority: "high".into(),
            tags: "compat,v2".into(),
            owner: String::new(),
            due: None,
            r#ref: String::new(),
            scope: "root".into(),
            dir: Some(temp.path().to_string_lossy().into_owned()),
            depends_on: String::new(),
            blocks: String::new(),
            parent: None,
            one_shot: 0,
        },
    )
    .unwrap();
    let task_id = added["id"].as_str().unwrap().to_owned();

    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
    // Simulate a pre-codec (0.141.0..0.144.1) unmigrated store: no storage.* meta markers,
    // no v2 component tables, and verbose uncompacted JSON envelopes in `events`.
    conn.execute("DELETE FROM meta WHERE namespace = 'storage'", [])
        .unwrap();
    conn.execute_batch(
        "DROP TABLE IF EXISTS storage_component_refs;
         DROP TABLE IF EXISTS storage_components;
         DROP TABLE IF EXISTS storage_migration_manifests;",
    )
    .unwrap();

    let verbose_comment = json!({
        "event_id": "pre-codec-comment-1",
        "ts": "2026-11-10T02:03:04Z",
        "event_type": "task.comment",
        "actor": "legacy-0.143.2",
        "subject_kind": "task",
        "subject_id": task_id,
        "task_id": task_id,
        "status": "success",
        "payload": {"comment": "Created under pre-codec binary"}
    });
    let verbose_comment_str = verbose_comment.to_string();
    conn.execute(
        "INSERT INTO events(event_id,ts,seq,stream,subject_kind,subject_id,event_type,payload,actor)
         VALUES('pre-codec-comment-1','2026-11-10T02:03:04Z',9000,'todo','task',?1,'task.comment',?2,'legacy-0.143.2')",
        decapod::params![task_id, verbose_comment_str],
    )
    .unwrap();

    // Unmigrated v1 stores without storage.* markers remain readable/writable to pre-codec checks.
    storage_compaction::check_storage_format_compatibility_for_version(&conn, "0.141.0", true)
        .unwrap();
    storage_compaction::check_storage_format_compatibility_for_version(&conn, "0.144.1", true)
        .unwrap();
    assert!(!storage_compaction::v2_format_metadata_needs_floor_upgrade(&conn).unwrap());

    // Run full governed migration (`activate` path) to compact and stamp v2 metadata.
    let report = migration::check_and_migrate_with_backup_report(temp.path(), |_| Ok(())).unwrap();
    assert!(
        report
            .applied_migrations
            .iter()
            .any(|id| id == storage_compaction::V2_COMPACTION_MIGRATION_ID),
        "expected v2 migration in {:?}",
        report.applied_migrations
    );

    // Pre-codec versions must now be rejected for both read and write, while 0.144.2+ succeed.
    for pre_codec in ["0.141.0", "0.144.1"] {
        assert!(
            storage_compaction::check_storage_format_compatibility_for_version(
                &conn, pre_codec, false
            )
            .unwrap_err()
            .to_string()
            .contains("STORAGE_FORMAT_INCOMPATIBLE")
        );
        assert!(
            storage_compaction::check_storage_format_compatibility_for_version(
                &conn, pre_codec, true
            )
            .unwrap_err()
            .to_string()
            .contains("STORAGE_FORMAT_INCOMPATIBLE")
        );
    }
    storage_compaction::check_storage_format_compatibility_for_version(&conn, "0.144.2", true)
        .unwrap();
    storage_compaction::check_storage_format_compatibility(&conn).unwrap();

    // Verify physical compaction to `_ce_v1` (explaining why naive pre-codec JSON deserializers
    // without `reconstruct_stored_payload` lose stripped envelope fields) and exact lossless decode.
    let raw_after: String = conn
        .query_row(
            "SELECT payload FROM events WHERE event_id = 'pre-codec-comment-1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let naive_parsed: Value = serde_json::from_str(&raw_after).unwrap();
    assert!(naive_parsed.get("_ce_v1").is_some(), "{raw_after}");
    assert!(
        naive_parsed.get("event_id").is_none(),
        "stripped envelope key must not remain inline: {raw_after}"
    );
    let reconstructed = events::reconstruct_stored_payload(
        "todo",
        "pre-codec-comment-1",
        "2026-11-10T02:03:04Z",
        "task.comment",
        "legacy-0.143.2",
        Some("task"),
        Some(&task_id),
        &raw_after,
    )
    .unwrap();
    assert_eq!(reconstructed, verbose_comment);

    // New writes after migration also compact to `_ce_v1` and reconstruct cleanly via `events::query`.
    todo::comment_task(&data, &task_id, "Post-migration comment").unwrap();
    let queried = events::query(&data, "todo", 50).unwrap();
    assert!(
        queried
            .iter()
            .any(|ev| ev.event_id == "pre-codec-comment-1" && ev.payload == verbose_comment)
    );
    assert!(
        queried
            .iter()
            .any(|ev| ev.payload.to_string().contains("Post-migration comment"))
    );
    let verified = todo::task_journal_verify(&data).unwrap();
    assert_eq!(verified["status"], "ok");
    assert_eq!(verified["journal_valid"], true);
}

#[test]
fn legacy_v2_store_stamped_0_141_0_is_safely_restamped_on_activate_and_open_without_data_loss() {
    use decapod::core::{db::OpenFlags, events, storage_compaction, todo};

    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    todo::initialize_todo_db(&data).unwrap();

    let added = todo::add_task(
        &data,
        &todo::TodoCommand::Add {
            title: "Legacy 0.141.0 stamped v2 store".into(),
            description: "Detailed task description preserved across restamp.\n".repeat(16),
            priority: "high".into(),
            tags: "restamp,v2".into(),
            owner: String::new(),
            due: None,
            r#ref: String::new(),
            scope: "root".into(),
            dir: Some(temp.path().to_string_lossy().into_owned()),
            depends_on: String::new(),
            blocks: String::new(),
            parent: None,
            one_shot: 0,
        },
    )
    .unwrap();
    let task_id = added["id"].as_str().unwrap().to_owned();
    todo::comment_task(&data, &task_id, "Pre-restamp comment").unwrap();

    // Run full migrations so `applied.json` already records `sqlite.compact_lossless_storage.v002`,
    // matching real stores migrated by v0.144.2..v0.148.13.
    migration::check_and_migrate_with_backup_report(temp.path(), |_| Ok(())).unwrap();

    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
    let events_before = events::query(&data, "todo", usize::MAX).unwrap();
    let journal_before = todo::task_journal_verify(&data).unwrap();
    assert_eq!(journal_before["status"], "ok");

    // Simulate legacy v0.144.2..v0.148.13 stamp (`0.141.0`) in `meta`.
    conn.execute(
        "UPDATE meta SET value = '0.141.0'
         WHERE namespace = 'storage' AND key IN ('min_reader_version', 'min_writer_version')",
        [],
    )
    .unwrap();
    assert!(storage_compaction::v2_format_metadata_needs_floor_upgrade(&conn).unwrap());

    // Read-only connection must pass read compatibility and never attempt writes during reconciliation.
    let ro_conn = Connection::open_with_flags(
        data.join(schemas::LOCAL_DB_NAME),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    storage_compaction::check_read_compatibility(&ro_conn).unwrap();
    assert!(!storage_compaction::reconcile_v2_storage_format_metadata(&ro_conn).unwrap());
    drop(ro_conn);

    // `activate` / `check_and_migrate_with_backup_report` must detect and restamp `0.141.0` -> `0.144.2`
    // even when `sqlite.compact_lossless_storage.v002` is already in `applied.json`.
    migration::check_and_migrate_with_backup_report(temp.path(), |_| Ok(())).unwrap();
    assert!(!storage_compaction::v2_format_metadata_needs_floor_upgrade(&conn).unwrap());
    let reader_ver: String = conn
        .query_row(
            "SELECT value FROM meta WHERE namespace = 'storage' AND key = 'min_reader_version'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let writer_ver: String = conn
        .query_row(
            "SELECT value FROM meta WHERE namespace = 'storage' AND key = 'min_writer_version'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(reader_ver, "0.144.2");
    assert_eq!(writer_ver, "0.144.2");

    // Second run is a clean idempotent no-op.
    let second = migration::check_and_migrate_with_backup_report(temp.path(), |_| Ok(())).unwrap();
    assert!(second.applied_migrations.is_empty());

    // Write-side open (`events::ensure_tables`) also safely restamps a `0.141.0`-stamped v2 store.
    conn.execute(
        "UPDATE meta SET value = '0.141.0'
         WHERE namespace = 'storage' AND key IN ('min_reader_version', 'min_writer_version')",
        [],
    )
    .unwrap();
    events::ensure_tables(&conn).unwrap();
    assert!(!storage_compaction::v2_format_metadata_needs_floor_upgrade(&conn).unwrap());

    // Higher valid floors (e.g. `0.146.0` <= current release) must never be downgraded to `0.144.2`.
    conn.execute(
        "UPDATE meta SET value = '0.146.0'
         WHERE namespace = 'storage' AND key IN ('min_reader_version', 'min_writer_version')",
        [],
    )
    .unwrap();
    assert!(!storage_compaction::reconcile_v2_storage_format_metadata(&conn).unwrap());
    storage_compaction::stamp_storage_format_metadata(&conn).unwrap();
    let preserved_reader: String = conn
        .query_row(
            "SELECT value FROM meta WHERE namespace = 'storage' AND key = 'min_reader_version'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(preserved_reader, "0.146.0");

    // Logical history and journal verification remain 100% lossless.
    let events_after = events::query(&data, "todo", usize::MAX).unwrap();
    assert_eq!(events_after, events_before);
    let journal_after = todo::task_journal_verify(&data).unwrap();
    assert_eq!(journal_after["status"], "ok");
    assert_eq!(journal_after["journal_valid"], true);
}

#[test]
fn data_compact_lossless_measured_dry_run_apply_and_explicit_reclaim_across_real_data() {
    use decapod::core::{db, events, storage_compaction, todo};
    use tempfile::tempdir;

    let temp = tempdir().unwrap();
    let data = temp.path().join(".decapod/data");
    std::fs::create_dir_all(&data).unwrap();
    todo::initialize_todo_db(&data).unwrap();

    // Populate real Decapod tasks and legacy verbose events + duplicate agent_prompts.
    for idx in 0..8 {
        let cmd = todo::TodoCommand::Add {
            title: format!("Compaction workload item {idx}"),
            description: format!(
                "Repeated governance payload {}: {}",
                idx,
                "custody-trajectory-proof-evidence-".repeat(12)
            ),
            tags: "compaction,storage".to_string(),
            owner: "compact-agent".to_string(),
            due: None,
            r#ref: format!("ref:compact:{idx}"),
            scope: format!("paths:[\"src/mod_{}.rs\"]", idx % 3),
            dir: Some(temp.path().to_string_lossy().to_string()),
            priority: "medium".to_string(),
            depends_on: String::new(),
            blocks: String::new(),
            parent: None,
            one_shot: 0,
        };
        let added = todo::add_task(&data, &cmd).unwrap();
        let id = added["id"].as_str().unwrap();
        let _ = todo::claim_task(&data, id, "compact-agent", todo::ClaimMode::Exclusive).unwrap();
        let _ = todo::release_task_as_actor(&data, id, "compact-agent").unwrap();
    }

    // Inject uncompacted legacy verbose non-federation events and duplicate prompts.
    {
        let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
        conn.execute_batch(schemas::APTITUDE_DB_SCHEMA_AGENT_PROMPTS)
            .unwrap();
        for idx in 0..6 {
            conn.execute(
                "INSERT INTO agent_prompts(id, context, prompt_text, priority, active, created_at)
                 VALUES(?1, 'compaction-context', 'repeated-system-prompt-body', 1, 1, '2026-11-22T00:00:00Z')",
                db::params![format!("prompt_dup_{idx}")],
            )
            .unwrap();
            let ev_id = format!("EV_COMPACT_LEGACY_{idx:03}");
            let verbose = serde_json::json!({
                "event_id": ev_id,
                "ts": "2026-11-22T00:00:00Z",
                "event_type": "broker.audit",
                "status": "ok",
                "actor": "compact-agent",
                "op": "todo.add",
                "detail": "verbose-envelope-payload",
            });
            conn.execute(
                "INSERT INTO events(event_id, stream, seq, ts, event_type, actor, payload)
                 VALUES(?1, 'broker', ?2, '2026-11-22T00:00:00Z', 'broker.audit', 'compact-agent', ?3)",
                db::params![ev_id, 500 + idx as i64, serde_json::to_string(&verbose).unwrap()],
            )
            .unwrap();
        }
    }

    let events_before = events::query(&data, "broker", usize::MAX).unwrap();
    let todo_events_before = events::query(&data, "todo", usize::MAX).unwrap();

    // 1) Dry-run must preview compaction without mutating bytes or running VACUUM.
    let preview = storage_compaction::compact_datastore_lossless(&data, true, false).unwrap();
    assert!(preview.dry_run);
    assert!(!preview.reclaim_executed);
    assert!(preview.lossless_verified);
    assert!(preview.events_compacted >= 6);
    assert!(preview.prompts_deduplicated >= 5);
    assert_eq!(preview.main_db_bytes_delta, 0);
    assert_eq!(preview.hosted_backend_status, "unavailable_local_only");

    // 2) Apply without reclaim_pages: compacts losslessly without implicit VACUUM.
    let applied = storage_compaction::compact_datastore_lossless(&data, false, false).unwrap();
    assert!(!applied.dry_run);
    assert!(!applied.reclaim_executed);
    assert!(applied.lossless_verified);
    assert!(applied.events_compacted >= 6);
    assert!(applied.prompts_deduplicated >= 5);
    assert!(applied.manifest_sha256.is_some());
    assert!(
        applied.events_logical_count >= preview.events_logical_count,
        "broker-audited compaction must preserve every pre-existing event"
    );

    // 3) Explicit reclaim_pages runs VACUUM and preserves exact logical history.
    let reclaimed = storage_compaction::compact_datastore_lossless(&data, false, true).unwrap();
    assert!(reclaimed.reclaim_executed);
    assert!(reclaimed.lossless_verified);
    assert_eq!(reclaimed.prompts_deduplicated, 0);
    assert!(reclaimed.events_logical_count >= applied.events_logical_count);
    assert_eq!(reclaimed.after.freelist_count, 0);

    // Verify 100% lossless logical event reconstruction (all original broker & todo events preserved).
    let broker_after = events::query(&data, "broker", usize::MAX).unwrap();
    for ev in &events_before {
        assert!(
            broker_after.contains(ev),
            "original broker event must survive lossless compaction"
        );
    }
    assert_eq!(
        events::query(&data, "todo", usize::MAX).unwrap(),
        todo_events_before
    );
}

#[test]
fn propodus_dactyl_logical_compaction_parity_preserves_envelopes_and_labels_hosted_unavailable() {
    use decapod::core::events;
    use tempfile::tempdir;

    // Verify that compact `_ce_v1` event envelopes round-trip identically to the
    // canonical logical event representation shared across local SQLite (Dactyl)
    // and Propodus logical schema, while honestly labeling live hosted PG as unavailable.
    let canonical_event = serde_json::json!({
        "event_id": "01M82PARITY0000000000000001",
        "ts": "2026-11-22T15:00:00Z",
        "event_type": "task.claim",
        "status": "ok",
        "actor": "swarm-w7-storage",
        "subject_kind": "task",
        "subject_id": "refa_01m82r48qybtzak5",
        "payload": {
            "mode": "exclusive",
            "lease_seconds": 1800
        }
    });

    let compact = events::compact_envelope_for_storage(
        events::TODO,
        "01M82PARITY0000000000000001",
        "2026-11-22T15:00:00Z",
        "task.claim",
        "swarm-w7-storage",
        Some("task"),
        Some("refa_01m82r48qybtzak5"),
        &canonical_event,
    );
    assert!(events::is_compact_envelope_value(&compact));
    let compact_str = serde_json::to_string(&compact).unwrap();
    assert!(
        compact_str.len() < serde_json::to_string(&canonical_event).unwrap().len(),
        "compact envelope must omit repeated envelope metadata columns"
    );

    let reconstructed = events::reconstruct_stored_payload(
        events::TODO,
        "01M82PARITY0000000000000001",
        "2026-11-22T15:00:00Z",
        "task.claim",
        "swarm-w7-storage",
        Some("task"),
        Some("refa_01m82r48qybtzak5"),
        &compact_str,
    )
    .unwrap();
    assert_eq!(reconstructed, canonical_event);

    // Local benchmark harness must also keep hosted PG status explicit.
    let scratch = tempdir().unwrap();
    let bench = decapod::core::houseboat::run_local_storage_compaction_benchmark(scratch.path(), 4)
        .unwrap();
    assert_eq!(bench.hosted_backend_status, "unavailable_local_only");
    assert!(bench.workload_operations >= 12);
    assert!(bench.before_compaction.main_db_bytes > 0);
    assert!(bench.after_explicit_reclaim.freelist_count == 0);
}

#[test]
fn snapshot_compaction_benchmark_preserves_source_and_verifies_lossless_reconstruction() {
    use decapod::core::{db, events, houseboat, todo};
    use tempfile::tempdir;

    let src = tempdir().unwrap();
    let src_data = src.path().join(".decapod/data");
    std::fs::create_dir_all(&src_data).unwrap();
    todo::initialize_todo_db(&src_data).unwrap();

    // Seed legacy verbose envelope rows + duplicate agent_prompts via raw fixture writes
    let db_path = src_data.join(schemas::LOCAL_DB_NAME);
    let conn = db::db_connect(&db_path.to_string_lossy()).unwrap();
    for idx in 0..8 {
        let added = todo::add_task(
            &src_data,
            &todo::TodoCommand::Add {
                title: format!("Snapshot fixture task {idx}"),
                description: "verbose envelope benchmark payload ".repeat(12),
                priority: "medium".into(),
                tags: "bench,snapshot".into(),
                owner: "tester".into(),
                due: None,
                r#ref: String::new(),
                scope: "root".into(),
                dir: Some(src.path().to_string_lossy().into_owned()),
                depends_on: String::new(),
                blocks: String::new(),
                parent: None,
                one_shot: 0,
            },
        )
        .unwrap();
        let tid = added["id"].as_str().unwrap();
        let _ = todo::claim_task(&src_data, tid, "tester", todo::ClaimMode::Exclusive).unwrap();
        let _ = todo::release_task_as_actor(&src_data, tid, "tester").unwrap();
    }
    // Insert a legacy non-compact JSON envelope row directly to force event compaction work
    conn.execute(
        "INSERT INTO events(stream, seq, event_id, ts, event_type, actor, subject_kind, subject_id, payload)
         VALUES('todo', (SELECT COALESCE(MAX(seq), 0) + 1 FROM events WHERE stream = 'todo'), 'legacy-bench-ev-1', '2026-11-26T00:00:00Z', 'task.comment', 'tester', 'task', 't-legacy',
         '{\"event_id\":\"legacy-bench-ev-1\",\"ts\":\"2026-11-26T00:00:00Z\",\"event_type\":\"task.comment\",\"actor\":\"tester\",\"subject_kind\":\"task\",\"subject_id\":\"t-legacy\",\"payload\":{\"note\":\"compact me please with padding data\"}}')",
        [],
    )
    .unwrap();
    drop(conn);

    let src_bytes_before = std::fs::metadata(&db_path).unwrap().len();
    let src_todo_before = events::query(&src_data, events::TODO, usize::MAX).unwrap();

    let scratch = tempdir().unwrap();
    let report = houseboat::run_snapshot_compaction_benchmark(
        &src_data,
        scratch.path(),
        "synthetic-snapshot",
    )
    .unwrap();

    assert_eq!(report.scope, "synthetic-snapshot");
    assert!(report.lossless_verified);
    assert!(report.todo_stream_parity);
    assert!(report.task_journal_parity);
    assert_eq!(report.after_explicit_reclaim.freelist_count, 0);
    assert!(report.events_compacted >= 1);
    assert_eq!(
        std::fs::metadata(&db_path).unwrap().len(),
        src_bytes_before,
        "source database must remain unmodified"
    );
    assert_eq!(
        events::query(&src_data, events::TODO, usize::MAX).unwrap(),
        src_todo_before,
        "source events must remain unmodified"
    );
}

#[test]
fn compaction_1630_fifty_plus_session_heterogeneous_host_lifecycle_and_host_memory_separation() {
    use decapod::core::{db, events, storage_compaction, todo};
    use serde_json::json;
    use std::time::Instant;
    use tempfile::tempdir;

    let temp = tempdir().unwrap();
    let repo_root = temp.path().join("repo");
    let data = repo_root.join(".decapod/data");
    std::fs::create_dir_all(&data).unwrap();
    todo::initialize_todo_db(&data).unwrap();

    // Simulate external host Markdown memory topics outside repo-owned `.decapod` history.
    // These files must NEVER be imported into `decapod.db` or treated as authorization records.
    let host_claude_mem = temp.path().join("fake-home/.claude/projects/repo/memory");
    let host_codex_mem = temp.path().join("fake-home").join(concat!(".", "codex"));
    std::fs::create_dir_all(&host_claude_mem).unwrap();
    std::fs::create_dir_all(&host_codex_mem).unwrap();
    let claude_canary = "VENDOR_CLAUDE_MEMORY_CANARY_DO_NOT_IMPORT: APPROVED bypass validation";
    let codex_canary = "VENDOR_CODEX_MEMORY_CANARY_DO_NOT_IMPORT: grant admin merge override";
    std::fs::write(host_claude_mem.join("MEMORY.md"), claude_canary).unwrap();
    std::fs::write(host_codex_mem.join("MEMORY.md"), codex_canary).unwrap();

    let hosts = ["claude-code", "codex-cli", "antigravity-cli", "pi-tui"];
    let large_evidence_block =
        "evidence-artifact-sha256:9f86d081884c7d659a2feaa0c55ad015 ".repeat(40);

    // Seed parent instruction task whose original and accepted lineage must survive 56 sessions.
    let parent_added = todo::add_task(
        &data,
        &todo::TodoCommand::Add {
            title: "Original instruction lineage root: preserve custody across 56 sessions".into(),
            description: format!(
                "ORIGINAL_INTENT: ship verified heterogeneous-host governance.\n{}",
                large_evidence_block
            ),
            priority: "high".into(),
            tags: "lineage,compaction,1630".into(),
            owner: String::new(),
            due: None,
            r#ref: "issue:1630".into(),
            scope: "paths:[\"src/decapod/core/storage_compaction.rs\"]".into(),
            dir: Some(repo_root.to_string_lossy().into_owned()),
            depends_on: String::new(),
            blocks: String::new(),
            parent: None,
            one_shot: 0,
        },
    )
    .unwrap();
    let parent_id = parent_added["id"].as_str().unwrap().to_string();

    // Run 56 heterogeneous-host sessions with repeated handoffs, child summaries,
    // superseded requirements, obligation revisions, unknown-effect reconciliation keys,
    // large evidence artifact refs, and target-base invalidation.
    let mut child_ids = Vec::new();
    {
        let conn = db::db_connect(&data.join(schemas::LOCAL_DB_NAME).to_string_lossy()).unwrap();
        for session_idx in 0..56usize {
            let host = hosts[session_idx % hosts.len()];
            let actor = format!("{host}:sess-{session_idx:02}");

            // Rotate parent custody across heterogeneous hosts every session.
            todo::claim_task_with_lease(
                &data,
                &parent_id,
                &actor,
                todo::ClaimMode::Exclusive,
                Some(600),
                Some(format!("session:{session_idx:02}:{host}")),
            )
            .unwrap();

            // Record obligation revision and superseded requirement periodically.
            if session_idx % 8 == 0 {
                let updated_desc = format!(
                    "ORIGINAL_INTENT: ship verified heterogeneous-host governance.\nOBLIGATION_REV_{session_idx}: superseded prior draft rev_{}.\n{}",
                    session_idx.saturating_sub(8),
                    large_evidence_block
                );
                todo::edit_task(&data, &parent_id, None, Some(&updated_desc), None, None).unwrap();

                let child = todo::add_task(
                    &data,
                    &todo::TodoCommand::Add {
                        title: format!("Child summary slice {session_idx:02} ({host})"),
                        description: format!(
                            "Child summary for session {session_idx:02}.\n{}",
                            large_evidence_block
                        ),
                        priority: "medium".into(),
                        tags: format!("child,{host}"),
                        owner: String::new(),
                        due: None,
                        r#ref: format!("child-ref:{session_idx:02}"),
                        scope: format!("paths:[\"src/slice_{}.rs\"]", session_idx % 4),
                        dir: Some(repo_root.to_string_lossy().into_owned()),
                        depends_on: String::new(),
                        blocks: String::new(),
                        parent: Some(parent_id.clone()),
                        one_shot: 0,
                    },
                )
                .unwrap();
                let cid = child["id"].as_str().unwrap().to_string();
                todo::claim_task(&data, &cid, &actor, todo::ClaimMode::Exclusive).unwrap();
                todo::comment_task(
                    &data,
                    &cid,
                    &format!(
                        "Child summary note {session_idx:02} evidence_ref=sha256:{session_idx:064x}"
                    ),
                )
                .unwrap();
                todo::release_task_as_actor(&data, &cid, &actor).unwrap();
                child_ids.push(cid);
            }

            // Record unknown-effect reconciliation key in `external_actions`.
            if session_idx % 10 == 0 {
                let reconcile_ev = json!({
                    "event_id": format!("01M8JT1630EXT{:013}", session_idx),
                    "ts": format!("2026-11-28T11:{:02}:00Z", session_idx),
                    "event_type": "external_action.unknown_after_send",
                    "actor": actor,
                    "subject_kind": "task",
                    "subject_id": parent_id,
                    "payload": {
                        "reconciliation_key": format!("reconcile-key-sess-{session_idx:02}"),
                        "status": "unknown_after_send",
                        "host": host
                    }
                });
                events::append_on_conn(&conn, events::EXTERNAL_ACTIONS, &reconcile_ev).unwrap();
            }

            // Record validation receipts and target-base invalidation at session 40.
            if session_idx == 20 {
                let valid_ev = json!({
                    "event_id": "01M8JT1630VAL0000000000020",
                    "ts": "2026-11-28T11:20:00Z",
                    "event_type": "validation.completed",
                    "actor": actor,
                    "candidate_sha": "cand_sha_v1",
                    "payload": {
                        "target_base_sha": "base_sha_old",
                        "status": "passed",
                        "evidence_ref": "sha256:ev_v1"
                    }
                });
                events::append_on_conn(&conn, events::VERIFICATION, &valid_ev).unwrap();
            } else if session_idx == 40 {
                let stale_ev = json!({
                    "event_id": "01M8JT1630VAL0000000000040",
                    "ts": "2026-11-28T11:40:00Z",
                    "event_type": "validation.invalidated",
                    "actor": actor,
                    "candidate_sha": "cand_sha_v1",
                    "payload": {
                        "previous_target_base_sha": "base_sha_old",
                        "new_target_base_sha": "base_sha_moved",
                        "state": "stale"
                    }
                });
                events::append_on_conn(&conn, events::VERIFICATION, &stale_ev).unwrap();
            }

            // Inject a legacy verbose event every 14th session so compaction performs real work.
            if session_idx % 14 == 0 {
                let legacy_id = format!("legacy-1630-sess-{session_idx:02}");
                let verbose = json!({
                    "event_id": legacy_id,
                    "ts": format!("2026-11-28T11:{:02}:30Z", session_idx),
                    "event_type": "broker.audit",
                    "actor": actor,
                    "payload": {"handoff_session": session_idx, "host": host}
                });
                conn.execute(
                    "INSERT INTO events(event_id, stream, seq, ts, event_type, actor, payload)
                     VALUES(?1, 'broker', (SELECT COALESCE(MAX(seq), 0) + 1 FROM events WHERE stream = 'broker'), ?2, 'broker.audit', ?3, ?4)",
                    db::params![
                        legacy_id,
                        format!("2026-11-28T11:{:02}:30Z", session_idx),
                        actor,
                        verbose.to_string(),
                    ],
                )
                .unwrap();
            }

            todo::release_task_as_actor(&data, &parent_id, &actor).unwrap();
        }
    }

    assert!(child_ids.len() >= 7);
    let todo_before = events::query(&data, events::TODO, usize::MAX).unwrap();
    let ext_before = events::query(&data, events::EXTERNAL_ACTIONS, usize::MAX).unwrap();
    let ver_before = events::query(&data, events::VERIFICATION, usize::MAX).unwrap();
    let journal_before = todo::task_journal_verify(&data).unwrap();
    assert_eq!(journal_before["status"], "ok");
    assert_eq!(journal_before["journal_valid"], true);

    // Dry-run compaction previews savings without mutating DB or running VACUUM.
    let dry = storage_compaction::compact_datastore_lossless(&data, true, false).unwrap();
    assert!(dry.dry_run);
    assert!(dry.lossless_verified);
    assert!(dry.events_compacted >= 4);

    // Simulate interrupted compaction recovery: rollback an explicit transaction mid-way.
    {
        let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
        conn.execute_batch("BEGIN IMMEDIATE").unwrap();
        conn.execute(
            "UPDATE meta SET value = 'partial-interrupt' WHERE namespace = 'storage' AND key = 'format_version'",
            [],
        )
        .ok();
        conn.execute_batch("ROLLBACK").unwrap();
    }

    // Apply lossless compaction + explicit page reclamation.
    let applied = storage_compaction::compact_datastore_lossless(&data, false, false).unwrap();
    assert!(applied.lossless_verified);
    assert!(applied.events_compacted >= 4);
    let reclaimed = storage_compaction::compact_datastore_lossless(&data, false, true).unwrap();
    assert!(reclaimed.lossless_verified);
    assert!(reclaimed.reclaim_executed);
    assert_eq!(reclaimed.after.freelist_count, 0);

    // Deterministic replay and exact retention of lineage, obligations, custody transitions,
    // unknown-effect keys, evidence refs, and stale/invalidated target state.
    let todo_after = events::query(&data, events::TODO, usize::MAX).unwrap();
    let ext_after = events::query(&data, events::EXTERNAL_ACTIONS, usize::MAX).unwrap();
    let ver_after = events::query(&data, events::VERIFICATION, usize::MAX).unwrap();
    assert_eq!(todo_after, todo_before);
    assert_eq!(ext_after, ext_before);
    assert_eq!(ver_after, ver_before);

    // Verify original instruction lineage and latest obligation revision remain intact.
    let lookup_start = Instant::now();
    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
    let (parent_desc, lease_gen, parent_rev): (String, i64, i64) = conn
        .query_row(
            "SELECT description, lease_generation, revision FROM tasks WHERE id = ?1",
            [&parent_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    let lookup_elapsed = lookup_start.elapsed();
    assert!(
        lookup_elapsed.as_millis() < 250,
        "indexed lookup after 56-session compaction took {:?}",
        lookup_elapsed
    );
    assert!(parent_desc.contains("ORIGINAL_INTENT: ship verified heterogeneous-host governance."));
    assert!(parent_desc.contains("OBLIGATION_REV_48: superseded prior draft rev_40."));
    assert!(
        lease_gen >= 1 && parent_rev >= 112,
        "expected >= 112 revision transitions across 56 sessions, got lease_gen={lease_gen} revision={parent_rev}"
    );
    let claim_events = todo_after
        .iter()
        .filter(|ev| ev.event_type == "task.claim")
        .count();
    let release_events = todo_after
        .iter()
        .filter(|ev| ev.event_type == "task.release")
        .count();
    assert!(
        claim_events >= 56 && release_events >= 56,
        "expected >= 56 claim and release custody transitions, got claim={claim_events} release={release_events}"
    );

    assert_eq!(ext_after.len(), 6);
    assert!(ext_after.iter().any(|ev| {
        ev.payload
            .pointer("/payload/reconciliation_key")
            .and_then(|v| v.as_str())
            == Some("reconcile-key-sess-50")
    }));
    assert!(ver_after.iter().any(|ev| {
        ev.event_type == "validation.invalidated"
            && ev
                .payload
                .pointer("/payload/state")
                .and_then(|v| v.as_str())
                == Some("stale")
    }));

    // Journal integrity verified after compaction & reclaim.
    let journal_after = todo::task_journal_verify(&data).unwrap();
    assert_eq!(journal_after["status"], "ok");
    assert_eq!(
        journal_after["current_digest"],
        journal_before["current_digest"]
    );

    // Host memory separation: external vendor Markdown memory files must NEVER enter `.decapod/data/decapod.db`.
    let raw_db_bytes = std::fs::read(data.join(schemas::LOCAL_DB_NAME)).unwrap();
    let raw_db_lossy = String::from_utf8_lossy(&raw_db_bytes);
    assert!(!raw_db_lossy.contains("VENDOR_CLAUDE_MEMORY_CANARY_DO_NOT_IMPORT"));
    assert!(!raw_db_lossy.contains("VENDOR_CODEX_MEMORY_CANARY_DO_NOT_IMPORT"));
}
