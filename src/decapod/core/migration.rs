//! Version detection and automatic migration system.
//!
//! This module handles detecting Decapod version changes and running
//! necessary migrations for schema updates, data transformations, etc.

use crate::core::db;
use crate::core::db::{Connection, OptionalExtension, params};
use crate::core::error;
use crate::core::events;
use crate::core::schemas;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

/// Current Decapod version from Cargo.toml
pub const DECAPOD_VERSION: &str = env!("CARGO_PKG_VERSION");
const GENERATED_VERSION_COUNTER: &str = "managed/version_counter.json";
const GENERATED_APPLIED_MIGRATIONS: &str = "managed/migrations/applied.json";
const GENERATED_MIGRATION_CATALOG: &str = "managed/migrations/catalog.json";

const LEGACY_LOCAL_DATABASES: &[&str] = &[
    schemas::GOVERNANCE_DB_NAME,
    schemas::MEMORY_DB_NAME,
    schemas::AUTOMATION_DB_NAME,
    schemas::TODO_DB_NAME,
    schemas::LCM_DB_NAME,
    schemas::KNOWLEDGE_DB_NAME,
    schemas::FEDERATION_DB_NAME,
    schemas::DECIDE_DB_NAME,
    schemas::APTITUDE_DB_NAME,
    schemas::CRON_DB_NAME,
    schemas::REFLEX_DB_NAME,
    schemas::HEALTH_DB_NAME,
    schemas::POLICY_DB_NAME,
    schemas::FEEDBACK_DB_NAME,
    schemas::ARCHIVE_DB_NAME,
    "broker_dedupe.db",
    "broker.dedupe.db",
];

/// Migration definition
pub struct Migration {
    /// Stable migration identifier for durable applied-ledger tracking.
    pub id: &'static str,
    /// Deterministic sequence index used for stable ordering over long migration histories.
    pub sequence: u32,
    /// Logical migration scope (todo/governance/memory/automation/global).
    pub scope: &'static str,
    /// Migration implementation kind (rust/sql/replay).
    pub kind: &'static str,
    /// Optional script path when migration is script-backed.
    pub script_path: Option<&'static str>,
    /// Minimum decapod version where this migration is valid to run.
    pub min_version: &'static str,
    /// Version this migration targets (e.g., "0.1.6")
    pub target_version: &'static str,
    /// Human-readable description
    pub description: &'static str,
    /// Migration function
    pub up: fn(&Path) -> Result<(), error::DecapodError>,
}

/// All migrations in chronological order
pub fn all_migrations() -> Vec<Migration> {
    vec![
        // Reconstruct event log from legacy databases
        Migration {
            id: "todo.events.reconstruct.v001",
            sequence: 100,
            scope: "todo",
            kind: "rust",
            script_path: None,
            min_version: "0.1.7",
            target_version: "0.1.7",
            description: "Reconstruct todo event log from database state",
            up: migrate_reconstruct_todo_events,
        },
        Migration {
            id: "db.consolidate.core_bins.v001",
            sequence: 200,
            scope: "global",
            kind: "rust",
            script_path: None,
            min_version: "0.27.0",
            target_version: "0.27.0",
            description: "Consolidate fragmented databases into core bins",
            up: migrate_consolidate_databases,
        },
        Migration {
            id: "todo.ids.typed.v015",
            sequence: 300,
            scope: "todo",
            kind: "sql",
            script_path: Some("src/decapod/core/sql/todo_task_id_v15_migration.sql"),
            min_version: "0.41.1",
            target_version: "0.41.1",
            description: "Migrate legacy todo IDs to typed <type4>_<16> format",
            up: migrate_todo_ids_to_typed_format,
        },
        Migration {
            id: "todo.one_shot.column.v001",
            sequence: 400,
            scope: "todo",
            kind: "sql",
            script_path: Some("src/decapod/core/sql/todo_one_shot_column_migration.sql"),
            min_version: "0.42.0",
            target_version: "0.42.0",
            description: "Add one_shot column to tasks table for 1-shot task tracking",
            up: migrate_todo_one_shot_column,
        },
        Migration {
            id: "db.consolidate.single_datastore.v001",
            sequence: 500,
            scope: "global",
            kind: "rust",
            script_path: None,
            min_version: "0.89.1",
            target_version: "0.89.1",
            description: "Consolidate every local SQLite store into decapod.db",
            up: migrate_consolidate_single_datastore,
        },
        Migration {
            id: "db.consolidate.schema_fold.v001",
            sequence: 600,
            scope: "global",
            kind: "rust",
            script_path: None,
            min_version: "0.94.0",
            target_version: "0.94.0",
            description: "Fold events, agents, node_edges, task_tags, patterns→meta; drop empty tables (#1126–#1131)",
            up: migrate_schema_fold_v001,
        },
        Migration {
            id: "federation.events.unwrap_legacy_payload.v001",
            sequence: 700,
            scope: "federation",
            kind: "rust",
            script_path: None,
            min_version: "0.95.0",
            target_version: "0.95.4",
            description: "Unwrap double-wrapped legacy federation event payloads so rebuild preserves node_type/title/edges (#1178)",
            up: migrate_unwrap_legacy_federation_payloads,
        },
        Migration {
            id: "events.retire_legacy_jsonl.v001",
            sequence: 800,
            scope: "global",
            kind: "rust",
            script_path: None,
            min_version: "0.95.0",
            target_version: "0.95.4",
            description: "One-shot import of residual .decapod/data/*.jsonl event logs into decapod.db, then retire files (#1180)",
            up: migrate_retire_legacy_jsonl,
        },
        Migration {
            id: "assurance.attestations.to_events.v001",
            sequence: 900,
            scope: "global",
            kind: "rust",
            script_path: None,
            min_version: "0.95.0",
            target_version: "0.95.4",
            description: "Move assurance_attestations.jsonl into events stream=assurance and retire the file (#1180)",
            up: migrate_assurance_jsonl_to_events,
        },
        Migration {
            id: "events.compact_sequence_index.v002",
            sequence: 1000,
            scope: "global",
            kind: "rust",
            script_path: None,
            min_version: "0.133.1",
            target_version: "0.133.1",
            description: "Remove the redundant event sequence index after proving its unique replacement",
            up: migrate_compact_event_sequence_index,
        },
        Migration {
            id: "sqlite.compact_redundant_relational_indexes.v001",
            sequence: 1100,
            scope: "global",
            kind: "rust",
            script_path: None,
            min_version: "0.136.3",
            target_version: "0.136.3",
            description: "Compact redundant indexes, composite-key btrees, and cold LCM text",
            up: migrate_compact_redundant_relational_indexes,
        },
        Migration {
            id: crate::core::storage_compaction::V2_COMPACTION_MIGRATION_ID,
            sequence: 1200,
            scope: "global",
            kind: "rust",
            script_path: None,
            min_version: schemas::STORAGE_MIN_WRITER_VERSION,
            target_version: schemas::STORAGE_MIN_WRITER_VERSION,
            description: "Compact historical event envelopes, deduplicate agent prompts, initialize externalized component tables, and stamp v2 storage format compatibility (#1630, #1739)",
            up: migrate_compact_lossless_storage_v002,
        },
        Migration {
            id: "todo.commitment_lineage.recover.v001",
            sequence: 1300,
            scope: "todo",
            kind: "rust",
            script_path: None,
            min_version: "0.171.2",
            target_version: "0.171.2",
            description: "Reconstruct missing task commitments from the canonical task creation events (#2081)",
            up: migrate_task_commitment_lineage,
        },
        Migration {
            id: "health.proof_events.claim_index.v001",
            sequence: 1400,
            scope: "governance",
            kind: "rust",
            script_path: None,
            min_version: "0.183.0",
            target_version: "0.183.0",
            description: "Index proof evidence by claim for canonical health reads (#2195)",
            up: migrate_proof_event_claim_index,
        },
    ]
}

fn migrate_proof_event_claim_index(root: &Path) -> Result<(), error::DecapodError> {
    let path = root.join("data").join(schemas::LOCAL_DB_NAME);
    if !path.exists() {
        return Ok(());
    }
    let conn = db::db_connect(&path.to_string_lossy())?;
    if !conn.has_table("proof_events")? {
        return Ok(());
    }
    let transaction = conn.transaction()?;
    transaction.execute(schemas::HEALTH_DB_SCHEMA_INDEX_PROOF_CLAIM, [])?;
    let valid: bool = transaction.query_row(
        r#"SELECT EXISTS(
            SELECT 1 FROM pragma_index_list('proof_events') AS i
            WHERE i.name='idx_proof_events_claim_id' AND i."unique"=0 AND i.partial=0
            AND (SELECT COUNT(*) FROM pragma_index_xinfo(i.name) WHERE key=1)=1
            AND EXISTS(SELECT 1 FROM pragma_index_xinfo(i.name)
                       WHERE key=1 AND name='claim_id' AND coll='BINARY' AND desc=0)
        )"#,
        [],
        |row| row.get(0),
    )?;
    if !valid {
        return Err(error::DecapodError::ValidationError(
            "HEALTH_PROOF_INDEX_INVALID: expected a nonunique proof_events(claim_id) index".into(),
        ));
    }
    transaction.commit()?;
    Ok(())
}

/// Older versions could commit a task and its creation event before the
/// separate commitment write failed. Only a successful canonical task.add
/// supplies enough authority to reconstruct the missing system-derived fact.
fn migrate_task_commitment_lineage(root: &Path) -> Result<(), error::DecapodError> {
    let data = root.join("data");
    let path = data.join(schemas::LOCAL_DB_NAME);
    if !path.exists() {
        return Ok(());
    }
    let conn = db::db_connect(&path.to_string_lossy())?;
    conn.execute_batch("BEGIN IMMEDIATE")?;
    let result = repair_task_commitment_lineage_on_conn(&conn, &data);
    match result {
        Ok(()) => {
            conn.execute_batch("COMMIT")?;
            Ok(())
        }
        Err(error) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(error)
        }
    }
}

fn repair_task_commitment_lineage_on_conn(
    conn: &Connection,
    data: &Path,
) -> Result<(), error::DecapodError> {
    if !conn.has_table("events")? || !conn.has_table("tasks")? {
        return Ok(());
    }

    use crate::core::store::{Store, StoreKind};
    use crate::plugins::federation;

    const MAX_REPAIRS: usize = 4096;
    let store = Store {
        kind: StoreKind::Repo,
        root: data.to_path_buf(),
    };
    federation::ensure_federation_schema_on_conn(conn)?;
    let candidates = {
        let mut stmt = conn.prepare(
            "WITH commitments AS MATERIALIZED (
                 SELECT json_extract(source.metadata,'$.source') AS reference
                 FROM node_edges source JOIN nodes n ON n.id=source.source_id
                 WHERE source.edge_type='source' AND n.node_type='commitment'
             )
             SELECT e.subject_id, e.event_id
             FROM events e JOIN tasks t ON t.id=e.subject_id
             LEFT JOIN commitments c ON c.reference='event:' || e.subject_id
             WHERE e.stream='todo' AND e.event_type='task.add' AND e.subject_kind='task'
               AND json_extract(e.payload,'$.payload.intent_ref') GLOB 'intent:*'
               AND c.reference IS NULL
             ORDER BY e.seq LIMIT ?1",
        )?;
        let rows = stmt.query_map([(MAX_REPAIRS + 1) as i64], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    let invalid = |message: &str| {
        error::DecapodError::ValidationError(format!("TASK_COMMITMENT_RECOVERY: {message}"))
    };
    if candidates.len() > MAX_REPAIRS {
        return Err(invalid(
            "too many incomplete commitments for a bounded migration",
        ));
    }
    let mut seen = HashSet::new();
    let mut projection_gaps = 0;
    for (task_id, event_id) in candidates {
        if !seen.insert(task_id.clone()) {
            return Err(invalid("multiple canonical creation events for one task"));
        }
        let has_federation_event: bool = conn.query_row(
            "SELECT EXISTS(
                 SELECT 1 FROM events e, json_each(e.payload,'$.sources') source
                 WHERE e.stream='federation' AND e.event_type='node.create'
                   AND json_extract(e.payload,'$.node_type')='commitment'
                   AND source.type='text' AND source.value=?1
             )",
            [format!("event:{task_id}")],
            |row| row.get(0),
        )?;
        if has_federation_event {
            projection_gaps += 1;
            continue;
        }
        let event =
            events::query_subject_event_on_conn(conn, events::TODO, "task", &task_id, &event_id)?
                .ok_or_else(|| invalid("canonical creation event unavailable"))?;
        if event.payload["task_id"].as_str() != Some(task_id.as_str())
            || event.payload["status"].as_str() != Some("success")
        {
            return Err(invalid(
                "canonical creation envelope does not match a successful task",
            ));
        }
        let payload = &event.payload["payload"];
        let field = |name: &str| {
            payload[name]
                .as_str()
                .ok_or_else(|| invalid("canonical creation event lacks a required field"))
        };
        federation::record_task_commitment_on_conn(
            conn,
            &store,
            &task_id,
            field("title")?,
            field("description")?,
            field("priority")?,
            field("tags")?,
        )?;
    }
    if projection_gaps != 0 {
        eprintln!(
            "TASK_COMMITMENT_PROJECTION_GAP: {projection_gaps} existing commitments require the authorized federation rebuild."
        );
    }
    Ok(())
}

fn migrate_compact_event_sequence_index(root: &Path) -> Result<(), error::DecapodError> {
    let path = root.join("data").join(schemas::LOCAL_DB_NAME);
    if !path.exists() {
        return Ok(());
    }
    let conn = db::db_connect(&path.to_string_lossy())?;
    conn.execute_batch("BEGIN IMMEDIATE")?;
    let result = (|| {
        // Older valid stores may predate the unique index even with their
        // historical migration ledger current. Installing it is additive and
        // never renumbers evidence; duplicates abort before any index removal.
        conn.execute_batch(schemas::EVENTS_TABLE_SCHEMA_V2)?;
        conn.execute_batch(schemas::EVENTS_TABLE_UNIQUE_STREAM_SEQUENCE_INDEX)?;
        let valid: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_index_list('events') AS i
             WHERE i.name='idx_events_stream_seq_unique' AND i.\"unique\"=1 AND i.partial=0
             AND (SELECT COUNT(*) FROM pragma_index_xinfo(i.name) WHERE key=1)=2
             AND NOT EXISTS(SELECT 1 FROM pragma_index_xinfo(i.name)
                            WHERE key=1 AND (coll<>'BINARY' OR desc<>0))
             AND (SELECT group_concat(name, ',') FROM
                  (SELECT name FROM pragma_index_info(i.name) ORDER BY seqno))='stream,seq')",
            [],
            |row| row.get(0),
        )?;
        if !valid {
            return Err(error::DecapodError::ValidationError(
                "EVENT_INDEX_COMPACTION_UNSAFE: expected complete unique (stream, seq) index; no index was removed".into(),
            ));
        }
        let redundant_safe: bool = conn.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='index'
                               AND name='idx_events_stream_seq')
             OR EXISTS(SELECT 1 FROM pragma_index_list('events') AS i
                       WHERE i.name='idx_events_stream_seq' AND i.\"unique\"=0 AND i.partial=0
                       AND (SELECT COUNT(*) FROM pragma_index_xinfo(i.name) WHERE key=1)=2
                       AND NOT EXISTS(SELECT 1 FROM pragma_index_xinfo(i.name)
                                      WHERE key=1 AND (coll<>'BINARY' OR desc<>0))
                       AND (SELECT group_concat(name, ',') FROM
                            (SELECT name FROM pragma_index_info(i.name) ORDER BY seqno))='stream,seq')",
            [], |row| row.get(0),
        )?;
        if !redundant_safe {
            return Err(error::DecapodError::ValidationError(
                "EVENT_INDEX_COMPACTION_UNSAFE: redundant index has an unexpected definition; no index was removed".into(),
            ));
        }
        conn.execute_batch("DROP INDEX IF EXISTS idx_events_stream_seq")?;
        Ok(())
    })();
    match result {
        Ok(()) => {
            conn.execute_batch("COMMIT")?;
            Ok(())
        }
        Err(error) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(error)
        }
    }
}

/// A UNIQUE constraint already provides a covering btree for lookups on its
/// leftmost key(s). Do not maintain a second, nonunique copy on every write.
fn migrate_compact_redundant_relational_indexes(root: &Path) -> Result<(), error::DecapodError> {
    let path = root.join("data").join(schemas::LOCAL_DB_NAME);
    if !path.exists() {
        return Ok(());
    }
    let conn = db::db_connect(&path.to_string_lossy())?;
    conn.execute_batch("BEGIN IMMEDIATE")?;
    let result = (|| -> Result<(), error::DecapodError> {
        // (table, redundant index, redundant key, authoritative UNIQUE key).
        // Names are static; no caller-supplied SQL enters the DROP statement.
        let redundant = [
            ("categories", "idx_categories_name", "name", "name"),
            (
                "risk_zones",
                "idx_risk_zones_name",
                "zone_name",
                "zone_name",
            ),
            (
                "task_owners",
                "idx_task_owners_task",
                "task_id",
                "task_id,agent_id",
            ),
            (
                "task_dependencies",
                "idx_task_dependencies_task",
                "task_id",
                "task_id,depends_on_task_id",
            ),
            (
                "preferences",
                "idx_preferences_category",
                "category",
                "category,key",
            ),
        ];
        for (table, obsolete, key, unique_keys) in redundant {
            let exists: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='index' AND name=?1)",
                [obsolete],
                |row| row.get(0),
            )?;
            if !exists {
                continue;
            }
            let key_count = unique_keys.split(',').count() as i64;
            let replacement_valid: bool = conn.query_row(
                r#"SELECT EXISTS(
                    SELECT 1 FROM pragma_index_list(?1) AS i
                    WHERE i."unique"=1 AND i.partial=0
                      AND (SELECT count(*) FROM pragma_index_xinfo(i.name)
                           WHERE key=1)=?3
                      AND NOT EXISTS(
                          SELECT 1 FROM pragma_index_xinfo(i.name)
                          WHERE key=1 AND (coll<>'BINARY' OR desc<>0))
                      AND (SELECT group_concat(name, ',') FROM (
                          SELECT name FROM pragma_index_info(i.name)
                          ORDER BY seqno))=?2)"#,
                params![table, unique_keys, key_count],
                |row| row.get(0),
            )?;
            let obsolete_valid: bool = conn.query_row(
                r#"SELECT EXISTS(
                    SELECT 1 FROM pragma_index_list(?1) AS i
                    WHERE i.name=?2 AND i."unique"=0 AND i.partial=0
                      AND (SELECT count(*) FROM pragma_index_xinfo(i.name)
                           WHERE key=1)=1
                      AND NOT EXISTS(
                          SELECT 1 FROM pragma_index_xinfo(i.name)
                          WHERE key=1 AND (coll<>'BINARY' OR desc<>0))
                      AND (SELECT group_concat(name, ',') FROM (
                          SELECT name FROM pragma_index_info(i.name)
                          ORDER BY seqno))=?3)"#,
                params![table, obsolete, key],
                |row| row.get(0),
            )?;
            if !replacement_valid || !obsolete_valid {
                return Err(error::DecapodError::ValidationError(format!(
                    "RELATIONAL_INDEX_COMPACTION_UNSAFE: {obsolete} has no proven matching UNIQUE replacement or was redefined; no indexes were removed"
                )));
            }
            conn.execute_batch(&format!("DROP INDEX \"{obsolete}\""))?;
        }
        crate::core::storage_compaction::apply(&conn)?;
        crate::core::storage_scope::ensure(&conn, &root.join("data"))?;
        Ok(())
    })();
    match result {
        Ok(()) => {
            conn.execute_batch("COMMIT")?;
            Ok(())
        }
        Err(error) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(error)
        }
    }
}

fn migrate_compact_lossless_storage_v002(root: &Path) -> Result<(), error::DecapodError> {
    let path = root.join("data").join(schemas::LOCAL_DB_NAME);
    if !path.exists() {
        return Ok(());
    }
    let conn = db::db_connect(&path.to_string_lossy())?;
    let _manifest = crate::core::storage_compaction::apply_v2_compaction_migration(&conn)?;
    crate::core::storage_scope::ensure(&conn, &root.join("data"))?;
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct GeneratedVersionCounter {
    schema_version: String,
    version_count: u64,
    initialized_with_version: String,
    last_seen_version: String,
    updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AppliedMigrationEntry {
    id: String,
    #[serde(default)]
    sequence: u32,
    #[serde(default)]
    scope: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    script_path: Option<String>,
    min_version: String,
    target_version: String,
    applied_at: String,
    applied_by_version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct AppliedMigrationLedger {
    schema_version: String,
    entries: Vec<AppliedMigrationEntry>,
}

impl AppliedMigrationLedger {
    fn applied_ids(&self) -> HashSet<String> {
        self.entries.iter().map(|entry| entry.id.clone()).collect()
    }

    fn record(&mut self, migration: &Migration) {
        self.entries.push(AppliedMigrationEntry {
            id: migration.id.to_string(),
            sequence: migration.sequence,
            scope: migration.scope.to_string(),
            kind: migration.kind.to_string(),
            script_path: migration.script_path.map(|s| s.to_string()),
            min_version: migration.min_version.to_string(),
            target_version: migration.target_version.to_string(),
            applied_at: crate::core::time::now_epoch_z(),
            applied_by_version: DECAPOD_VERSION.to_string(),
        });
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MigrationCatalogEntry {
    id: String,
    sequence: u32,
    scope: String,
    kind: String,
    #[serde(default)]
    script_path: Option<String>,
    min_version: String,
    target_version: String,
    description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MigrationCatalog {
    schema_version: String,
    #[serde(default)]
    generated_at: String,
    latest_sequence: u32,
    count: usize,
    migrations: Vec<MigrationCatalogEntry>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MigrationArtifactStatus {
    Observed,
    Absent,
    Invalid,
    Unavailable,
}

#[derive(Debug, Clone, Serialize)]
pub struct VersionCounterObservation {
    pub status: MigrationArtifactStatus,
    pub path: String,
    pub schema_version: Option<String>,
    pub version_count: Option<u64>,
    pub initialized_with_version: Option<String>,
    pub last_seen_version: Option<String>,
    pub updated_at: Option<String>,
    pub version_changed_from_binary: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AppliedMigrationView {
    pub id: String,
    pub sequence: u32,
    pub scope: String,
    pub kind: String,
    pub script_path: Option<String>,
    pub min_version: String,
    pub target_version: String,
    pub applied_at: String,
    pub applied_by_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AppliedLedgerObservation {
    pub status: MigrationArtifactStatus,
    pub path: String,
    pub schema_version: Option<String>,
    pub count: usize,
    pub entries: Vec<AppliedMigrationView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CatalogMigrationView {
    pub id: String,
    pub sequence: u32,
    pub scope: String,
    pub kind: String,
    pub script_path: Option<String>,
    pub min_version: String,
    pub target_version: String,
    pub description: String,
    pub applied: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applied_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applied_by_version: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CatalogObservation {
    pub status: MigrationArtifactStatus,
    pub path: String,
    pub schema_version: Option<String>,
    pub generated_at: Option<String>,
    pub on_disk_latest_sequence: Option<u32>,
    pub on_disk_count: Option<usize>,
    pub compiled_latest_sequence: u32,
    pub compiled_count: usize,
    pub migrations: Vec<CatalogMigrationView>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub on_disk_extra_ids: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PendingMigrationView {
    pub id: String,
    pub sequence: u32,
    pub scope: String,
    pub kind: String,
    pub script_path: Option<String>,
    pub min_version: String,
    pub target_version: String,
    pub description: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct MigrationInspectionReport {
    pub schema_version: String,
    pub read_only: bool,
    pub non_initializing: bool,
    pub current_binary_version: String,
    pub workspace_root: String,
    pub governance_root: String,
    pub decapod_root: String,
    pub workspace_decapod_root: String,
    pub differs_from_workspace_decapod: bool,
    pub action_required: bool,
    pub status: String,
    pub reason_codes: Vec<String>,
    pub version_counter: VersionCounterObservation,
    pub applied: AppliedLedgerObservation,
    pub catalog: CatalogObservation,
    pub pending_migrations: Vec<PendingMigrationView>,
    pub pending_legacy_databases: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_legacy_todo_recovery: Option<String>,
    pub database_present: bool,
    pub instructions: Vec<String>,
}

impl MigrationInspectionReport {
    pub fn has_blocking_or_corrupt_artifact(&self) -> bool {
        matches!(
            self.version_counter.status,
            MigrationArtifactStatus::Invalid | MigrationArtifactStatus::Unavailable
        ) || matches!(
            self.applied.status,
            MigrationArtifactStatus::Invalid | MigrationArtifactStatus::Unavailable
        ) || matches!(
            self.catalog.status,
            MigrationArtifactStatus::Invalid | MigrationArtifactStatus::Unavailable
        ) || self.pending_legacy_todo_recovery.is_some()
    }
}

#[derive(Debug, Clone)]
pub struct DbSchemaVersionCheck {
    pub db_name: String,
    pub expected_version: u32,
    pub actual_version: Option<u32>,
    pub exists: bool,
}

/// Evidence from the migration check performed for one Decapod invocation.
///
/// Every local command runs this check. The report lets the agent-facing
/// command path announce a version transition or newly applied migration
/// instead of silently changing the environment underneath the agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationReport {
    pub decapod_root: PathBuf,
    pub previous_version: Option<String>,
    pub current_version: String,
    pub version_changed: bool,
    pub applied_migrations: Vec<String>,
}

impl MigrationReport {
    pub fn agent_instruction(&self) -> Option<String> {
        if !self.version_changed && self.applied_migrations.is_empty() {
            return None;
        }

        let previous = self.previous_version.as_deref().unwrap_or("unknown");
        let applied = if self.applied_migrations.is_empty() {
            "none".to_string()
        } else {
            self.applied_migrations.join(", ")
        };
        let applied_path = self.decapod_root.join(GENERATED_APPLIED_MIGRATIONS);
        let catalog_path = self.decapod_root.join(GENERATED_MIGRATION_CATALOG);
        Some(format!(
            "Decapod migration notice: the environment changed from {previous} to {}. Applied migrations: {applied}. Run `decapod system migrations --format json` to inspect migration status and any required instructions (resolved decapod_root: {}; applied.json: {}; catalog.json: {}) before continuing agent work.",
            self.current_version,
            self.decapod_root.display(),
            applied_path.display(),
            catalog_path.display(),
        ))
    }
}

const MAX_MIGRATION_ARTIFACT_BYTES: u64 = 4 * 1024 * 1024;

enum ArtifactRead<T> {
    Observed(T),
    Absent,
    Invalid(String),
    Unavailable(String),
}

fn read_json_artifact_readonly<T: serde::de::DeserializeOwned>(path: &Path) -> ArtifactRead<T> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return ArtifactRead::Absent,
        Err(error) => {
            return ArtifactRead::Unavailable(format!("cannot stat {}: {error}", path.display()));
        }
    };
    if metadata.file_type().is_symlink() || !metadata.file_type().is_file() {
        return ArtifactRead::Unavailable(format!("{} is not a regular file", path.display()));
    }
    if metadata.len() > MAX_MIGRATION_ARTIFACT_BYTES {
        return ArtifactRead::Invalid(format!(
            "{} exceeds {MAX_MIGRATION_ARTIFACT_BYTES} byte inspection limit",
            path.display()
        ));
    }
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(error) => {
            return ArtifactRead::Unavailable(format!("cannot read {}: {error}", path.display()));
        }
    };
    match serde_json::from_str::<T>(&raw) {
        Ok(parsed) => ArtifactRead::Observed(parsed),
        Err(error) => ArtifactRead::Invalid(format!("invalid JSON in {}: {error}", path.display())),
    }
}

fn normalize_path_for_compare(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Inspect migration ledger, catalog, version counter, and pending migration
/// state without creating directories, opening SQLite, or advancing state.
pub fn inspect_migration_state(
    workspace_root: &Path,
) -> Result<MigrationInspectionReport, error::DecapodError> {
    let governance_root = crate::core::store::find_governance_root(workspace_root);
    let decapod_root = governance_root.join(".decapod");
    inspect_migration_state_at(workspace_root, &governance_root, &decapod_root)
}

/// Inspect migration state using an explicit `workspace_root`,
/// `governance_root`, and `decapod_root` without mutating repository state.
pub fn inspect_migration_state_at(
    workspace_root: &Path,
    governance_root: &Path,
    decapod_root: &Path,
) -> Result<MigrationInspectionReport, error::DecapodError> {
    let mut compiled = all_migrations();
    compiled.sort_by_key(|m| m.sequence);
    validate_migration_plan(&compiled)?;
    let compiled_by_id: HashMap<&str, &Migration> = compiled.iter().map(|m| (m.id, m)).collect();
    let compiled_latest_sequence = compiled.iter().map(|m| m.sequence).max().unwrap_or(0);

    let workspace_decapod_root = workspace_root.join(".decapod");
    let differs_from_workspace_decapod = normalize_path_for_compare(decapod_root)
        != normalize_path_for_compare(&workspace_decapod_root);

    let mut reason_codes: Vec<String> = Vec::new();
    let mut instructions: Vec<String> = Vec::new();
    let mut action_required = false;

    let data_root = decapod_root.join("data");
    let database_present = data_root.join(schemas::LOCAL_DB_NAME).exists();
    let is_sidecar_project = crate::core::state_runtime::is_state_project(governance_root);
    let mut pending_legacy_databases: Vec<String> = LEGACY_LOCAL_DATABASES
        .iter()
        .copied()
        .filter(|name| legacy_database_artifact_exists(&data_root, name))
        .map(str::to_string)
        .collect();
    if is_sidecar_project && database_present {
        pending_legacy_databases.push(schemas::LOCAL_DB_NAME.to_string());
    }
    let pending_legacy_todo_recovery =
        match crate::core::todo::guard_pending_legacy_reconciliation(&data_root) {
            Ok(()) => None,
            Err(error) => Some(error.to_string()),
        };
    let active_sidecar_without_sqlite = is_sidecar_project
        && !database_present
        && pending_legacy_databases.is_empty()
        && pending_legacy_todo_recovery.is_none();

    let version_counter_path = decapod_root.join(GENERATED_VERSION_COUNTER);
    let version_counter = match read_json_artifact_readonly::<GeneratedVersionCounter>(
        &version_counter_path,
    ) {
        ArtifactRead::Observed(counter) => {
            let changed = counter.last_seen_version != DECAPOD_VERSION;
            if changed {
                action_required = true;
                reason_codes.push("VERSION_TRANSITION_PENDING".to_string());
                instructions.push(format!(
                    "Environment version transition pending ({} -> {}) at resolved decapod_root {}; run `decapod activate` or the next governed command to record the transition.",
                    counter.last_seen_version,
                    DECAPOD_VERSION,
                    decapod_root.display(),
                ));
            }
            VersionCounterObservation {
                status: MigrationArtifactStatus::Observed,
                path: version_counter_path.display().to_string(),
                schema_version: Some(counter.schema_version),
                version_count: Some(counter.version_count),
                initialized_with_version: Some(counter.initialized_with_version),
                last_seen_version: Some(counter.last_seen_version),
                updated_at: Some(counter.updated_at),
                version_changed_from_binary: changed,
                detail: None,
            }
        }
        ArtifactRead::Absent => {
            action_required = true;
            reason_codes.push("VERSION_COUNTER_ABSENT".to_string());
            instructions.push(format!(
                "Version counter absent at {}; run `decapod activate` or the next governed command to record Decapod v{DECAPOD_VERSION}.",
                version_counter_path.display(),
            ));
            VersionCounterObservation {
                status: MigrationArtifactStatus::Absent,
                path: version_counter_path.display().to_string(),
                schema_version: None,
                version_count: None,
                initialized_with_version: None,
                last_seen_version: None,
                updated_at: None,
                version_changed_from_binary: false,
                detail: None,
            }
        }
        ArtifactRead::Invalid(detail) => {
            action_required = true;
            reason_codes.push("VERSION_COUNTER_INVALID".to_string());
            instructions.push(format!("Repair invalid version counter: {detail}"));
            VersionCounterObservation {
                status: MigrationArtifactStatus::Invalid,
                path: version_counter_path.display().to_string(),
                schema_version: None,
                version_count: None,
                initialized_with_version: None,
                last_seen_version: None,
                updated_at: None,
                version_changed_from_binary: false,
                detail: Some(detail),
            }
        }
        ArtifactRead::Unavailable(detail) => {
            action_required = true;
            reason_codes.push("VERSION_COUNTER_UNAVAILABLE".to_string());
            instructions.push(format!("Inspect unreadable version counter: {detail}"));
            VersionCounterObservation {
                status: MigrationArtifactStatus::Unavailable,
                path: version_counter_path.display().to_string(),
                schema_version: None,
                version_count: None,
                initialized_with_version: None,
                last_seen_version: None,
                updated_at: None,
                version_changed_from_binary: false,
                detail: Some(detail),
            }
        }
    };

    let applied_path = decapod_root.join(GENERATED_APPLIED_MIGRATIONS);
    let mut applied_by_id: HashMap<String, AppliedMigrationEntry> = HashMap::new();
    let (applied_ledger_known, applied) =
        match read_json_artifact_readonly::<AppliedMigrationLedger>(&applied_path) {
            ArtifactRead::Observed(ledger) => {
                let mut entries = Vec::with_capacity(ledger.entries.len());
                for entry in ledger.entries {
                    let description = compiled_by_id
                        .get(entry.id.as_str())
                        .map(|m| m.description.to_string());
                    applied_by_id.insert(entry.id.clone(), entry.clone());
                    entries.push(AppliedMigrationView {
                        id: entry.id,
                        sequence: entry.sequence,
                        scope: entry.scope,
                        kind: entry.kind,
                        script_path: entry.script_path,
                        min_version: entry.min_version,
                        target_version: entry.target_version,
                        applied_at: entry.applied_at,
                        applied_by_version: entry.applied_by_version,
                        description,
                    });
                }
                (
                    true,
                    AppliedLedgerObservation {
                        status: MigrationArtifactStatus::Observed,
                        path: applied_path.display().to_string(),
                        schema_version: Some(ledger.schema_version),
                        count: entries.len(),
                        entries,
                        detail: None,
                    },
                )
            }
            ArtifactRead::Absent => {
                if !active_sidecar_without_sqlite {
                    action_required = true;
                    reason_codes.push("APPLIED_LEDGER_ABSENT".to_string());
                }
                (
                    true,
                    AppliedLedgerObservation {
                        status: MigrationArtifactStatus::Absent,
                        path: applied_path.display().to_string(),
                        schema_version: None,
                        count: 0,
                        entries: Vec::new(),
                        detail: None,
                    },
                )
            }
            ArtifactRead::Invalid(detail) => {
                action_required = true;
                reason_codes.push("APPLIED_LEDGER_INVALID".to_string());
                instructions.push(format!("Repair invalid applied migration ledger: {detail}"));
                (
                    false,
                    AppliedLedgerObservation {
                        status: MigrationArtifactStatus::Invalid,
                        path: applied_path.display().to_string(),
                        schema_version: None,
                        count: 0,
                        entries: Vec::new(),
                        detail: Some(detail),
                    },
                )
            }
            ArtifactRead::Unavailable(detail) => {
                action_required = true;
                reason_codes.push("APPLIED_LEDGER_UNAVAILABLE".to_string());
                instructions.push(format!(
                    "Inspect unreadable applied migration ledger: {detail}"
                ));
                (
                    false,
                    AppliedLedgerObservation {
                        status: MigrationArtifactStatus::Unavailable,
                        path: applied_path.display().to_string(),
                        schema_version: None,
                        count: 0,
                        entries: Vec::new(),
                        detail: Some(detail),
                    },
                )
            }
        };

    let unknown_applied_ids: Vec<String> = applied
        .entries
        .iter()
        .filter(|entry| !compiled_by_id.contains_key(entry.id.as_str()))
        .map(|entry| entry.id.clone())
        .collect();
    if !unknown_applied_ids.is_empty() {
        action_required = true;
        reason_codes.push("UNKNOWN_APPLIED_MIGRATIONS".to_string());
        instructions.push(format!(
            "Applied ledger contains migration ID(s) unknown to Decapod v{DECAPOD_VERSION}: {}; verify binary compatibility before modifying state.",
            unknown_applied_ids.join(", ")
        ));
    }

    let catalog_path = decapod_root.join(GENERATED_MIGRATION_CATALOG);
    let catalog_migrations: Vec<CatalogMigrationView> = compiled
        .iter()
        .map(|m| {
            let entry = applied_by_id.get(m.id);
            CatalogMigrationView {
                id: m.id.to_string(),
                sequence: m.sequence,
                scope: m.scope.to_string(),
                kind: m.kind.to_string(),
                script_path: m.script_path.map(str::to_string),
                min_version: m.min_version.to_string(),
                target_version: m.target_version.to_string(),
                description: m.description.to_string(),
                applied: entry.is_some(),
                applied_at: entry.map(|e| e.applied_at.clone()),
                applied_by_version: entry.map(|e| e.applied_by_version.clone()),
            }
        })
        .collect();

    let catalog = match read_json_artifact_readonly::<MigrationCatalog>(&catalog_path) {
        ArtifactRead::Observed(disk_catalog) => {
            let extra_ids: Vec<String> = disk_catalog
                .migrations
                .iter()
                .filter(|entry| !compiled_by_id.contains_key(entry.id.as_str()))
                .map(|entry| entry.id.clone())
                .collect();
            if !extra_ids.is_empty() {
                action_required = true;
                reason_codes.push("CATALOG_DIVERGES_FROM_BINARY".to_string());
                instructions.push(format!(
                    "On-disk catalog contains migration ID(s) unknown to Decapod v{DECAPOD_VERSION}: {}.",
                    extra_ids.join(", ")
                ));
            }
            CatalogObservation {
                status: MigrationArtifactStatus::Observed,
                path: catalog_path.display().to_string(),
                schema_version: Some(disk_catalog.schema_version),
                generated_at: if disk_catalog.generated_at.is_empty() {
                    None
                } else {
                    Some(disk_catalog.generated_at)
                },
                on_disk_latest_sequence: Some(disk_catalog.latest_sequence),
                on_disk_count: Some(disk_catalog.count),
                compiled_latest_sequence,
                compiled_count: catalog_migrations.len(),
                migrations: catalog_migrations,
                on_disk_extra_ids: extra_ids,
                detail: None,
            }
        }
        ArtifactRead::Absent => {
            if !active_sidecar_without_sqlite {
                action_required = true;
                reason_codes.push("CATALOG_ABSENT".to_string());
            }
            CatalogObservation {
                status: MigrationArtifactStatus::Absent,
                path: catalog_path.display().to_string(),
                schema_version: None,
                generated_at: None,
                on_disk_latest_sequence: None,
                on_disk_count: None,
                compiled_latest_sequence,
                compiled_count: catalog_migrations.len(),
                migrations: catalog_migrations,
                on_disk_extra_ids: Vec::new(),
                detail: None,
            }
        }
        ArtifactRead::Invalid(detail) => {
            action_required = true;
            reason_codes.push("MIGRATION_CATALOG_INVALID".to_string());
            instructions.push(format!("Repair invalid migration catalog: {detail}"));
            CatalogObservation {
                status: MigrationArtifactStatus::Invalid,
                path: catalog_path.display().to_string(),
                schema_version: None,
                generated_at: None,
                on_disk_latest_sequence: None,
                on_disk_count: None,
                compiled_latest_sequence,
                compiled_count: catalog_migrations.len(),
                migrations: catalog_migrations,
                on_disk_extra_ids: Vec::new(),
                detail: Some(detail),
            }
        }
        ArtifactRead::Unavailable(detail) => {
            action_required = true;
            reason_codes.push("MIGRATION_CATALOG_UNAVAILABLE".to_string());
            instructions.push(format!("Inspect unreadable migration catalog: {detail}"));
            CatalogObservation {
                status: MigrationArtifactStatus::Unavailable,
                path: catalog_path.display().to_string(),
                schema_version: None,
                generated_at: None,
                on_disk_latest_sequence: None,
                on_disk_count: None,
                compiled_latest_sequence,
                compiled_count: catalog_migrations.len(),
                migrations: catalog_migrations,
                on_disk_extra_ids: Vec::new(),
                detail: Some(detail),
            }
        }
    };

    let pending_migrations = if applied_ledger_known && !active_sidecar_without_sqlite {
        let applied_ids: HashSet<String> = applied_by_id.keys().cloned().collect();
        plan_pending_migrations(DECAPOD_VERSION, &compiled, &applied_ids)?
            .into_iter()
            .map(|m| PendingMigrationView {
                id: m.id.to_string(),
                sequence: m.sequence,
                scope: m.scope.to_string(),
                kind: m.kind.to_string(),
                script_path: m.script_path.map(str::to_string),
                min_version: m.min_version.to_string(),
                target_version: m.target_version.to_string(),
                description: m.description.to_string(),
            })
            .collect()
    } else {
        Vec::new()
    };

    if !pending_migrations.is_empty() {
        action_required = true;
        reason_codes.push("MIGRATIONS_PENDING".to_string());
        let ids: Vec<&str> = pending_migrations.iter().map(|m| m.id.as_str()).collect();
        instructions.push(format!(
            "Run `decapod activate` (or the next governed command) to apply {} pending migration(s): {}.",
            pending_migrations.len(),
            ids.join(", ")
        ));
        for m in &pending_migrations {
            let script_note = m
                .script_path
                .as_deref()
                .map(|s| format!(" [script: {s}]"))
                .unwrap_or_default();
            instructions.push(format!(
                "Pending [seq={} {}] ({}, target {}): {}{}",
                m.sequence, m.id, m.scope, m.target_version, m.description, script_note
            ));
        }
    }

    if !pending_legacy_databases.is_empty() {
        action_required = true;
        reason_codes.push("LEGACY_DATABASES_PRESENT".to_string());
        if is_sidecar_project {
            instructions.push(format!(
                "Legacy SQLite database artifact(s) detected in {}: {}; run `decapod state status` or `decapod state migrate` to reconcile or retire them rather than leaving unmigrated SQLite files alongside the sidecar.",
                data_root.display(),
                pending_legacy_databases.join(", ")
            ));
        } else {
            instructions.push(format!(
                "Legacy database artifact(s) detected in {}: {}; run `decapod activate` or the next governed command to consolidate or guard them.",
                data_root.display(),
                pending_legacy_databases.join(", ")
            ));
        }
    }

    if let Some(msg) = pending_legacy_todo_recovery.as_ref() {
        action_required = true;
        reason_codes.push("LEGACY_TODO_RECOVERY_PENDING".to_string());
        instructions.push(msg.clone());
    }

    if !action_required {
        if active_sidecar_without_sqlite {
            instructions.push(format!(
                "No migration action required: sidecar state backend is active for Decapod v{DECAPOD_VERSION} with no local SQLite database pending migration (version counter recorded at {}).",
                version_counter.path
            ));
        } else {
            instructions.push(format!(
                "No migration action required: all {} compiled migration(s) for Decapod v{DECAPOD_VERSION} are recorded in {}.",
                catalog.compiled_count, applied.path
            ));
            for entry in &applied.entries {
                if entry.applied_by_version == DECAPOD_VERSION {
                    let desc = entry.description.as_deref().unwrap_or("Recorded migration");
                    instructions.push(format!(
                        "Applied under current binary v{DECAPOD_VERSION}: {} (seq={}) — {}",
                        entry.id, entry.sequence, desc
                    ));
                }
            }
        }
    }

    let status = if action_required {
        "action_required".to_string()
    } else {
        "ok".to_string()
    };

    Ok(MigrationInspectionReport {
        schema_version: "1.0.0".to_string(),
        read_only: true,
        non_initializing: true,
        current_binary_version: DECAPOD_VERSION.to_string(),
        workspace_root: workspace_root.display().to_string(),
        governance_root: governance_root.display().to_string(),
        decapod_root: decapod_root.display().to_string(),
        workspace_decapod_root: workspace_decapod_root.display().to_string(),
        differs_from_workspace_decapod,
        action_required,
        status,
        reason_codes,
        version_counter,
        applied,
        catalog,
        pending_migrations,
        pending_legacy_databases,
        pending_legacy_todo_recovery,
        database_present,
        instructions,
    })
}

/// Format a human-readable summary of [`MigrationInspectionReport`].
pub fn render_migration_inspection_text(report: &MigrationInspectionReport) -> String {
    let mut lines = Vec::new();
    lines.push(format!(
        "Decapod Migrations (binary v{})",
        report.current_binary_version
    ));
    lines.push(format!(
        "Status: {} (action_required={})",
        report.status, report.action_required
    ));
    if !report.reason_codes.is_empty() {
        lines.push(format!("Reasons: {}", report.reason_codes.join(", ")));
    }
    lines.push(format!("Workspace Root: {}", report.workspace_root));
    lines.push(format!("Governance Root: {}", report.governance_root));
    lines.push(format!("Resolved Decapod Root: {}", report.decapod_root));
    if report.differs_from_workspace_decapod {
        lines.push(format!(
            "Workspace Local .decapod (unused for shared migration state): {}",
            report.workspace_decapod_root
        ));
    }
    lines.push(format!(
        "Version Counter ({:?}): {} (initialized={}, last_seen={}, count={})",
        report.version_counter.status,
        report.version_counter.path,
        report
            .version_counter
            .initialized_with_version
            .as_deref()
            .unwrap_or("unavailable"),
        report
            .version_counter
            .last_seen_version
            .as_deref()
            .unwrap_or("unavailable"),
        report
            .version_counter
            .version_count
            .map(|c| c.to_string())
            .unwrap_or_else(|| "unavailable".to_string()),
    ));
    lines.push(format!(
        "Applied Ledger ({:?}): {} ({} entries)",
        report.applied.status, report.applied.path, report.applied.count
    ));
    for entry in &report.applied.entries {
        let desc = entry.description.as_deref().unwrap_or("");
        lines.push(format!(
            "  - [{}] {} (scope={}, kind={}, applied_by={}, at={}) {}",
            entry.sequence,
            entry.id,
            entry.scope,
            entry.kind,
            entry.applied_by_version,
            entry.applied_at,
            desc
        ));
    }
    lines.push(format!(
        "Migration Catalog ({:?}): {} ({} compiled, on_disk={})",
        report.catalog.status,
        report.catalog.path,
        report.catalog.compiled_count,
        report
            .catalog
            .on_disk_count
            .map(|c| c.to_string())
            .unwrap_or_else(|| "absent".to_string())
    ));
    lines.push(format!(
        "Pending Migrations: {}",
        report.pending_migrations.len()
    ));
    for pending in &report.pending_migrations {
        lines.push(format!(
            "  - [{}] {} (scope={}, kind={}, min={}, target={}): {}",
            pending.sequence,
            pending.id,
            pending.scope,
            pending.kind,
            pending.min_version,
            pending.target_version,
            pending.description
        ));
    }
    if !report.pending_legacy_databases.is_empty() {
        lines.push(format!(
            "Pending Legacy Databases: {}",
            report.pending_legacy_databases.join(", ")
        ));
    }
    if let Some(recovery) = report.pending_legacy_todo_recovery.as_deref() {
        lines.push(format!("Pending Legacy TODO Recovery: {recovery}"));
    }
    lines.push("Instructions:".to_string());
    for instruction in &report.instructions {
        lines.push(format!("  * {instruction}"));
    }
    lines.join("\n")
}

/// Run any pending migrations (idempotent — safe to call every startup)
pub fn check_and_migrate(decapod_root: &Path) -> Result<(), error::DecapodError> {
    reconcile_post_consolidation_artifacts(decapod_root)?;
    run_migrations(decapod_root)?;
    Ok(())
}

pub fn check_and_migrate_with_backup<F>(
    decapod_root: &Path,
    verify: F,
) -> Result<(), error::DecapodError>
where
    F: FnOnce(&Path) -> Result<(), error::DecapodError>,
{
    check_and_migrate_with_backup_report(decapod_root, verify).map(|_| ())
}

/// Run the migration check, including the protected backup/restore path, and
/// return the evidence needed by the agent-facing command to announce work.
pub fn check_and_migrate_with_backup_report<F>(
    decapod_root: &Path,
    verify: F,
) -> Result<MigrationReport, error::DecapodError>
where
    F: FnOnce(&Path) -> Result<(), error::DecapodError>,
{
    let data_root = decapod_root.join("data");
    // Refuse unsafe mixed authority before acquiring exclusive maintenance or
    // opening any legacy source. The checkpoint path rechecks after admission.
    guard_legacy_todo_before_checkpointing(&data_root)?;
    let upgrade_pending =
        schema_upgrade_pending(&data_root)? || has_pending_compiled_migrations(decapod_root)?;
    // Exclusive lifecycle access excludes every shared physical-connection
    // guard across backup, migration and rollback replacement. This is not a
    // transaction lock: the foreground owner retains only shared file-lifetime
    // protection while idle. A probe alone would race owner startup. Nested
    // migration connections join this process's exclusive maintenance guard.
    let _maintenance_lock = if upgrade_pending && data_root.exists() {
        Some(crate::core::storage_lock::StorageLock::acquire(
            &data_root.join(schemas::LOCAL_DB_NAME),
            crate::core::storage_lock::StorageLockMode::Exclusive,
            std::time::Duration::from_secs(5),
        )?)
    } else {
        None
    };
    reconcile_post_consolidation_artifacts(decapod_root)?;
    if !upgrade_pending {
        let report = run_migrations(decapod_root)?;
        verify(&data_root)?;
        return Ok(report);
    }

    checkpoint_legacy_databases(&data_root)?;
    let Some(backup_dir) = create_data_backup(&data_root)? else {
        let report = run_migrations(decapod_root)?;
        verify(&data_root)?;
        return Ok(report);
    };
    let managed_snapshots = snapshot_managed_migration_files(decapod_root)?;

    let result = (|| -> Result<MigrationReport, error::DecapodError> {
        let report = run_migrations(decapod_root)?;
        verify(&data_root)?;
        Ok(report)
    })();

    match result {
        Err(err) => {
            restore_data_backup(&data_root, &backup_dir)?;
            restore_managed_migration_files(&managed_snapshots)?;
            let _ = fs::remove_dir_all(&backup_dir);
            Err(error::DecapodError::ValidationError(format!(
                "Migration failed; restored .decapod/data backup from {}: {}",
                backup_dir.display(),
                err
            )))
        }
        Ok(report) => {
            fs::remove_dir_all(&backup_dir).map_err(error::DecapodError::IoError)?;
            Ok(report)
        }
    }
}

fn reconcile_post_consolidation_artifacts(decapod_root: &Path) -> Result<(), error::DecapodError> {
    let applied = load_applied_migrations(decapod_root)?;
    if !applied
        .entries
        .iter()
        .any(|entry| entry.id == "db.consolidate.single_datastore.v001")
    {
        return Ok(());
    }
    let data_root = decapod_root.join("data");
    if !LEGACY_LOCAL_DATABASES
        .iter()
        .any(|name| legacy_database_artifact_exists(&data_root, name))
    {
        return Ok(());
    }

    let target_path = data_root.join(schemas::LOCAL_DB_NAME);
    if !target_path.is_file() {
        return Err(error::DecapodError::ValidationError(
            "CONSOLIDATED_STORE_MISSING: migration ledger proves single-datastore consolidation but decapod.db is absent"
                .to_string(),
        ));
    }
    let target = db::db_connect(&target_path.to_string_lossy())?;
    events::mark_previously_consolidated_legacy_inputs(
        &data_root,
        &target,
        "db.consolidate.single_datastore.v001",
    )?;
    drop(target);

    // Older binaries may recreate a retired per-subsystem database after the
    // original consolidation. Re-run the existing idempotent copier so newer
    // rows reach decapod.db before the retired files are removed.
    migrate_consolidate_single_datastore(decapod_root)
}

fn has_pending_compiled_migrations(decapod_root: &Path) -> Result<bool, error::DecapodError> {
    let migrations = all_migrations();
    let applied = load_applied_migrations(decapod_root)?;
    let applied_ids = applied.applied_ids();
    let pending = plan_pending_migrations(DECAPOD_VERSION, &migrations, &applied_ids)?;
    Ok(!pending.is_empty())
}

type ManagedFileSnapshot = (PathBuf, Option<Vec<u8>>);

fn snapshot_managed_migration_files(
    decapod_root: &Path,
) -> Result<Vec<ManagedFileSnapshot>, error::DecapodError> {
    let mut snapshots = Vec::with_capacity(3);
    for rel in [
        GENERATED_VERSION_COUNTER,
        GENERATED_APPLIED_MIGRATIONS,
        GENERATED_MIGRATION_CATALOG,
    ] {
        let path = decapod_root.join(rel);
        let bytes = if path.exists() {
            Some(fs::read(&path).map_err(error::DecapodError::IoError)?)
        } else {
            None
        };
        snapshots.push((path, bytes));
    }
    Ok(snapshots)
}

fn restore_managed_migration_files(
    snapshots: &[ManagedFileSnapshot],
) -> Result<(), error::DecapodError> {
    for (path, prior) in snapshots {
        match prior {
            Some(bytes) => {
                if let Some(parent) = path.parent() {
                    crate::core::fs_permissions::ensure_private_dir(parent)
                        .map_err(error::DecapodError::IoError)?;
                }
                crate::core::atomic::write_atomic(path, bytes)
                    .map_err(error::DecapodError::IoError)?;
            }
            None => {
                if path.exists() {
                    fs::remove_file(path).map_err(error::DecapodError::IoError)?;
                }
            }
        }
    }
    Ok(())
}

fn schema_upgrade_pending(data_root: &Path) -> Result<bool, error::DecapodError> {
    if LEGACY_LOCAL_DATABASES
        .iter()
        .any(|name| legacy_database_artifact_exists(data_root, name))
    {
        return Ok(true);
    }
    let todo_db = data_root.join(schemas::LOCAL_DB_NAME);
    if !todo_db.exists() {
        return Ok(true);
    }
    let conn = db::db_connect(&todo_db.to_string_lossy())?;
    crate::core::storage_compaction::check_storage_format_compatibility(&conn)?;
    if crate::core::storage_compaction::v2_format_metadata_needs_floor_upgrade(&conn)? {
        return Ok(true);
    }
    let version_res: Result<String, _> = conn.query_row(
        "SELECT value FROM meta WHERE namespace = ?1 AND key = 'schema_version'",
        [schemas::TODO_META_NAMESPACE],
        |row| row.get(0),
    );
    let current_version = version_res
        .ok()
        .and_then(|raw| raw.parse::<u32>().ok())
        .unwrap_or(0);
    Ok(current_version < schemas::TODO_SCHEMA_VERSION)
}

fn legacy_database_artifact_exists(data_root: &Path, name: &str) -> bool {
    if name == schemas::TODO_DB_NAME && inert_legacy_todo_placeholder(data_root) {
        return false;
    }
    if name == schemas::TODO_DB_NAME {
        return ["", "-wal", "-shm", "-journal"].iter().any(|suffix| {
            !matches!(fs::symlink_metadata(data_root.join(format!("{name}{suffix}"))),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound)
        });
    }
    data_root.join(name).exists()
        || data_root.join(format!("{name}-wal")).exists()
        || data_root.join(format!("{name}-shm")).exists()
}

/// A zero-byte regular TODO placeholder carries no SQLite authority. Do not
/// open it (which can populate it), import it or remove it. Any sidecar,
/// symlink, nonregular object or uncertain metadata requires guarded recovery.
fn inert_legacy_todo_placeholder(data_root: &Path) -> bool {
    inert_database_placeholder(data_root, schemas::TODO_DB_NAME)
}

fn inert_database_placeholder(data_root: &Path, name: &str) -> bool {
    fs::symlink_metadata(data_root.join(name))
        .is_ok_and(|metadata| metadata.file_type().is_file() && metadata.len() == 0)
        && ["-wal", "-shm", "-journal"].iter().all(|suffix| {
            matches!(fs::symlink_metadata(data_root.join(format!("{name}{suffix}"))),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound)
        })
}

// Check before opening any legacy source for checkpoint/backup preparation.
// A read-only canonical peek cannot turn uncertain legacy input into authority.
pub(crate) fn guard_legacy_todo_before_checkpointing(
    data_root: &Path,
) -> Result<(), error::DecapodError> {
    // Archival may have completed immediately before interruption. Absence of
    // todo.db alone cannot admit ordinary startup while its receipt is pending.
    crate::core::todo::guard_pending_legacy_reconciliation(data_root)?;
    if !legacy_database_artifact_exists(data_root, schemas::TODO_DB_NAME) {
        return Ok(());
    }
    let canonical = schemas::LOCAL_DB_NAME;
    let canonical_absent = ["", "-wal", "-shm", "-journal"].iter().all(|suffix| {
        matches!(fs::symlink_metadata(data_root.join(format!("{canonical}{suffix}"))),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound)
    });
    if canonical_absent || inert_database_placeholder(data_root, canonical) {
        return Ok(());
    }
    let conn = db::db_connect_for_validate(&data_root.join(canonical).to_string_lossy())?;
    crate::core::todo::refuse_task_journal_migration(
        &conn,
        "legacy task checkpoint/backup preparation",
    )
}

fn checkpoint_legacy_databases(data_root: &Path) -> Result<(), error::DecapodError> {
    guard_legacy_todo_before_checkpointing(data_root)?;
    for name in LEGACY_LOCAL_DATABASES
        .iter()
        .copied()
        .chain(std::iter::once(schemas::LOCAL_DB_NAME))
    {
        let path = data_root.join(name);
        if name == schemas::TODO_DB_NAME && inert_legacy_todo_placeholder(data_root) {
            continue;
        }
        if !path.is_file() {
            continue;
        }
        let _conn = db::db_connect(&path.to_string_lossy())?;
    }
    Ok(())
}

fn create_data_backup(data_root: &Path) -> Result<Option<std::path::PathBuf>, error::DecapodError> {
    if !data_root.exists() {
        return Ok(None);
    }
    let backup_dir = data_root.join(format!(
        ".migration_backup_{}_{}",
        DECAPOD_VERSION.replace('.', "_"),
        crate::core::ulid::new_ulid()
    ));
    crate::core::fs_permissions::ensure_storage_dir(&backup_dir)
        .map_err(error::DecapodError::IoError)?;

    let copy_result = (|| -> Result<(), error::DecapodError> {
        for entry in fs::read_dir(data_root).map_err(error::DecapodError::IoError)? {
            let entry = entry.map_err(error::DecapodError::IoError)?;
            let path = entry.path();
            if path == backup_dir
                || is_runtime_coordination_entry(&path)
                || is_migration_backup_entry(&path)
            {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            copy_data_entry(&path, &backup_dir.join(name))?;
        }
        Ok(())
    })();
    if let Err(err) = copy_result {
        let _ = fs::remove_dir_all(&backup_dir);
        return Err(err);
    }
    Ok(Some(backup_dir))
}

fn restore_data_backup(data_root: &Path, backup_dir: &Path) -> Result<(), error::DecapodError> {
    // The caller retains _maintenance_lock until this restore completes.
    for entry in fs::read_dir(data_root).map_err(error::DecapodError::IoError)? {
        let entry = entry.map_err(error::DecapodError::IoError)?;
        if entry.path() == backup_dir
            || is_runtime_coordination_entry(&entry.path())
            || is_migration_backup_entry(&entry.path())
        {
            continue;
        }
        remove_data_entry(&entry.path())?;
    }
    for entry in fs::read_dir(backup_dir).map_err(error::DecapodError::IoError)? {
        let entry = entry.map_err(error::DecapodError::IoError)?;
        let name = entry.file_name();
        // Older backups may contain copied lock markers. Never replace the
        // live exclusion inode with a historical copy.
        if is_runtime_coordination_entry(&entry.path()) || is_migration_backup_entry(&entry.path())
        {
            continue;
        }
        copy_data_entry(&entry.path(), &data_root.join(name))?;
    }
    Ok(())
}

fn is_migration_backup_entry(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with(".migration_backup_"))
}

fn is_runtime_coordination_entry(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            name.ends_with(".lock")
                || name.ends_with(".election")
                || matches!(name, "broker-runtime" | "workspace-leases")
        })
}

fn copy_data_entry(source: &Path, target: &Path) -> Result<(), error::DecapodError> {
    let metadata = fs::symlink_metadata(source).map_err(error::DecapodError::IoError)?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() && !metadata.is_file() {
        // Runtime sockets and other special entries are process-local state,
        // not migration data. Preserve them in place without following or
        // copying them into the backup tree.
        return Ok(());
    }
    if metadata.is_dir() {
        crate::core::fs_permissions::check_directory(
            source,
            crate::core::fs_permissions::shared_storage(),
        )
        .map_err(error::DecapodError::IoError)?;
        crate::core::fs_permissions::ensure_storage_dir(target)
            .map_err(error::DecapodError::IoError)?;
        for entry in fs::read_dir(source).map_err(error::DecapodError::IoError)? {
            let entry = entry.map_err(error::DecapodError::IoError)?;
            copy_data_entry(&entry.path(), &target.join(entry.file_name()))?;
        }
    } else if metadata.is_file() {
        crate::core::fs_permissions::check_file(
            source,
            crate::core::fs_permissions::shared_storage(),
        )
        .map_err(error::DecapodError::IoError)?;
        let mut input = fs::File::open(source).map_err(error::DecapodError::IoError)?;
        let mut output = crate::core::fs_permissions::open_storage_file(
            target,
            fs::OpenOptions::new().create_new(true).write(true),
        )
        .map_err(error::DecapodError::IoError)?;
        std::io::copy(&mut input, &mut output).map_err(error::DecapodError::IoError)?;
        output.sync_all().map_err(error::DecapodError::IoError)?;
    } else {
        return Err(error::DecapodError::ValidationError(format!(
            "Cannot migrate unsupported data artifact: {}",
            source.display()
        )));
    }
    Ok(())
}

fn remove_data_entry(path: &Path) -> Result<(), error::DecapodError> {
    let metadata = fs::symlink_metadata(path).map_err(error::DecapodError::IoError)?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() && !metadata.is_file() {
        return Ok(());
    }
    if metadata.is_dir() {
        fs::remove_dir_all(path).map_err(error::DecapodError::IoError)?;
    } else {
        fs::remove_file(path).map_err(error::DecapodError::IoError)?;
    }
    Ok(())
}

/// Select migrations for execution without touching the datastore.
///
/// This is intentionally separate from migration execution so Decapod owns
/// ordering, version gates, and the applied ledger independently of dactyl's
/// eventual schema-operation primitive.
fn plan_pending_migrations<'a>(
    current_version: &str,
    migrations: &'a [Migration],
    applied_ids: &HashSet<String>,
) -> Result<Vec<&'a Migration>, error::DecapodError> {
    let mut ordered = migrations.iter().collect::<Vec<_>>();
    ordered.sort_by_key(|migration| migration.sequence);
    validate_migration_plan(migrations)?;
    Ok(ordered
        .into_iter()
        .filter(|migration| version_gte(current_version, migration.min_version))
        .filter(|migration| version_gte(current_version, migration.target_version))
        .filter(|migration| !applied_ids.contains(migration.id))
        .collect())
}

/// Record the active Decapod binary version transition for a sidecar-backed
/// repository without initializing SQLite, touching `.decapod/data/decapod.db`,
/// or silently overwriting corrupt/unreadable migration artifacts.
pub fn record_sidecar_version_transition(
    decapod_root: &Path,
) -> Result<MigrationReport, error::DecapodError> {
    let data_root = decapod_root.join("data");
    guard_legacy_todo_before_checkpointing(&data_root)?;
    validate_managed_migration_ledgers_readonly(decapod_root)?;
    let (previous_version, version_changed) = touch_generated_version_counter(decapod_root)?;
    Ok(MigrationReport {
        decapod_root: decapod_root.to_path_buf(),
        previous_version,
        current_version: DECAPOD_VERSION.to_string(),
        version_changed,
        applied_migrations: Vec::new(),
    })
}

/// Run all idempotent migrations and return the durable transition evidence.
fn run_migrations(decapod_root: &Path) -> Result<MigrationReport, error::DecapodError> {
    let mut migrations = all_migrations();
    migrations.sort_by_key(|m| m.sequence);
    validate_managed_migration_ledgers_readonly(decapod_root)?;
    let (previous_version, version_changed) = touch_generated_version_counter(decapod_root)?;
    touch_generated_migration_catalog(decapod_root, &migrations)?;
    let mut applied = load_applied_migrations(decapod_root)?;
    let mut applied_ids = applied.applied_ids();
    let single_datastore_was_previously_consolidated =
        applied_ids.contains("db.consolidate.single_datastore.v001");
    let pending = plan_pending_migrations(DECAPOD_VERSION, &migrations, &applied_ids)?;
    let mut applied_migrations = Vec::with_capacity(pending.len());
    for migration in pending {
        (migration.up)(decapod_root)?;
        applied.record(migration);
        applied_ids.insert(migration.id.to_string());
        applied_migrations.push(migration.id.to_string());
        store_applied_migrations(decapod_root, &applied)?;
    }
    reconcile_canonical_event_tables(decapod_root, single_datastore_was_previously_consolidated)?;
    Ok(MigrationReport {
        decapod_root: decapod_root.to_path_buf(),
        previous_version,
        current_version: DECAPOD_VERSION.to_string(),
        version_changed,
        applied_migrations,
    })
}

/// Keep canonical SQLite event tables complete. JSONL import is sealed inside
/// the historical single-datastore migration and never runs on this steady-state path.
fn reconcile_canonical_event_tables(
    decapod_root: &Path,
    single_datastore_was_previously_consolidated: bool,
) -> Result<(), error::DecapodError> {
    let data_root = decapod_root.join("data");
    let db_path = data_root.join(schemas::LOCAL_DB_NAME);
    if !db_path.exists() {
        return Ok(());
    }
    let conn = db::db_connect(&db_path.to_string_lossy())?;
    events::ensure_tables(&conn)?;
    crate::core::storage_compaction::reconcile_v2_storage_format_metadata(&conn)?;
    if single_datastore_was_previously_consolidated {
        events::mark_previously_consolidated_legacy_inputs(
            &data_root,
            &conn,
            "db.consolidate.single_datastore.v001",
        )?;
    }
    migrate_task_events_to_canonical_stream(&conn)?;
    // Defense in depth for stores that reach activate before the dedicated
    // migration ledger entry is recorded: unwrap is data-driven and idempotent.
    let _ = events::repair_double_wrapped_federation_payloads(&conn)?;
    Ok(())
}

/// Repair federation event rows whose `payload` column still holds a full
/// JSONL envelope instead of the inner domain object (#1178).
fn migrate_unwrap_legacy_federation_payloads(
    decapod_root: &Path,
) -> Result<(), error::DecapodError> {
    let data_root = decapod_root.join("data");
    let db_path = data_root.join(schemas::LOCAL_DB_NAME);
    if !db_path.exists() {
        return Ok(());
    }
    let conn = db::db_connect(&db_path.to_string_lossy())?;
    events::ensure_tables(&conn)?;
    let report = events::repair_double_wrapped_federation_payloads(&conn)?;
    if report.normalized > 0 {
        eprintln!(
            "migration federation.events.unwrap_legacy_payload.v001: normalized {} of {} candidate event row(s)",
            report.normalized, report.candidates
        );
    }
    Ok(())
}

/// One-shot: import any residual `.decapod/data/*.jsonl` event logs into
/// `decapod.db`, then move them under `.decapod/data/.retired-jsonl/` (#1180).
fn migrate_retire_legacy_jsonl(decapod_root: &Path) -> Result<(), error::DecapodError> {
    let data_root = decapod_root.join("data");
    if !data_root.exists() {
        return Ok(());
    }
    let db_path = data_root.join(schemas::LOCAL_DB_NAME);
    let conn = db::db_connect(&db_path.to_string_lossy())?;
    events::ensure_tables(&conn)?;
    let imported = events::import_legacy_jsonl(&data_root, &conn)?;
    // import_legacy_jsonl already retires; re-run for previously-marked leftovers.
    let retired = events::retire_imported_legacy_jsonl(&data_root, &conn)?;
    if imported > 0 || retired > 0 {
        eprintln!(
            "migration events.retire_legacy_jsonl.v001: imported={imported} retired={retired}"
        );
    }
    Ok(())
}

/// Move historical assurance JSONL attestations into `events` (stream=assurance).
fn migrate_assurance_jsonl_to_events(decapod_root: &Path) -> Result<(), error::DecapodError> {
    let path = decapod_root
        .join("managed")
        .join("assurance_attestations.jsonl");
    if !path.is_file() {
        return Ok(());
    }
    let data_root = decapod_root.join("data");
    crate::core::fs_permissions::ensure_storage_dir(&data_root)
        .map_err(error::DecapodError::IoError)?;
    let db_path = data_root.join(schemas::LOCAL_DB_NAME);
    let conn = db::db_connect(&db_path.to_string_lossy())?;
    events::ensure_tables(&conn)?;

    crate::core::fs_permissions::check_file(&path, crate::core::fs_permissions::shared_storage())
        .map_err(error::DecapodError::IoError)?;
    let content = fs::read_to_string(&path).map_err(error::DecapodError::IoError)?;
    let mut count = 0usize;
    for (line_no, line) in content.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut value: Value = serde_json::from_str(line).map_err(|e| {
            error::DecapodError::ValidationError(format!(
                "invalid assurance attestation at {}:{}: {e}",
                path.display(),
                line_no + 1
            ))
        })?;
        if value.get("event_id").and_then(Value::as_str).is_none() {
            if let Some(id) = value.get("id").and_then(Value::as_str) {
                value["event_id"] = Value::String(id.to_string());
            } else {
                value["event_id"] = Value::String(crate::core::ulid::new_ulid());
            }
        }
        if value.get("event_type").and_then(Value::as_str).is_none() {
            value["event_type"] = Value::String("assurance.attestation".to_string());
        }
        if value.get("ts").and_then(Value::as_str).is_none()
            && let Some(ts) = value.get("timestamp").and_then(Value::as_str)
        {
            value["ts"] = Value::String(ts.to_string());
        }
        events::append_on_conn(&conn, events::ASSURANCE, &value)?;
        count += 1;
    }

    // Retire the managed JSONL file so it is not a dual authority.
    let archive_dir = data_root.join(events::RETIRED_JSONL_DIR);
    crate::core::fs_permissions::ensure_storage_dir(&archive_dir)
        .map_err(error::DecapodError::IoError)?;
    let dest = archive_dir.join("assurance_attestations.jsonl");
    fs::rename(&path, &dest).map_err(error::DecapodError::IoError)?;
    eprintln!(
        "migration assurance.attestations.to_events.v001: imported={count} retired={}",
        dest.display()
    );
    Ok(())
}

pub fn check_versioned_db_schema_expectations(
    data_root: &Path,
) -> Result<Vec<DbSchemaVersionCheck>, error::DecapodError> {
    let expectations = vec![(schemas::LOCAL_DB_NAME, schemas::TODO_SCHEMA_VERSION)];
    let mut checks = Vec::with_capacity(expectations.len());
    for (db_name, expected) in expectations {
        let db_path = data_root.join(db_name);
        if !db_path.exists() {
            checks.push(DbSchemaVersionCheck {
                db_name: db_name.to_string(),
                expected_version: expected,
                actual_version: None,
                exists: false,
            });
            continue;
        }
        let conn = db::db_connect(&db_path.to_string_lossy())?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT value FROM meta WHERE namespace = ?1 AND key = 'schema_version'",
                [schemas::TODO_META_NAMESPACE],
                |row| row.get(0),
            )
            .optional()
            .map_err(error::DecapodError::StorageError)?;
        let actual = raw.and_then(|s| s.parse::<u32>().ok());
        checks.push(DbSchemaVersionCheck {
            db_name: db_name.to_string(),
            expected_version: expected,
            actual_version: actual,
            exists: true,
        });
    }
    Ok(checks)
}

fn parse_version(v: &str) -> [u64; 3] {
    let mut out = [0u64; 3];
    for (idx, part) in v.split('.').take(3).enumerate() {
        let digits: String = part.chars().take_while(|c| c.is_ascii_digit()).collect();
        out[idx] = digits.parse::<u64>().unwrap_or(0);
    }
    out
}

fn validate_migration_plan(migrations: &[Migration]) -> Result<(), error::DecapodError> {
    let mut ids = HashSet::new();
    let mut sequences = HashSet::new();
    let mut prev = 0u32;
    for migration in migrations {
        if !ids.insert(migration.id) {
            return Err(error::DecapodError::ValidationError(format!(
                "Duplicate migration id detected: {}",
                migration.id
            )));
        }
        if !sequences.insert(migration.sequence) {
            return Err(error::DecapodError::ValidationError(format!(
                "Duplicate migration sequence detected: {}",
                migration.sequence
            )));
        }
        if migration.sequence <= prev {
            return Err(error::DecapodError::ValidationError(format!(
                "Migration sequence is not strictly increasing at {} ({} <= {})",
                migration.id, migration.sequence, prev
            )));
        }
        if !version_gte(migration.target_version, migration.min_version) {
            return Err(error::DecapodError::ValidationError(format!(
                "Migration {} has invalid version range min={} target={}",
                migration.id, migration.min_version, migration.target_version
            )));
        }
        prev = migration.sequence;
    }
    Ok(())
}

fn version_gte(left: &str, right: &str) -> bool {
    parse_version(left) >= parse_version(right)
}

fn validate_managed_migration_ledgers_readonly(
    decapod_root: &Path,
) -> Result<(), error::DecapodError> {
    let applied_path = decapod_root.join(GENERATED_APPLIED_MIGRATIONS);
    match read_json_artifact_readonly::<AppliedMigrationLedger>(&applied_path) {
        ArtifactRead::Observed(_) | ArtifactRead::Absent => {}
        ArtifactRead::Invalid(detail) => {
            return Err(error::DecapodError::ValidationError(format!(
                "APPLIED_LEDGER_INVALID: refusing to modify migration state while applied ledger is invalid: {detail}"
            )));
        }
        ArtifactRead::Unavailable(detail) => {
            return Err(error::DecapodError::ValidationError(format!(
                "APPLIED_LEDGER_UNAVAILABLE: refusing to modify migration state while applied ledger is unreadable: {detail}"
            )));
        }
    }

    let catalog_path = decapod_root.join(GENERATED_MIGRATION_CATALOG);
    match read_json_artifact_readonly::<MigrationCatalog>(&catalog_path) {
        ArtifactRead::Observed(_) | ArtifactRead::Absent => {}
        ArtifactRead::Invalid(detail) => {
            return Err(error::DecapodError::ValidationError(format!(
                "MIGRATION_CATALOG_INVALID: refusing to modify migration state while migration catalog is invalid: {detail}"
            )));
        }
        ArtifactRead::Unavailable(detail) => {
            return Err(error::DecapodError::ValidationError(format!(
                "MIGRATION_CATALOG_UNAVAILABLE: refusing to modify migration state while migration catalog is unreadable: {detail}"
            )));
        }
    }
    Ok(())
}

fn touch_generated_version_counter(
    decapod_root: &Path,
) -> Result<(Option<String>, bool), error::DecapodError> {
    let path = decapod_root.join(GENERATED_VERSION_COUNTER);
    let now = crate::core::time::now_epoch_z();
    let (mut counter, previous_version, version_changed, should_write) =
        match read_json_artifact_readonly::<GeneratedVersionCounter>(&path) {
            ArtifactRead::Observed(counter) => {
                let previous = Some(counter.last_seen_version.clone());
                let changed = counter.last_seen_version != DECAPOD_VERSION;
                (counter, previous, changed, changed)
            }
            ArtifactRead::Absent => (
                GeneratedVersionCounter {
                    schema_version: "1.0.0".to_string(),
                    version_count: 1,
                    initialized_with_version: DECAPOD_VERSION.to_string(),
                    last_seen_version: DECAPOD_VERSION.to_string(),
                    updated_at: now.clone(),
                },
                None,
                false,
                true,
            ),
            ArtifactRead::Invalid(detail) => {
                return Err(error::DecapodError::ValidationError(format!(
                    "VERSION_COUNTER_INVALID: refusing to overwrite corrupt version counter: {detail}"
                )));
            }
            ArtifactRead::Unavailable(detail) => {
                return Err(error::DecapodError::ValidationError(format!(
                    "VERSION_COUNTER_UNAVAILABLE: refusing to overwrite unreadable version counter: {detail}"
                )));
            }
        };

    if !should_write {
        return Ok((previous_version, false));
    }

    if let Some(parent) = path.parent() {
        crate::core::fs_permissions::ensure_private_dir(parent)
            .map_err(error::DecapodError::IoError)?;
    }
    if version_changed {
        counter.version_count = counter.version_count.saturating_add(1);
        counter.last_seen_version = DECAPOD_VERSION.to_string();
    }
    counter.updated_at = now;
    let body = serde_json::to_string_pretty(&counter)
        .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?;
    crate::core::atomic::write_atomic(&path, body.as_bytes())
        .map_err(error::DecapodError::IoError)?;
    Ok((previous_version, version_changed))
}

fn load_applied_migrations(
    decapod_root: &Path,
) -> Result<AppliedMigrationLedger, error::DecapodError> {
    let path = decapod_root.join(GENERATED_APPLIED_MIGRATIONS);
    match read_json_artifact_readonly::<AppliedMigrationLedger>(&path) {
        ArtifactRead::Absent => Ok(AppliedMigrationLedger {
            schema_version: "1.0.0".to_string(),
            entries: vec![],
        }),
        ArtifactRead::Observed(mut ledger) => {
            if ledger.schema_version.is_empty() {
                ledger.schema_version = "1.0.0".to_string();
            }
            Ok(ledger)
        }
        ArtifactRead::Invalid(detail) => Err(error::DecapodError::ValidationError(format!(
            "APPLIED_LEDGER_INVALID: {detail}"
        ))),
        ArtifactRead::Unavailable(detail) => Err(error::DecapodError::ValidationError(format!(
            "APPLIED_LEDGER_UNAVAILABLE: {detail}"
        ))),
    }
}

fn store_applied_migrations(
    decapod_root: &Path,
    ledger: &AppliedMigrationLedger,
) -> Result<(), error::DecapodError> {
    let path = decapod_root.join(GENERATED_APPLIED_MIGRATIONS);
    if let Some(parent) = path.parent() {
        crate::core::fs_permissions::ensure_private_dir(parent)
            .map_err(error::DecapodError::IoError)?;
    }
    let body = serde_json::to_string_pretty(ledger)
        .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?;
    crate::core::atomic::write_atomic(&path, body.as_bytes())
        .map_err(error::DecapodError::IoError)?;
    Ok(())
}

fn touch_generated_migration_catalog(
    decapod_root: &Path,
    migrations: &[Migration],
) -> Result<(), error::DecapodError> {
    let path = decapod_root.join(GENERATED_MIGRATION_CATALOG);
    if let Some(parent) = path.parent() {
        crate::core::fs_permissions::ensure_private_dir(parent)
            .map_err(error::DecapodError::IoError)?;
    }
    let entries = migrations
        .iter()
        .map(|m| MigrationCatalogEntry {
            id: m.id.to_string(),
            sequence: m.sequence,
            scope: m.scope.to_string(),
            kind: m.kind.to_string(),
            script_path: m.script_path.map(|s| s.to_string()),
            min_version: m.min_version.to_string(),
            target_version: m.target_version.to_string(),
            description: m.description.to_string(),
        })
        .collect::<Vec<_>>();
    let latest_sequence = migrations.iter().map(|m| m.sequence).max().unwrap_or(0);
    let catalog = MigrationCatalog {
        schema_version: "1.0.0".to_string(),
        generated_at: crate::core::time::now_epoch_z(),
        latest_sequence,
        count: entries.len(),
        migrations: entries,
    };
    let body = serde_json::to_string_pretty(&catalog)
        .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?;
    crate::core::atomic::write_atomic(&path, body.as_bytes())
        .map_err(error::DecapodError::IoError)?;
    Ok(())
}

// Migration functions:

fn legacy_todo_db_has_authority_rows(todo_db_path: &Path) -> Result<bool, error::DecapodError> {
    if !todo_db_path.exists() {
        return Ok(false);
    }
    let wal_path = todo_db_path.with_file_name(format!("{}-wal", schemas::TODO_DB_NAME));
    if fs::metadata(todo_db_path)
        .map(|m| m.len() == 0)
        .unwrap_or(false)
        && !wal_path.exists()
    {
        return Ok(false);
    }
    let conn = db::db_connect_for_validate(&todo_db_path.to_string_lossy())?;
    for table in [
        "tasks",
        "task_events",
        "task_verification",
        "task_owners",
        "task_dependencies",
    ] {
        if !conn.has_table(table)? {
            continue;
        }
        let populated: bool = conn.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM \"{table}\")"),
            [],
            |r| r.get(0),
        )?;
        if populated {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Reconstruct the canonical todo event table from current todo.db state.
/// JSONL is a read-only migration input; this migration never creates it.
fn migrate_reconstruct_todo_events(decapod_root: &Path) -> Result<(), error::DecapodError> {
    use serde_json::json;

    let db_path = decapod_root.join("data/todo.db");

    if inert_legacy_todo_placeholder(&decapod_root.join("data"))
        || !legacy_todo_db_has_authority_rows(&db_path)?
    {
        return Ok(()); // Nothing to migrate
    }

    let source = db::db_connect(&db_path.to_string_lossy())?;
    let target_path = decapod_root.join("data").join(schemas::LOCAL_DB_NAME);
    let target = db::db_connect(&target_path.to_string_lossy())?;
    crate::core::todo::refuse_task_journal_migration(&target, "legacy task event reconstruction")?;
    events::ensure_tables(&target)?;

    // Read all tasks from database
    let mut stmt = source
        .prepare("SELECT id, title, status, created_at FROM tasks ORDER BY created_at")
        .map_err(error::DecapodError::StorageError)?;

    let tasks = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?, // id
                row.get::<_, String>(1)?, // title
                row.get::<_, String>(2)?, // status
                row.get::<_, String>(3)?, // created_at (TEXT in schema)
            ))
        })
        .map_err(error::DecapodError::StorageError)?;

    for task in tasks {
        let (id, title, status, created_at) = task.map_err(error::DecapodError::StorageError)?;

        let event = json!({
            "ts": created_at,
            "event_id": format!("MIGRATION_{}", id),
            "event_type": "task.add",
            "task_id": id,
            "payload": {
                "title": title,
            },
            "actor": "migration",
        });

        events::append_on_conn(&target, events::TODO, &event)?;

        // If task is done, add task.done event
        if status == "done" {
            let complete_event = json!({
                "ts": created_at,
                "event_id": format!("MIGRATION_{}_DONE", id),
                "event_type": "task.done",
                "task_id": id,
                "payload": {},
                "actor": "migration",
            });

            events::append_on_conn(&target, events::TODO, &complete_event)?;
        }
    }

    Ok(())
}

fn migrate_consolidate_databases(decapod_root: &Path) -> Result<(), error::DecapodError> {
    let data_root = decapod_root.join("data");
    if !data_root.exists() {
        return Ok(());
    }

    // 1. Consolidate Governance Bin (health, policy, feedback, archive)
    let gov_path = data_root.join(schemas::GOVERNANCE_DB_NAME);
    let gov_conn = db::db_connect(&gov_path.to_string_lossy())?;
    gov_conn.execute_batch(schemas::HEALTH_DB_SCHEMA_CLAIMS)?;
    gov_conn.execute_batch(schemas::HEALTH_DB_SCHEMA_PROOF_EVENTS)?;
    gov_conn.execute_batch(schemas::HEALTH_DB_SCHEMA_HEALTH_CACHE)?;
    gov_conn.execute_batch(schemas::POLICY_DB_SCHEMA_APPROVALS)?;
    gov_conn.execute_batch(schemas::POLICY_DB_SCHEMA_INDEX)?;
    gov_conn.execute_batch(schemas::FEEDBACK_DB_SCHEMA)?;
    gov_conn.execute_batch(schemas::ARCHIVE_DB_SCHEMA)?;

    migrate_table(&data_root, "health.db", &gov_conn, "claims")?;
    migrate_table(&data_root, "health.db", &gov_conn, "proof_events")?;
    migrate_table(&data_root, "health.db", &gov_conn, "health_cache")?;
    migrate_table(&data_root, "policy.db", &gov_conn, "approvals")?;
    migrate_table(&data_root, "feedback.db", &gov_conn, "feedback")?;
    migrate_table(&data_root, "archive.db", &gov_conn, "archives")?;

    // 2. Consolidate Memory Bin (knowledge, federation, decisions, aptitude)
    let mem_path = data_root.join(schemas::MEMORY_DB_NAME);
    let mem_conn = db::db_connect(&mem_path.to_string_lossy())?;
    mem_conn.execute_batch(schemas::MEMORY_DB_SCHEMA_META)?;
    mem_conn.execute_batch(schemas::MEMORY_DB_SCHEMA_NODES)?;
    // Intermediate multi-bin shape; schema_fold later migrates to node_edges + events.
    #[allow(deprecated)]
    {
        mem_conn.execute_batch(schemas::MEMORY_DB_SCHEMA_SOURCES)?;
        mem_conn.execute_batch(schemas::MEMORY_DB_SCHEMA_EDGES)?;
        mem_conn.execute_batch(schemas::MEMORY_DB_SCHEMA_EVENTS)?;
    }

    migrate_table(&data_root, "federation.db", &mem_conn, "nodes")?;
    migrate_table(&data_root, "federation.db", &mem_conn, "sources")?;
    migrate_table(&data_root, "federation.db", &mem_conn, "edges")?;
    migrate_table(&data_root, "federation.db", &mem_conn, "federation_events")?;

    // Legacy knowledge to nodes migration (simplified)
    let knowledge_db = data_root.join("knowledge.db");
    if knowledge_db.exists() {
        let k_conn = db::db_connect(&knowledge_db.to_string_lossy())?;
        // Guard against concurrent processes that may have created the file
        // but not yet populated the schema (race between Connection::open and
        // CREATE TABLE in initialize_knowledge_db).
        let has_table = k_conn.has_table("knowledge").unwrap_or(false);
        if has_table {
            let mut stmt = k_conn
                .prepare("SELECT id, title, content, provenance, created_at FROM knowledge")?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                ))
            })?;
            for r in rows {
                let (id, title, content, prov, ts) = r?;
                mem_conn.execute("INSERT OR IGNORE INTO nodes(id, node_type, title, body, created_at, updated_at, dir_path, scope) VALUES(?1, 'observation', ?2, ?3, ?4, ?4, '', 'repo')", crate::core::db::params![id, title, content, ts])?;
                mem_conn.execute("INSERT OR IGNORE INTO sources(id, node_id, source, created_at) VALUES(?1, ?2, ?3, ?4)", crate::core::db::params![crate::core::ulid::new_ulid(), id, prov, ts])?;
            }
        }
    }

    // 3. Consolidate Automation Bin (cron, reflex)
    let auto_path = data_root.join(schemas::AUTOMATION_DB_NAME);
    let auto_conn = db::db_connect(&auto_path.to_string_lossy())?;
    auto_conn.execute_batch(schemas::CRON_DB_SCHEMA)?;
    auto_conn.execute_batch(schemas::REFLEX_DB_SCHEMA)?;

    migrate_table(&data_root, "cron.db", &auto_conn, "cron_jobs")?;
    migrate_table(&data_root, "reflex.db", &auto_conn, "reflexes")?;

    // Cleanup legacy and backup files
    let legacy = [
        "health.db",
        "policy.db",
        "feedback.db",
        "archive.db",
        "knowledge.db",
        "federation.db",
        "decisions.db",
        "aptitude.db",
        "cron.db",
        "reflex.db",
    ];
    for f in legacy {
        let p = data_root.join(f);
        if p.exists() {
            let _ = fs::remove_file(&p);
        }
        let bak = data_root.join(format!("{f}.bak"));
        if bak.exists() {
            let _ = fs::remove_file(&bak);
        }
    }

    Ok(())
}

/// Move the four historical bins and the remaining legacy SQLite stores into
/// one local datastore. This migration deliberately copies into a fully
/// initialized target first, then removes source files only after every copy
/// succeeds. It is safe to rerun because all inserts are idempotent.
fn migrate_consolidate_single_datastore(decapod_root: &Path) -> Result<(), error::DecapodError> {
    let data_root = decapod_root.join("data");
    if !data_root.exists() {
        return Ok(());
    }

    let target_path = data_root.join(schemas::LOCAL_DB_NAME);
    let target = db::db_connect(&target_path.to_string_lossy())?;
    // Capture once so a concurrent old writer cannot cause this invocation to
    // import or remove an input initially classified as an inert placeholder.
    let preserve_empty_todo = inert_legacy_todo_placeholder(&data_root);
    // Every non-inert TODO artifact is uncertain beside journaled authority.
    // Do not open SQLite to infer that an unknown source is safe to discard.
    if !preserve_empty_todo && legacy_database_artifact_exists(&data_root, schemas::TODO_DB_NAME) {
        crate::core::todo::refuse_task_journal_migration(
            &target,
            "legacy task database consolidation",
        )?;
    }
    initialize_single_datastore_schema(&target)?;
    // Import legacy append-only logs before removing legacy SQLite stores.
    // The source JSONL files remain untouched as an operator-visible archive.
    events::import_legacy_jsonl(&data_root, &target)?;

    let sources = [
        (
            schemas::GOVERNANCE_DB_NAME,
            &[
                "claims",
                "proof_events",
                "health_cache",
                "approvals",
                "feedback",
                "archives",
                "obligations",
                "obligation_edges",
            ][..],
        ),
        (
            schemas::MEMORY_DB_NAME,
            &[
                "nodes",
                "sources",
                "edges",
                "federation_events",
                "knowledge",
                "sessions",
                "decisions",
                "preferences",
                "patterns",
                "observations",
                "consolidations",
                "agent_prompts",
            ][..],
        ),
        (schemas::AUTOMATION_DB_NAME, &["cron_jobs", "reflexes"][..]),
        (
            schemas::TODO_DB_NAME,
            &[
                "tasks",
                "task_events",
                "task_verification",
                "categories",
                "agent_category_claims",
                "agent_presence",
                "agent_trust",
                "risk_zones",
                "task_owners",
                "task_dependencies",
                "agent_expertise",
            ][..],
        ),
        (schemas::LCM_DB_NAME, &["originals_index", "summaries"][..]),
        ("knowledge.db", &["knowledge"][..]),
        (
            schemas::FEDERATION_DB_NAME,
            &["nodes", "sources", "edges", "federation_events"][..],
        ),
        (schemas::DECIDE_DB_NAME, &["sessions", "decisions"][..]),
        (
            schemas::APTITUDE_DB_NAME,
            &[
                "preferences",
                "patterns",
                "observations",
                "consolidations",
                "agent_prompts",
            ][..],
        ),
        (schemas::CRON_DB_NAME, &["cron_jobs"][..]),
        (schemas::REFLEX_DB_NAME, &["reflexes"][..]),
        (
            schemas::HEALTH_DB_NAME,
            &["claims", "proof_events", "health_cache"][..],
        ),
        (schemas::POLICY_DB_NAME, &["approvals"][..]),
        (schemas::FEEDBACK_DB_NAME, &["feedback"][..]),
        (schemas::ARCHIVE_DB_NAME, &["archives"][..]),
        ("broker_dedupe.db", &["request_dedupe"][..]),
        ("broker.dedupe.db", &["request_dedupe"][..]),
    ];

    for (source_name, tables) in sources {
        if source_name == schemas::TODO_DB_NAME && preserve_empty_todo {
            continue;
        }
        if source_name == schemas::LOCAL_DB_NAME {
            continue;
        }
        let source_path = data_root.join(source_name);
        if !source_path.exists() {
            continue;
        }
        for table in tables {
            migrate_table(&data_root, source_name, &target, table)?;
        }
        migrate_legacy_meta(&data_root, source_name, &target)?;
    }
    migrate_task_events_to_canonical_stream(&target)?;

    for name in LEGACY_LOCAL_DATABASES {
        if *name == schemas::TODO_DB_NAME && preserve_empty_todo {
            continue;
        }
        let path = data_root.join(name);
        if path.exists() {
            fs::remove_file(&path).map_err(error::DecapodError::IoError)?;
        }
        for suffix in ["-wal", "-shm"] {
            let sidecar = data_root.join(format!("{name}{suffix}"));
            if sidecar.exists() {
                fs::remove_file(sidecar).map_err(error::DecapodError::IoError)?;
            }
        }
    }
    Ok(())
}

fn migrate_task_events_to_canonical_stream(target: &Connection) -> Result<(), error::DecapodError> {
    if !table_exists(target, "task_events")? || !table_exists(target, "todo_events")? {
        return Ok(());
    }
    let populated: bool =
        target.query_row("SELECT EXISTS(SELECT 1 FROM task_events)", [], |r| r.get(0))?;
    if populated {
        crate::core::todo::refuse_task_journal_migration(target, "legacy task event import")?;
    }
    let mut stmt = target.prepare(
        "SELECT event_id, ts, event_type, task_id, payload, actor
         FROM task_events ORDER BY seq ASC, ts ASC, event_id ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, Option<String>>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, String>(5)?,
        ))
    })?;
    let mut events_to_copy = Vec::new();
    for row in rows {
        let (event_id, ts, event_type, task_id, payload, actor) = row?;
        events_to_copy.push(serde_json::json!({
            "event_id": event_id,
            "ts": ts,
            "event_type": event_type,
            "task_id": task_id,
            "payload": serde_json::from_str::<Value>(&payload).unwrap_or(Value::String(payload)),
            "actor": actor,
        }));
    }
    drop(stmt);
    for event in events_to_copy {
        events::append_on_conn(target, events::TODO, &event)?;
    }
    Ok(())
}

fn initialize_single_datastore_schema(conn: &Connection) -> Result<(), error::DecapodError> {
    crate::core::todo::guard_task_schema_initialization(conn)?;
    // Consolidated surface (#1126–#1131): one events table, agents row, node_edges,
    // task_tags; empty tables no longer bootstrapped by default.
    for schema in [
        schemas::HEALTH_DB_SCHEMA_CLAIMS,
        schemas::HEALTH_DB_SCHEMA_PROOF_EVENTS,
        schemas::POLICY_DB_SCHEMA_APPROVALS,
        schemas::FEEDBACK_DB_SCHEMA,
        schemas::ARCHIVE_DB_SCHEMA,
        schemas::GOVERNANCE_DB_SCHEMA_OBLIGATIONS,
        schemas::GOVERNANCE_DB_SCHEMA_OBLIGATION_EDGES,
        schemas::MEMORY_DB_SCHEMA_META,
        schemas::MEMORY_DB_SCHEMA_NODES,
        schemas::MEMORY_DB_SCHEMA_NODE_EDGES,
        schemas::DECIDE_DB_SCHEMA_SESSIONS,
        schemas::DECIDE_DB_SCHEMA_DECISIONS,
        schemas::TODO_DB_SCHEMA_META,
        schemas::TODO_DB_SCHEMA_TASKS,
        schemas::TODO_DB_SCHEMA_TASK_VERIFICATION,
        schemas::TODO_DB_SCHEMA_TASK_TAGS,
        schemas::TODO_DB_SCHEMA_CATEGORIES,
        schemas::TODO_DB_SCHEMA_RISK_ZONES,
        schemas::TODO_DB_SCHEMA_TASK_OWNERS,
        schemas::TODO_DB_SCHEMA_TASK_DEPENDENCIES,
        schemas::AGENTS_TABLE_SCHEMA,
        schemas::KNOWLEDGE_DB_SCHEMA,
        schemas::APTITUDE_DB_SCHEMA_PREFERENCES,
        schemas::APTITUDE_DB_SCHEMA_AGENT_PROMPTS,
    ] {
        conn.execute_batch(schema)?;
    }
    for index in [
        schemas::POLICY_DB_SCHEMA_INDEX,
        schemas::HEALTH_DB_SCHEMA_INDEX_PROOF_CLAIM,
        schemas::MEMORY_DB_INDEX_NODES_TYPE,
        schemas::MEMORY_DB_INDEX_NODES_STATUS,
        schemas::MEMORY_DB_INDEX_NODES_SCOPE,
        schemas::MEMORY_DB_INDEX_NODES_PRIORITY,
        schemas::MEMORY_DB_INDEX_NODES_UPDATED,
        schemas::DECIDE_DB_INDEX_DECISIONS_SESSION,
        schemas::DECIDE_DB_INDEX_DECISIONS_TREE,
        schemas::DECIDE_DB_INDEX_SESSIONS_TREE,
        schemas::DECIDE_DB_INDEX_SESSIONS_STATUS,
        schemas::TODO_DB_SCHEMA_INDEX_STATUS,
        schemas::TODO_DB_SCHEMA_INDEX_SCOPE,
        schemas::TODO_DB_SCHEMA_INDEX_DIR,
        schemas::TODO_DB_SCHEMA_INDEX_HASH,
        schemas::TODO_DB_SCHEMA_INDEX_VERIFICATION_STATUS,
        schemas::TODO_DB_SCHEMA_INDEX_TASK_DEPS_DEPENDS_ON,
        schemas::APTITUDE_DB_SCHEMA_INDEX_PREF_KEY,
        schemas::APTITUDE_DB_SCHEMA_INDEX_PREF_ACCESS,
        schemas::APTITUDE_DB_SCHEMA_INDEX_PROMPT_CONTEXT,
    ] {
        conn.execute_batch(index)?;
    }
    events::ensure_tables(conn)?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS request_dedupe (
            request_id TEXT PRIMARY KEY,
            payload_hash TEXT NOT NULL,
            status TEXT NOT NULL,
            commit_marker TEXT,
            result_envelope TEXT NOT NULL,
            retry_after_ms_hint INTEGER,
            created_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_request_dedupe_created_at ON request_dedupe(created_at);",
    )?;
    Ok(())
}

/// Schema fold for #1126–#1131: unified events, agents, node_edges, task_tags, patterns in meta.
fn migrate_schema_fold_v001(decapod_root: &Path) -> Result<(), error::DecapodError> {
    let data_root = decapod_root.join("data");
    let db_path = data_root.join(schemas::LOCAL_DB_NAME);
    if !db_path.exists() {
        return Ok(());
    }
    let conn = db::db_connect(&db_path.to_string_lossy())?;
    // Fail before any fold side effect if task schema repair would invalidate
    // an existing checkpoint. Unchanged current schemas remain valid no-ops.
    crate::core::todo::guard_task_schema_initialization(&conn)?;
    // Events unification + historical stream table drop.
    events::ensure_tables(&conn)?;

    // Agents table (#1129)
    conn.execute_batch(schemas::AGENTS_TABLE_SCHEMA)?;
    if table_exists(&conn, "agent_presence")? {
        conn.execute(
            "INSERT OR IGNORE INTO agents(agent_id, last_seen, status, updated_at, trust_level, expertise_json, category_claims_json)
             SELECT agent_id, last_seen, status, updated_at, 'basic', '[]', '[]' FROM agent_presence",
            [],
        )?;
    }
    if table_exists(&conn, "agent_trust")? {
        conn.execute(
            "UPDATE agents SET
               trust_level = COALESCE((SELECT trust_level FROM agent_trust t WHERE t.agent_id = agents.agent_id), trust_level),
               trust_granted_at = (SELECT granted_at FROM agent_trust t WHERE t.agent_id = agents.agent_id),
               trust_granted_by = COALESCE((SELECT granted_by FROM agent_trust t WHERE t.agent_id = agents.agent_id), trust_granted_by)
             WHERE EXISTS (SELECT 1 FROM agent_trust t WHERE t.agent_id = agents.agent_id)",
            [],
        )?;
        conn.execute(
            "INSERT OR IGNORE INTO agents(agent_id, trust_level, trust_granted_at, trust_granted_by, last_seen, status, expertise_json, category_claims_json, updated_at)
             SELECT agent_id, trust_level, granted_at, granted_by, NULL, 'active', '[]', '[]', COALESCE(granted_at, '')
             FROM agent_trust",
            [],
        )?;
    }
    if table_exists(&conn, "agent_expertise")? {
        let mut stmt = conn.prepare(
            "SELECT agent_id, id, category, expertise_level, claimed_at, updated_at FROM agent_expertise ORDER BY agent_id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
            ))
        })?;
        let mut by_agent: std::collections::BTreeMap<String, Vec<serde_json::Value>> =
            std::collections::BTreeMap::new();
        for row in rows {
            let (agent_id, id, category, level, claimed_at, updated_at) = row?;
            by_agent
                .entry(agent_id)
                .or_default()
                .push(serde_json::json!({
                    "id": id,
                    "category": category,
                    "level": level,
                    "claimed_at": claimed_at,
                    "updated_at": updated_at,
                }));
        }
        for (agent_id, entries) in by_agent {
            let json = serde_json::to_string(&entries).unwrap_or_else(|_| "[]".into());
            conn.execute(
                "INSERT INTO agents(agent_id, trust_level, expertise_json, category_claims_json, updated_at, status)
                 VALUES(?1, 'basic', ?2, '[]', '', 'active')
                 ON CONFLICT(agent_id) DO UPDATE SET expertise_json = excluded.expertise_json",
                crate::core::db::params![agent_id, json],
            )?;
        }
    }
    if table_exists(&conn, "agent_category_claims")? {
        let mut stmt = conn.prepare(
            "SELECT agent_id, id, category, claimed_at, updated_at FROM agent_category_claims ORDER BY agent_id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
            ))
        })?;
        let mut by_agent: std::collections::BTreeMap<String, Vec<serde_json::Value>> =
            std::collections::BTreeMap::new();
        for row in rows {
            let (agent_id, id, category, claimed_at, updated_at) = row?;
            by_agent
                .entry(agent_id)
                .or_default()
                .push(serde_json::json!({
                    "id": id,
                    "category": category,
                    "claimed_at": claimed_at,
                    "updated_at": updated_at,
                }));
        }
        for (agent_id, entries) in by_agent {
            let json = serde_json::to_string(&entries).unwrap_or_else(|_| "[]".into());
            conn.execute(
                "INSERT INTO agents(agent_id, trust_level, expertise_json, category_claims_json, updated_at, status)
                 VALUES(?1, 'basic', '[]', ?2, '', 'active')
                 ON CONFLICT(agent_id) DO UPDATE SET category_claims_json = excluded.category_claims_json",
                crate::core::db::params![agent_id, json],
            )?;
        }
    }
    for table in [
        "agent_presence",
        "agent_trust",
        "agent_expertise",
        "agent_category_claims",
    ] {
        if table_exists(&conn, table)? {
            conn.execute(&format!("DROP TABLE IF EXISTS {table}"), [])?;
        }
    }

    // Knowledge graph: edges → node_edges; sources → node_edges edge_type='source' (#1128)
    conn.execute_batch(schemas::MEMORY_DB_SCHEMA_NODE_EDGES)?;
    if table_exists(&conn, "edges")? {
        conn.execute(
            "INSERT OR IGNORE INTO node_edges(id, source_id, target_id, edge_type, metadata, created_at, actor)
             SELECT id, source_id, target_id, edge_type, '{}', created_at, COALESCE(actor, 'decapod') FROM edges",
            [],
        )?;
        conn.execute("DROP TABLE IF EXISTS edges", [])?;
    }
    if table_exists(&conn, "sources")? {
        conn.execute(
            "INSERT OR IGNORE INTO node_edges(id, source_id, target_id, edge_type, metadata, created_at, actor)
             SELECT id, node_id, node_id, 'source',
                    json_object('source', source),
                    created_at, 'decapod'
             FROM sources",
            [],
        )?;
        conn.execute("DROP TABLE IF EXISTS sources", [])?;
    }
    // Empty graph satellites superseded by nodes + node_edges (keep originals_index for LCM)
    if table_exists(&conn, "summaries")? {
        conn.execute("DROP TABLE IF EXISTS summaries", [])?;
    }

    // Task tags (#1130) — dual-write path; denormalized columns remain for one release
    conn.execute_batch(schemas::TODO_DB_SCHEMA_TASK_TAGS)?;
    if !crate::core::todo::has_task_journal(&conn)?
        && table_exists(&conn, "tasks")?
        && table_has_column(&conn, "tasks", "tags")?
    {
        let mut stmt =
            conn.prepare("SELECT id, tags FROM tasks WHERE tags IS NOT NULL AND tags != ''")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (id, tags) = row?;
            for tag in tags.split([',', ' ']) {
                let tag = tag.trim();
                if tag.is_empty() {
                    continue;
                }
                conn.execute(
                    "INSERT OR IGNORE INTO task_tags(task_id, tag) VALUES(?1, ?2)",
                    crate::core::db::params![id, tag],
                )?;
            }
        }
    }

    // Patterns → meta (#1131)
    if table_exists(&conn, "patterns")? {
        let mut stmt = conn.prepare(
            "SELECT id, name, category, regex_pattern, preference_category, preference_key, description, created_at FROM patterns",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, String>(7)?,
            ))
        })?;
        for row in rows {
            let (id, name, category, regex, pref_cat, pref_key, desc, created) = row?;
            let value = serde_json::json!({
                "id": id,
                "name": name,
                "category": category,
                "regex_pattern": regex,
                "preference_category": pref_cat,
                "preference_key": pref_key,
                "description": desc,
                "created_at": created,
            });
            conn.execute(
                "INSERT OR REPLACE INTO meta(namespace, key, value) VALUES('aptitude', ?1, ?2)",
                crate::core::db::params![format!("pattern:{name}"), value.to_string()],
            )?;
        }
        conn.execute("DROP TABLE IF EXISTS patterns", [])?;
    }

    // Drop empty / consolidated-away tables (#1126). Plugins that still expose
    // CLI surfaces recreate their tables lazily on first use.
    for table in [
        // consolidated event streams
        "task_events",
        "federation_events",
        "broker_events",
        "todo_events",
        "external_actions_events",
        "traces_events",
        "verification_events",
        // note: do not drop health `proof_events` (claim proofs); it is not a stream table
        "knowledge_events",
        "lcm_events",
        "map_events",
        "watcher_events",
        // empty aptitude satellites (patterns already folded)
        "consolidations",
        "observations",
        // empty cache / graph satellites (originals_index stays for LCM)
        "summaries",
        "health_cache",
        // `knowledge` stays: plugin surface still writes entries; graph is nodes+node_edges.
    ] {
        let _ = conn.execute(&format!("DROP TABLE IF EXISTS {table}"), []);
    }

    // Ensure consolidated schema present for new code paths.
    initialize_single_datastore_schema(&conn)?;
    Ok(())
}

fn migrate_legacy_meta(
    data_root: &Path,
    source_name: &str,
    target: &Connection,
) -> Result<(), error::DecapodError> {
    let source_path = data_root.join(source_name);
    let source = db::db_connect(&source_path.to_string_lossy())?;
    if !table_exists(&source, "meta")? {
        return Ok(());
    }
    let namespace = match source_name {
        schemas::TODO_DB_NAME => schemas::TODO_META_NAMESPACE,
        schemas::LCM_DB_NAME => schemas::LCM_META_NAMESPACE,
        schemas::FEDERATION_DB_NAME => schemas::FEDERATION_META_NAMESPACE,
        _ => schemas::MEMORY_META_NAMESPACE,
    };
    let has_namespace = table_has_column(&source, "meta", "namespace")?;
    if has_namespace {
        let mut stmt = source.prepare("SELECT namespace, key, value FROM meta")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        for row in rows {
            let (row_namespace, key, value) = row?;
            target.execute(
                "INSERT OR IGNORE INTO meta(namespace, key, value) VALUES(?1, ?2, ?3)",
                crate::core::db::params![row_namespace, key, value],
            )?;
        }
    } else {
        let mut stmt = source.prepare("SELECT key, value FROM meta")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (key, value) = row?;
            target.execute(
                "INSERT OR IGNORE INTO meta(namespace, key, value) VALUES(?1, ?2, ?3)",
                crate::core::db::params![namespace, key, value],
            )?;
        }
    }
    Ok(())
}

fn is_typed_todo_id(id: &str) -> bool {
    let mut parts = id.split('_');
    let Some(prefix) = parts.next() else {
        return false;
    };
    let Some(suffix) = parts.next() else {
        return false;
    };
    if parts.next().is_some() {
        return false;
    }
    prefix.len() == 4
        && prefix.chars().all(|c| c.is_ascii_lowercase())
        && suffix.len() == 16
        && suffix.chars().all(|c| c.is_ascii_alphanumeric())
}

fn typed_todo_type(category: &str, title: &str, old_id: &str) -> &'static str {
    let c = category.to_ascii_lowercase();
    let t = title.to_ascii_lowercase();
    let all = format!("{c} {t} {old_id}").to_ascii_lowercase();
    if c.contains("test") || all.contains("test") {
        "test"
    } else if c.contains("doc") || all.contains("readme") || all.contains("doc") {
        "docs"
    } else if c.contains("bug") || all.contains("fix") || all.contains("bug") {
        "bugs"
    } else if c.contains("sec") || all.contains("security") || all.contains("auth") {
        "secu"
    } else if c.contains("perf") || all.contains("perf") {
        "perf"
    } else if c.contains("infra") || all.contains("infra") || all.contains("deploy") {
        "infr"
    } else if c.contains("backend") || c == "database" || all.contains("server") {
        "bend"
    } else if c.contains("frontend") || all.contains("ui") || all.contains("web") {
        "fend"
    } else if c == "ci" || all.contains("ci") || all.contains("pipeline") {
        "cicd"
    } else if c.contains("refactor") || all.contains("cleanup") {
        "reft"
    } else if c.contains("tool") || all.contains("cli") {
        "tool"
    } else if c.contains("feature") || all.contains("feature") || all.contains("implement") {
        "feat"
    } else {
        "arch"
    }
}

fn typed_todo_suffix(seed: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(seed.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(16);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
        if out.len() >= 16 {
            out.truncate(16);
            break;
        }
    }
    out
}

fn rewrite_csv_task_ids(csv: &str, id_map: &HashMap<String, String>) -> String {
    let mut changed = false;
    let mut mapped = Vec::new();
    for part in csv.split(',') {
        let token = part.trim();
        if token.is_empty() {
            continue;
        }
        if let Some(new_id) = id_map.get(token) {
            changed = true;
            mapped.push(new_id.clone());
        } else {
            mapped.push(token.to_string());
        }
    }
    if changed {
        mapped.join(",")
    } else {
        csv.to_string()
    }
}

fn rewrite_json_task_ids(value: &mut Value, id_map: &HashMap<String, String>) {
    match value {
        Value::String(s) => {
            if let Some(mapped) = id_map.get(s) {
                *s = mapped.clone();
            } else if s.contains(',') {
                *s = rewrite_csv_task_ids(s, id_map);
            }
        }
        Value::Array(items) => {
            for item in items {
                rewrite_json_task_ids(item, id_map);
            }
        }
        Value::Object(obj) => {
            for v in obj.values_mut() {
                rewrite_json_task_ids(v, id_map);
            }
        }
        _ => {}
    }
}

fn table_has_column(
    conn: &Connection,
    table: &str,
    column: &str,
) -> Result<bool, error::DecapodError> {
    Ok(conn.has_column(table, column)?)
}

fn table_exists(conn: &Connection, table: &str) -> Result<bool, error::DecapodError> {
    Ok(conn.has_table(table)?)
}

fn migrate_todo_ids_to_typed_format(decapod_root: &Path) -> Result<(), error::DecapodError> {
    let data_root = decapod_root.join("data");
    let todo_db = data_root.join(schemas::LOCAL_DB_NAME);
    if !todo_db.exists() {
        return Ok(());
    }

    let conn = db::db_connect(&todo_db.to_string_lossy())?;
    let tasks_exists = table_exists(&conn, "tasks")?;
    if !tasks_exists {
        return Ok(());
    }

    let mut existing_ids = HashSet::new();
    let mut legacy_rows = Vec::new();
    {
        let has_category = table_has_column(&conn, "tasks", "category")?;
        let has_title = table_has_column(&conn, "tasks", "title")?;
        let select_sql = match (has_category, has_title) {
            (true, true) => "SELECT id, category, title FROM tasks ORDER BY created_at, id",
            (true, false) => "SELECT id, category, '' as title FROM tasks ORDER BY created_at, id",
            (false, true) => "SELECT id, '' as category, title FROM tasks ORDER BY created_at, id",
            (false, false) => {
                "SELECT id, '' as category, '' as title FROM tasks ORDER BY created_at, id"
            }
        };
        let mut stmt = conn
            .prepare(select_sql)
            .map_err(error::DecapodError::StorageError)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1).unwrap_or_default(),
                    row.get::<_, String>(2).unwrap_or_default(),
                ))
            })
            .map_err(error::DecapodError::StorageError)?;
        for row in rows {
            let (id, category, title) = row.map_err(error::DecapodError::StorageError)?;
            existing_ids.insert(id.clone());
            if !is_typed_todo_id(&id) {
                legacy_rows.push((id, category, title));
            }
        }
    }
    if legacy_rows.is_empty() {
        return Ok(());
    }
    crate::core::todo::refuse_task_journal_migration(&conn, "legacy task ID repair")?;

    let mut id_map: HashMap<String, String> = HashMap::new();
    for (old_id, category, title) in legacy_rows {
        let task_type = typed_todo_type(&category, &title, &old_id);
        let mut attempt = 0usize;
        loop {
            let seed = if attempt == 0 {
                old_id.clone()
            } else {
                format!("{old_id}:{attempt}")
            };
            let candidate = format!("{}_{}", task_type, typed_todo_suffix(&seed));
            if candidate == old_id {
                id_map.insert(old_id.clone(), candidate);
                break;
            }
            if !existing_ids.contains(&candidate) && !id_map.values().any(|v| v == &candidate) {
                id_map.insert(old_id.clone(), candidate.clone());
                existing_ids.insert(candidate);
                break;
            }
            attempt += 1;
        }
    }

    let sql = include_str!("sql/todo_task_id_v15_migration.sql");
    let tx = conn
        .transaction()
        .map_err(error::DecapodError::StorageError)?;

    tx.execute(
        "CREATE TEMP TABLE task_id_migration_map(
            old_id TEXT PRIMARY KEY,
            new_id TEXT NOT NULL UNIQUE
        )",
        [],
    )
    .map_err(error::DecapodError::StorageError)?;
    for (old_id, new_id) in &id_map {
        tx.execute(
            "INSERT INTO task_id_migration_map(old_id, new_id) VALUES(?1, ?2)",
            [old_id, new_id],
        )
        .map_err(error::DecapodError::StorageError)?;
    }

    let full_schema_compatible = table_has_column(&tx, "tasks", "parent_task_id")?
        && table_exists(&tx, "task_verification")?
        && table_has_column(&tx, "task_verification", "todo_id")?
        && table_exists(&tx, "task_owners")?
        && table_has_column(&tx, "task_owners", "task_id")?
        && table_exists(&tx, "task_dependencies")?
        && table_has_column(&tx, "task_dependencies", "task_id")?
        && table_has_column(&tx, "task_dependencies", "depends_on_task_id")?
        && table_exists(&tx, "task_events")?
        && table_has_column(&tx, "task_events", "task_id")?;

    if full_schema_compatible {
        tx.execute_batch(sql)
            .map_err(error::DecapodError::StorageError)?;
    } else {
        let run_if = |cond: bool, statement: &str| -> Result<(), error::DecapodError> {
            if cond {
                tx.execute(statement, [])
                    .map_err(error::DecapodError::StorageError)?;
            }
            Ok(())
        };
        run_if(
            table_has_column(&tx, "tasks", "parent_task_id")?,
            "UPDATE tasks
             SET parent_task_id = (
                 SELECT m.new_id FROM task_id_migration_map m WHERE m.old_id = tasks.parent_task_id
             )
             WHERE parent_task_id IN (SELECT old_id FROM task_id_migration_map)",
        )?;
        run_if(
            table_exists(&tx, "task_verification")?
                && table_has_column(&tx, "task_verification", "todo_id")?,
            "UPDATE task_verification
             SET todo_id = (
                 SELECT m.new_id FROM task_id_migration_map m WHERE m.old_id = task_verification.todo_id
             )
             WHERE todo_id IN (SELECT old_id FROM task_id_migration_map)",
        )?;
        run_if(
            table_exists(&tx, "task_owners")? && table_has_column(&tx, "task_owners", "task_id")?,
            "UPDATE task_owners
             SET task_id = (
                 SELECT m.new_id FROM task_id_migration_map m WHERE m.old_id = task_owners.task_id
             )
             WHERE task_id IN (SELECT old_id FROM task_id_migration_map)",
        )?;
        run_if(
            table_exists(&tx, "task_dependencies")?
                && table_has_column(&tx, "task_dependencies", "task_id")?,
            "UPDATE task_dependencies
             SET task_id = (
                 SELECT m.new_id FROM task_id_migration_map m WHERE m.old_id = task_dependencies.task_id
             )
             WHERE task_id IN (SELECT old_id FROM task_id_migration_map)",
        )?;
        run_if(
            table_exists(&tx, "task_dependencies")?
                && table_has_column(&tx, "task_dependencies", "depends_on_task_id")?,
            "UPDATE task_dependencies
             SET depends_on_task_id = (
                 SELECT m.new_id FROM task_id_migration_map m WHERE m.old_id = task_dependencies.depends_on_task_id
             )
             WHERE depends_on_task_id IN (SELECT old_id FROM task_id_migration_map)",
        )?;
        run_if(
            table_exists(&tx, "task_events")? && table_has_column(&tx, "task_events", "task_id")?,
            "UPDATE task_events
             SET task_id = (
                 SELECT m.new_id FROM task_id_migration_map m WHERE m.old_id = task_events.task_id
             )
             WHERE task_id IN (SELECT old_id FROM task_id_migration_map)",
        )?;
        tx.execute(
            "UPDATE tasks
             SET id = (
                 SELECT m.new_id FROM task_id_migration_map m WHERE m.old_id = tasks.id
             )
             WHERE id IN (SELECT old_id FROM task_id_migration_map)",
            [],
        )
        .map_err(error::DecapodError::StorageError)?;
    }

    {
        let has_depends_on = table_has_column(&tx, "tasks", "depends_on")?;
        let has_blocks = table_has_column(&tx, "tasks", "blocks")?;
        let select_sql = match (has_depends_on, has_blocks) {
            (true, true) => "SELECT id, depends_on, blocks FROM tasks",
            (true, false) => "SELECT id, depends_on, '' as blocks FROM tasks",
            (false, true) => "SELECT id, '' as depends_on, blocks FROM tasks",
            (false, false) => "SELECT id, '' as depends_on, '' as blocks FROM tasks",
        };
        let mut stmt = tx
            .prepare(select_sql)
            .map_err(error::DecapodError::StorageError)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1).unwrap_or_default(),
                    row.get::<_, String>(2).unwrap_or_default(),
                ))
            })
            .map_err(error::DecapodError::StorageError)?;
        let mut rewrites = Vec::new();
        for row in rows {
            let (task_id, depends_on, blocks) = row.map_err(error::DecapodError::StorageError)?;
            let next_depends = rewrite_csv_task_ids(&depends_on, &id_map);
            let next_blocks = rewrite_csv_task_ids(&blocks, &id_map);
            if next_depends != depends_on || next_blocks != blocks {
                rewrites.push((task_id, next_depends, next_blocks));
            }
        }
        drop(stmt);
        if has_depends_on || has_blocks {
            for (task_id, depends_on, blocks) in rewrites {
                match (has_depends_on, has_blocks) {
                    (true, true) => {
                        tx.execute(
                            "UPDATE tasks SET depends_on = ?1, blocks = ?2 WHERE id = ?3",
                            crate::core::db::params![depends_on, blocks, task_id],
                        )
                        .map_err(error::DecapodError::StorageError)?;
                    }
                    (true, false) => {
                        tx.execute(
                            "UPDATE tasks SET depends_on = ?1 WHERE id = ?2",
                            crate::core::db::params![depends_on, task_id],
                        )
                        .map_err(error::DecapodError::StorageError)?;
                    }
                    (false, true) => {
                        tx.execute(
                            "UPDATE tasks SET blocks = ?1 WHERE id = ?2",
                            crate::core::db::params![blocks, task_id],
                        )
                        .map_err(error::DecapodError::StorageError)?;
                    }
                    (false, false) => {}
                }
            }
        }
    }

    if table_has_column(&tx, "tasks", "hash")? {
        tx.execute(
            "UPDATE tasks
             SET hash = lower(substr(id, instr(id, '_') + 1, 6))
             WHERE instr(id, '_') > 0",
            [],
        )
        .map_err(error::DecapodError::StorageError)?;
    }

    if table_exists(&tx, "task_events")? && table_has_column(&tx, "task_events", "payload")? {
        let mut stmt = tx
            .prepare("SELECT event_id, payload FROM task_events")
            .map_err(error::DecapodError::StorageError)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(error::DecapodError::StorageError)?;
        let mut payload_rewrites = Vec::new();
        for row in rows {
            let (event_id, payload_raw) = row.map_err(error::DecapodError::StorageError)?;
            if let Ok(mut payload_json) = serde_json::from_str::<Value>(&payload_raw) {
                rewrite_json_task_ids(&mut payload_json, &id_map);
                if let Ok(next_raw) = serde_json::to_string(&payload_json)
                    && next_raw != payload_raw
                {
                    payload_rewrites.push((event_id, next_raw));
                }
            }
        }
        drop(stmt);
        for (event_id, payload) in payload_rewrites {
            tx.execute(
                "UPDATE task_events SET payload = ?1 WHERE event_id = ?2",
                crate::core::db::params![payload, event_id],
            )
            .map_err(error::DecapodError::StorageError)?;
        }
    }

    tx.commit().map_err(error::DecapodError::StorageError)?;
    // Legacy JSONL is an immutable migration input. The consolidated event
    // table is the rewrite target; never rewrite the archive in place.
    if table_exists(&conn, "todo_events")? {
        let mut stmt = conn
            .prepare("SELECT event_id, payload FROM todo_events")
            .map_err(error::DecapodError::StorageError)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(error::DecapodError::StorageError)?;
        let mut updates = Vec::new();
        for row in rows {
            let (event_id, raw) = row.map_err(error::DecapodError::StorageError)?;
            if let Ok(mut value) = serde_json::from_str::<Value>(&raw) {
                rewrite_json_task_ids(&mut value, &id_map);
                let next = serde_json::to_string(&value)
                    .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?;
                if next != raw {
                    updates.push((event_id, next));
                }
            }
        }
        drop(stmt);
        for (event_id, payload) in updates {
            conn.execute(
                "UPDATE todo_events SET payload = ?1 WHERE event_id = ?2",
                crate::core::db::params![payload, event_id],
            )?;
        }
    }

    Ok(())
}

fn migrate_todo_one_shot_column(decapod_root: &Path) -> Result<(), error::DecapodError> {
    let data_root = decapod_root.join("data");
    let todo_db = data_root.join(schemas::LOCAL_DB_NAME);
    if !todo_db.exists() {
        return Ok(());
    }

    let conn = db::db_connect(&todo_db.to_string_lossy())?;
    let tasks_exists = table_exists(&conn, "tasks")?;
    if !tasks_exists {
        return Ok(());
    }

    let has_one_shot = table_has_column(&conn, "tasks", "one_shot")?;
    if !has_one_shot {
        crate::core::todo::refuse_task_journal_migration(&conn, "task one-shot schema repair")?;
        conn.execute(
            "ALTER TABLE tasks ADD COLUMN one_shot INTEGER DEFAULT 0",
            [],
        )
        .map_err(error::DecapodError::StorageError)?;
    }

    Ok(())
}

fn migrate_table(
    data_root: &Path,
    source_db: &str,
    target_conn: &Connection,
    table: &str,
) -> Result<(), error::DecapodError> {
    let source_path = data_root.join(source_db);
    if !source_path.exists() {
        return Ok(());
    }
    let source_conn = db::db_connect(&source_path.to_string_lossy())?;
    if !source_conn.has_table(table)? || !target_conn.has_table(table)? {
        return Ok(());
    }
    if matches!(
        table,
        "tasks"
            | "task_events"
            | "task_verification"
            | "task_owners"
            | "task_dependencies"
            | "task_tags"
    ) {
        // Table names here are the migration owner's fixed identifiers.
        let populated: bool = source_conn.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM \"{table}\")"),
            [],
            |r| r.get(0),
        )?;
        if populated {
            crate::core::todo::refuse_task_journal_migration(
                target_conn,
                "legacy task table import",
            )?;
        }
    }
    let source_columns = source_conn.columns(table)?;
    let target_columns = target_conn.columns(table)?;
    let columns: Vec<String> = target_columns
        .into_iter()
        .filter(|column| source_columns.iter().any(|source| source == column))
        .collect();
    if columns.is_empty() {
        return Ok(());
    }

    let quoted = columns
        .iter()
        .map(|column| format!("\"{column}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let placeholders = (1..=columns.len())
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    let select_sql = format!("SELECT {quoted} FROM \"{table}\"");
    let insert_sql =
        format!("INSERT OR IGNORE INTO \"{table}\" ({quoted}) VALUES ({placeholders})");
    let mut stmt = source_conn.prepare(&select_sql)?;
    let rows = stmt.query([])?;
    let mut rows = rows;
    while let Some(row) = rows.next()? {
        target_conn.execute(
            &insert_sql,
            crate::core::db::params_from_values(row.parameters()),
        )?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../../tests/unit/core/migration_tests.rs"]
mod tests;
