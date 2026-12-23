//! Canonical append-only event streams for the local datastore.
//!
//! **Single source of truth:** `.decapod/data/decapod.db` (`events` + projection tables).
//!
//! Historical `*.jsonl` files under `.decapod/data/` are **one-shot migration inputs only**.
//! After a successful import they are moved to `.decapod/data/.retired-jsonl/` and are
//! never read again at runtime. Runtime writers must use [`append`] / [`append_on_conn`].
//!
//! Schema filename constants remain solely so migrations can discover old paths.

use crate::core::db::{Connection, OptionalExtension, params};
use crate::core::error;
use crate::core::schemas;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

pub const BROKER: &str = "broker";
/// Workspace invocation ownership receipts, separate from BrokerEvent audit payloads.
pub const WORKSPACE_LIFECYCLE: &str = "workspace_lifecycle";
/// Versioned workunit checkpoints; JSON manifests are recoverable projections.
pub const WORKUNIT: &str = "workunit";
pub const TODO: &str = "todo";
pub const FEDERATION: &str = "federation";
pub const EXTERNAL_ACTIONS: &str = "external_actions";
pub const TRACES: &str = "traces";
pub const VERIFICATION: &str = "verification";
pub const WATCHER: &str = "watcher";
pub const MAP: &str = "map";
pub const LCM: &str = "lcm";
pub const KNOWLEDGE: &str = "knowledge";
/// Assurance attestations (formerly `.decapod/managed/assurance_attestations.jsonl`).
pub const ASSURANCE: &str = "assurance";
/// Non-authoritative external SDLC observations & causal graph ingest events (#2446).
pub const OBSERVATIONS: &str = "observations";

/// Known event stream names. All streams share the single `events` table (#1127).
pub const STREAMS: &[&str] = &[
    BROKER,
    WORKSPACE_LIFECYCLE,
    WORKUNIT,
    TODO,
    FEDERATION,
    EXTERNAL_ACTIONS,
    TRACES,
    VERIFICATION,
    WATCHER,
    MAP,
    LCM,
    KNOWLEDGE,
    ASSURANCE,
    OBSERVATIONS,
];

/// Directory under `.decapod/data/` where retired JSONL migration inputs are moved.
pub const RETIRED_JSONL_DIR: &str = ".retired-jsonl";

/// Physical table name for every stream after consolidation.
pub const EVENTS_TABLE: &str = "events";

/// Dactyl materializes every result row before returning it to the facade.
/// Large audit streams therefore need keyset pagination at this boundary;
/// otherwise a validation query for `usize::MAX` becomes one unbounded read.
const QUERY_PAGE_SIZE: usize = 1024;
const MAX_SUBJECT_RECORDS: usize = 100_000;
const MAX_SUBJECT_BYTES: u64 = 32 * 1024 * 1024;
const MAX_SUBJECT_RECORD_BYTES: u64 = 8 * 1024 * 1024;

/// Historical physical table names used only by migration into `events`.
const LEGACY_STREAM_TABLES: &[(&str, &str)] = &[
    (BROKER, "broker_events"),
    (TODO, "todo_events"),
    (FEDERATION, "federation_events"),
    (EXTERNAL_ACTIONS, "external_actions_events"),
    (TRACES, "traces_events"),
    (VERIFICATION, "verification_events"),
    (WATCHER, "watcher_events"),
    (MAP, "map_events"),
    (LCM, "lcm_events"),
    (KNOWLEDGE, "knowledge_events"),
];

/// Historical on-disk JSONL basenames under `.decapod/data/` (migration discovery only).
pub const LEGACY_JSONL_FILES: &[(&str, &str)] = &[
    ("broker.events.jsonl", BROKER),
    (schemas::TODO_EVENTS_NAME, TODO),
    (schemas::FEDERATION_EVENTS_NAME, FEDERATION),
    ("external_actions.events.jsonl", EXTERNAL_ACTIONS),
    ("traces.jsonl", TRACES),
    ("traces.events.jsonl", TRACES),
    ("verification_events.jsonl", VERIFICATION),
    ("watcher.events.jsonl", WATCHER),
    (schemas::MAP_EVENTS_NAME, MAP),
    (schemas::LCM_EVENTS_NAME, LCM),
    ("knowledge.retrieval.events.jsonl", KNOWLEDGE),
    ("knowledge.decay.events.jsonl", KNOWLEDGE),
    ("knowledge.promotions.jsonl", KNOWLEDGE),
    ("knowledge.promotions.events.jsonl", KNOWLEDGE),
];

// Keep the private alias so existing call sites in this module stay short.
const LEGACY_FILES: &[(&str, &str)] = LEGACY_JSONL_FILES;

pub fn table_for_stream(stream: &str) -> Option<&'static str> {
    if STREAMS.contains(&stream) {
        Some(EVENTS_TABLE)
    } else {
        None
    }
}

pub fn is_known_stream(stream: &str) -> bool {
    STREAMS.contains(&stream)
}

fn subject_for_stream(stream: &str, event: &Value) -> (Option<String>, Option<String>) {
    match stream {
        TODO | WORKUNIT => {
            let id = event
                .get("task_id")
                .or_else(|| event.pointer("/payload/task_id"))
                .and_then(Value::as_str)
                .map(str::to_string);
            (Some("task".into()), id)
        }
        FEDERATION => {
            let id = event
                .get("node_id")
                .or_else(|| event.pointer("/payload/node_id"))
                .and_then(Value::as_str)
                .map(str::to_string);
            (Some("node".into()), id)
        }
        VERIFICATION
            if event.get("event_type").and_then(Value::as_str) == Some("validation.completed") =>
        {
            (
                Some("commit".into()),
                event
                    .get("candidate_sha")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            )
        }
        VERIFICATION
            if event.get("event_type").and_then(Value::as_str) == Some("proof.executed") =>
        {
            let claim_id = event
                .get("claim_id")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| {
                    event
                        .get("proof_name")
                        .and_then(Value::as_str)
                        .map(|name| format!("proof.{name}"))
                });
            (Some("claim".into()), claim_id)
        }
        ASSURANCE
            if event.get("event_type").and_then(Value::as_str)
                == Some("policy.transition.receipt_consumed") =>
        {
            let id = event
                .pointer("/decision_subject/transition_id")
                .or_else(|| event.get("transition_id"))
                .and_then(Value::as_str)
                .map(str::to_string);
            (Some("policy_transition".into()), id)
        }
        OBSERVATIONS => {
            let id = event
                .get("observation_id")
                .or_else(|| event.pointer("/payload/observation_id"))
                .or_else(|| event.get("subject_key"))
                .and_then(Value::as_str)
                .map(str::to_string);
            (Some("observation".into()), id)
        }
        _ => (None, None),
    }
}

pub fn canonical_db_path(root: &Path) -> PathBuf {
    root.join(schemas::LOCAL_DB_NAME)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StoredEvent {
    pub stream: String,
    pub event_id: String,
    pub ts: String,
    pub seq: u64,
    pub event_type: String,
    pub payload: Value,
    pub actor: String,
}

/// Read canonical events without exposing their current table layout to callers.
pub fn query(
    root: &Path,
    stream: &str,
    limit: usize,
) -> Result<Vec<StoredEvent>, error::DecapodError> {
    if !is_known_stream(stream) {
        return Err(error::DecapodError::ValidationError(format!(
            "unknown event stream: {stream}"
        )));
    }
    if limit == usize::MAX {
        return query_all_paged(root, stream);
    }
    let path = canonical_db_path(root);
    if !path.exists() {
        return Ok(Vec::new());
    }
    crate::core::pool::global_pool().with_read(&path, |conn| {
        crate::core::storage_compaction::check_read_compatibility(conn)?;
        let table_exists = conn.has_table("events")?;
        if !table_exists {
            return Ok(Vec::new());
        }
        let sql_limit = i64::try_from(limit.max(1)).unwrap_or(i64::MAX);
        let mut stmt = conn.prepare(
            "SELECT event_id, ts, seq, event_type, payload, actor, subject_kind, subject_id FROM events
             WHERE stream = ?1
             ORDER BY seq DESC, event_id DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![stream, sql_limit], |row| {
            let payload: String = row.get(4)?;
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, u64>(2)?,
                row.get::<_, String>(3)?,
                payload,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<String>>(7)?,
            ))
        })?;
        let mut events = Vec::new();
        for row in rows {
            let (event_id, ts, seq, event_type, payload, actor, subject_kind, subject_id) = row?;
            let payload = reconstruct_stored_payload(
                stream,
                &event_id,
                &ts,
                &event_type,
                &actor,
                subject_kind.as_deref(),
                subject_id.as_deref(),
                &payload,
            )
            .map_err(|err| {
                error::DecapodError::ValidationError(format!(
                    "invalid canonical event payload in events for {event_id}: {err}"
                ))
            })?;
            events.push(StoredEvent {
                stream: stream.to_string(),
                event_id,
                ts,
                seq,
                event_type,
                payload,
                actor,
            });
        }
        Ok(events)
    })
}

/// Read an entire stream in bounded batches while preserving [`query`]'s
/// newest-first result order. Dactyl's SQLite adapter owns a complete `Vec` for
/// each query result, so the batch size is the memory and syscall bound for
/// large audit streams (#1281).
fn query_all_paged(root: &Path, stream: &str) -> Result<Vec<StoredEvent>, error::DecapodError> {
    let path = canonical_db_path(root);
    if !path.exists() {
        return Ok(Vec::new());
    }
    crate::core::pool::global_pool().with_read(&path, |conn| query_all_on_conn(conn, stream))
}

/// Read a stream on the caller's connection so audit repair can inspect and
/// append evidence under the same write transaction, without a stale snapshot.
pub fn query_all_on_conn(
    conn: &Connection,
    stream: &str,
) -> Result<Vec<StoredEvent>, error::DecapodError> {
    if !is_known_stream(stream) {
        return Err(error::DecapodError::ValidationError(format!(
            "unknown event stream: {stream}"
        )));
    }
    crate::core::storage_compaction::check_read_compatibility(conn)?;
    if !conn.has_table("events")? {
        return Ok(Vec::new());
    }

    let mut events = Vec::new();
    let mut cursor: Option<(u64, String)> = None;
    loop {
        let (sql, query_params) = if let Some((seq, event_id)) = cursor.as_ref() {
            (
                "SELECT event_id, ts, seq, event_type, payload, actor, subject_kind, subject_id FROM events
                 WHERE stream = ?1
                   AND (seq > ?2 OR (seq = ?2 AND event_id > ?3))
                 ORDER BY seq ASC, event_id ASC LIMIT ?4",
                params![stream, *seq, event_id, QUERY_PAGE_SIZE],
            )
        } else {
            (
                "SELECT event_id, ts, seq, event_type, payload, actor, subject_kind, subject_id FROM events
                 WHERE stream = ?1
                 ORDER BY seq ASC, event_id ASC LIMIT ?2",
                params![stream, QUERY_PAGE_SIZE],
            )
        };

        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map(query_params, |row| {
            let payload: String = row.get(4)?;
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, u64>(2)?,
                row.get::<_, String>(3)?,
                payload,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<String>>(7)?,
            ))
        })?;
        let mut page = Vec::new();
        for row in rows {
            let (event_id, ts, seq, event_type, payload, actor, subject_kind, subject_id) = row?;
            let payload = reconstruct_stored_payload(
                stream,
                &event_id,
                &ts,
                &event_type,
                &actor,
                subject_kind.as_deref(),
                subject_id.as_deref(),
                &payload,
            )
            .map_err(|err| {
                error::DecapodError::ValidationError(format!(
                    "invalid canonical event payload in {event_id}: {err}"
                ))
            })?;
            page.push(StoredEvent {
                stream: stream.to_string(),
                event_id,
                ts,
                seq,
                event_type,
                payload,
                actor,
            });
        }

        let Some(last) = page.last() else {
            break;
        };
        cursor = Some((last.seq, last.event_id.clone()));
        events.extend(page);
    }

    events.reverse();
    Ok(events)
}

/// Read canonical events matching `event_types` on a stream in ascending
/// `(seq, event_id)` causal order, reconstructing compact-encoded payloads
/// without materializing unrelated events.
pub fn query_by_event_types_on_conn(
    conn: &Connection,
    stream: &str,
    event_types: &[&str],
) -> Result<Vec<StoredEvent>, error::DecapodError> {
    if !is_known_stream(stream) {
        return Err(error::DecapodError::ValidationError(format!(
            "unknown event stream: {stream}"
        )));
    }
    if event_types.is_empty() {
        return Ok(Vec::new());
    }
    crate::core::storage_compaction::check_read_compatibility(conn)?;
    if !conn.has_table(EVENTS_TABLE)? {
        return Ok(Vec::new());
    }

    let placeholders: Vec<String> = (0..event_types.len())
        .map(|idx| format!("?{}", idx + 2))
        .collect();
    let sql = format!(
        "SELECT event_id, ts, seq, event_type, payload, actor, subject_kind, subject_id
         FROM events
         WHERE stream = ?1 AND event_type IN ({})
         ORDER BY seq ASC, event_id ASC",
        placeholders.join(", ")
    );
    let mut param_values: Vec<&dyn crate::core::db::types::ToSql> =
        Vec::with_capacity(1 + event_types.len());
    param_values.push(&stream);
    for et in event_types {
        param_values.push(et);
    }

    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(param_values.as_slice(), |row| {
        let payload: String = row.get(4)?;
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, u64>(2)?,
            row.get::<_, String>(3)?,
            payload,
            row.get::<_, String>(5)?,
            row.get::<_, Option<String>>(6)?,
            row.get::<_, Option<String>>(7)?,
        ))
    })?;
    let mut events = Vec::new();
    for row in rows {
        let (event_id, ts, seq, event_type, payload, actor, subject_kind, subject_id) = row?;
        let payload = reconstruct_stored_payload(
            stream,
            &event_id,
            &ts,
            &event_type,
            &actor,
            subject_kind.as_deref(),
            subject_id.as_deref(),
            &payload,
        )
        .map_err(|err| {
            error::DecapodError::ValidationError(format!(
                "invalid canonical event payload in {event_id}: {err}"
            ))
        })?;
        events.push(StoredEvent {
            stream: stream.to_string(),
            event_id,
            ts,
            seq,
            event_type,
            payload,
            actor,
        });
    }
    Ok(events)
}

/// Read one subject's complete bounded journal in ascending causal storage order.
/// Unlike `query_all_on_conn`, this does not return newest-first results. Bounds
/// are checked before materializing payloads; overflow is an error, not a partial
/// history that a replay caller could mistake for a complete chain.
pub fn query_subject_on_conn(
    conn: &Connection,
    stream: &str,
    subject_kind: &str,
    subject_id: &str,
    limit: usize,
) -> Result<Vec<StoredEvent>, error::DecapodError> {
    let invalid = |message: &str| {
        error::DecapodError::ValidationError(format!("EVENT_SUBJECT_JOURNAL: {message}"))
    };
    if !is_known_stream(stream)
        || subject_kind.is_empty()
        || subject_id.is_empty()
        || limit == 0
        || limit > MAX_SUBJECT_RECORDS
    {
        return Err(invalid("invalid subject or record bound"));
    }
    crate::core::storage_compaction::check_read_compatibility(conn)?;
    if !conn.has_table(EVENTS_TABLE)? {
        return Ok(Vec::new());
    }
    let (count, bytes, largest): (u64, u64, u64) = conn.query_row(
        "SELECT COUNT(*), COALESCE(SUM(length(CAST(payload AS BLOB))), 0),
                COALESCE(MAX(length(CAST(payload AS BLOB))), 0)
         FROM events
         WHERE stream = ?1 AND subject_kind = ?2 AND subject_id = ?3
           AND subject_kind IS NOT NULL AND subject_id IS NOT NULL",
        params![stream, subject_kind, subject_id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    if count > limit as u64 || bytes > MAX_SUBJECT_BYTES || largest > MAX_SUBJECT_RECORD_BYTES {
        return Err(invalid(
            "journal exceeds record or byte bound; preserve it for explicit bounded recovery",
        ));
    }
    let mut statement = conn.prepare(
        "SELECT event_id, ts, seq, event_type, payload, actor FROM events
         WHERE stream = ?1 AND subject_kind = ?2 AND subject_id = ?3
           AND subject_kind IS NOT NULL AND subject_id IS NOT NULL
         ORDER BY seq ASC, event_id ASC LIMIT ?4",
    )?;
    let rows = statement.query_map(
        params![stream, subject_kind, subject_id, limit + 1],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, u64>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
            ))
        },
    )?;
    let mut output = Vec::new();
    let mut actual_bytes = 0u64;
    for row in rows {
        let (event_id, ts, seq, event_type, raw, actor) = row?;
        actual_bytes = actual_bytes.saturating_add(raw.len() as u64);
        if output.len() >= limit
            || actual_bytes > MAX_SUBJECT_BYTES
            || raw.len() as u64 > MAX_SUBJECT_RECORD_BYTES
        {
            return Err(invalid("journal changed or exceeded its verified bound"));
        }
        let payload = reconstruct_stored_payload(
            stream,
            &event_id,
            &ts,
            &event_type,
            &actor,
            Some(subject_kind),
            Some(subject_id),
            &raw,
        )
        .map_err(|_| invalid("malformed canonical subject payload"))?;
        output.push(StoredEvent {
            stream: stream.to_string(),
            event_id,
            ts,
            seq,
            event_type,
            payload,
            actor,
        });
    }
    if output.len() as u64 != count || actual_bytes != bytes {
        return Err(invalid(
            "journal changed during bounded capture; retry under its owner transaction",
        ));
    }
    Ok(output)
}

/// Read one durable subject event by its canonical identity, independently of
/// later subject history. Bound the payload in SQL before materializing it.
/// This is not a complete-history reader and must not be used for replay.
pub fn query_subject_event_on_conn(
    conn: &Connection,
    stream: &str,
    subject_kind: &str,
    subject_id: &str,
    event_id: &str,
) -> Result<Option<StoredEvent>, error::DecapodError> {
    let invalid = |message: &str| {
        error::DecapodError::ValidationError(format!("EVENT_SUBJECT_JOURNAL: {message}"))
    };
    if !is_known_stream(stream)
        || subject_kind.is_empty()
        || subject_id.is_empty()
        || event_id.is_empty()
    {
        return Err(invalid("invalid subject or event identity"));
    }
    crate::core::storage_compaction::check_read_compatibility(conn)?;
    if !conn.has_table(EVENTS_TABLE)? {
        return Ok(None);
    }
    let record = conn
        .query_row(
            "SELECT ts, seq, event_type,
                    CASE WHEN length(CAST(payload AS BLOB)) <= ?5 THEN payload ELSE NULL END,
                    actor
             FROM events WHERE stream = ?1 AND subject_kind = ?2
                 AND subject_id = ?3 AND subject_kind IS NOT NULL AND subject_id IS NOT NULL
                 AND event_id = ?4",
            params![
                stream,
                subject_kind,
                subject_id,
                event_id,
                MAX_SUBJECT_RECORD_BYTES
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, u64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, String>(4)?,
                ))
            },
        )
        .optional()?;
    let Some((ts, seq, event_type, raw, actor)) = record else {
        return Ok(None);
    };
    let raw = raw.ok_or_else(|| invalid("event exceeds record byte bound"))?;
    if raw.len() as u64 > MAX_SUBJECT_RECORD_BYTES {
        return Err(invalid("event exceeds record byte bound"));
    }
    let payload = reconstruct_stored_payload(
        stream,
        event_id,
        &ts,
        &event_type,
        &actor,
        Some(subject_kind),
        Some(subject_id),
        &raw,
    )
    .map_err(|_| invalid("malformed canonical subject payload"))?;
    Ok(Some(StoredEvent {
        stream: stream.into(),
        event_id: event_id.into(),
        ts,
        seq,
        event_type,
        payload,
        actor,
    }))
}

/// Check prospective subject-journal size inside the same transaction as append.
/// A successful append must not render the subject unreadable by its bounded
/// recovery reader. Identical existing records consume no additional capacity.
pub fn check_subject_append_capacity(
    conn: &Connection,
    stream: &str,
    subject_kind: &str,
    subject_id: &str,
    event: &Value,
    limit: usize,
) -> Result<(), error::DecapodError> {
    let invalid = |message: &str| {
        error::DecapodError::ValidationError(format!("EVENT_SUBJECT_JOURNAL: {message}"))
    };
    if conn.is_autocommit() {
        return Err(invalid(
            "capacity admission requires the append transaction",
        ));
    }
    if !is_known_stream(stream)
        || limit == 0
        || limit > MAX_SUBJECT_RECORDS
        || subject_for_stream(stream, event)
            != (Some(subject_kind.to_string()), Some(subject_id.to_string()))
        || subject_kind.is_empty()
        || subject_id.is_empty()
    {
        return Err(invalid("invalid append subject or record bound"));
    }
    crate::core::storage_compaction::check_storage_format_compatibility(conn)?;
    let id = event_id(event);
    if let Some(existing) = load_canonical_event_shape(conn, stream, &id)? {
        if canonical_event_matches(stream, &existing, event)? {
            return Ok(());
        }
        return Err(invalid("conflicting existing event identity"));
    }
    let ts = event
        .get("ts")
        .and_then(Value::as_str)
        .unwrap_or("1970-01-01T00:00:00Z");
    let event_type = event
        .get("event_type")
        .or_else(|| event.get("op"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let actor = event
        .get("actor")
        .or_else(|| event.get("actor_id"))
        .and_then(Value::as_str)
        .unwrap_or("decapod");
    let domain_payload = domain_payload_for_storage(stream, event, &id, event_type)?;
    let stored_payload = compact_envelope_for_storage(
        stream,
        &id,
        ts,
        event_type,
        actor,
        Some(subject_kind),
        Some(subject_id),
        &domain_payload,
    );
    let added_bytes = serde_json::to_vec(&stored_payload)
        .map_err(|_| invalid("unserializable event payload"))?
        .len() as u64;
    let (count, bytes, largest): (u64, u64, u64) = conn.query_row(
        "SELECT COUNT(*), COALESCE(SUM(length(CAST(payload AS BLOB))), 0),
                COALESCE(MAX(length(CAST(payload AS BLOB))), 0)
         FROM events
         WHERE stream = ?1 AND subject_kind = ?2 AND subject_id = ?3
           AND subject_kind IS NOT NULL AND subject_id IS NOT NULL",
        params![stream, subject_kind, subject_id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    if count >= limit as u64
        || bytes.saturating_add(added_bytes) > MAX_SUBJECT_BYTES
        || largest > MAX_SUBJECT_RECORD_BYTES
        || added_bytes > MAX_SUBJECT_RECORD_BYTES
    {
        return Err(invalid(
            "append would exceed journal recovery bounds; no record was added",
        ));
    }
    Ok(())
}

pub fn latest(root: &Path, stream: &str) -> Result<Option<StoredEvent>, error::DecapodError> {
    Ok(query(root, stream, 1)?.into_iter().next())
}

pub fn exists(root: &Path, stream: &str) -> Result<bool, error::DecapodError> {
    Ok(latest(root, stream)?.is_some())
}

pub fn actors(root: &Path, stream: &str) -> Result<Vec<String>, error::DecapodError> {
    if !is_known_stream(stream) {
        return Err(error::DecapodError::ValidationError(format!(
            "unknown event stream: {stream}"
        )));
    }
    let path = canonical_db_path(root);
    if !path.exists() {
        return Ok(Vec::new());
    }
    crate::core::pool::global_pool().with_read(&path, |conn| {
        if !conn.has_table(EVENTS_TABLE)? {
            return Ok(Vec::new());
        }
        let mut stmt =
            conn.prepare("SELECT DISTINCT actor FROM events WHERE stream = ?1 ORDER BY actor ASC")?;
        let rows = stmt.query_map([stream], |row| row.get::<_, String>(0))?;
        let mut actors = Vec::new();
        for row in rows {
            actors.push(row?);
        }
        Ok(actors)
    })
}

/// Line-oriented compatibility representation derived exclusively from the
/// canonical SQLite store. This does not read or write a JSONL artifact.
pub fn query_serialized_lines(root: &Path, stream: &str) -> Result<String, error::DecapodError> {
    let mut records = query(root, stream, usize::MAX)?;
    records.sort_by_key(|event| event.seq);
    let mut out = String::new();
    for event in records {
        out.push_str(&serde_json::to_string(&event.payload).map_err(|err| {
            error::DecapodError::ValidationError(format!(
                "failed to serialize canonical {stream} event {}: {err}",
                event.event_id
            ))
        })?);
        out.push('\n');
    }
    Ok(out)
}

/// Ensure the unified events table exists and fold historical stream tables when present.
pub fn ensure_tables(conn: &Connection) -> Result<(), error::DecapodError> {
    crate::core::storage_compaction::check_storage_format_compatibility(conn)?;
    conn.execute_batch(schemas::EVENTS_TABLE_SCHEMA_V2)?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS legacy_event_imports (
             filename TEXT PRIMARY KEY,
             content_hash TEXT NOT NULL,
             record_count INTEGER NOT NULL,
             imported_at TEXT NOT NULL
         );",
    )?;
    migrate_legacy_stream_tables_into_events(conn)?;
    conn.execute(schemas::EVENTS_TABLE_STREAM_SUBJECT_SEQ_INDEX, [])?;
    crate::core::storage_compaction::reconcile_v2_storage_format_metadata(conn)?;
    crate::core::storage_contracts::ensure_sqlite_write_boundary_triggers(conn)?;
    Ok(())
}

fn migrate_legacy_stream_tables_into_events(conn: &Connection) -> Result<(), error::DecapodError> {
    let owns_transaction = conn.is_autocommit();
    if owns_transaction {
        conn.execute_batch("BEGIN IMMEDIATE")?;
    }

    let result = (|| {
        // Each Dactyl table, column or index probe inspects the full store.
        // Read one schema under the migration transaction so all decisions
        // share a catalog snapshot and steady-state appends avoid repeat scans.
        let schema = conn.inspect_schema()?;
        let legacy_tables_present = schema.table("task_events").is_some()
            || LEGACY_STREAM_TABLES
                .iter()
                .any(|&(_, table)| schema.table(table).is_some());
        let mut sequence_indexes: Vec<_> = schema
            .indexes
            .iter()
            .filter(|index| {
                index.table == "events" && index.unique && index.columns == ["stream", "seq"]
            })
            .map(|index| index.name.as_str())
            .collect();
        // Modern checkpoints bind canonical sequence watermarks. Legacy imports
        // and renumbering are migration operations, not safe journal repair.
        let journal_authority_exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM events WHERE (stream='todo' AND event_type='task.journal.checkpoint') OR stream='workunit')",
            [],
            |row| row.get(0),
        )?;
        if journal_authority_exists && legacy_tables_present {
            return Err(error::DecapodError::ValidationError(
                "JOURNAL_MIGRATION_REQUIRED: legacy event import would rewrite checkpoint sequence authority".into(),
            ));
        }
        if legacy_tables_present {
            // Older code used a different index name. Drop every structural
            // stream/sequence unique index before importing and renumbering;
            // SQLite may reject an otherwise-valid multi-row renumber while
            // that index is still enforcing transient values (#1280).
            for index_name in sequence_indexes.drain(..) {
                conn.execute(
                    &format!(
                        "DROP INDEX IF EXISTS \"{}\"",
                        index_name.replace('"', "\"\"")
                    ),
                    [],
                )?;
            }
        }

        for &(stream, table) in LEGACY_STREAM_TABLES {
            let Some(layout) = schema.table(table) else {
                continue;
            };
            if table == "federation_events" {
                let has_node = layout.columns.iter().any(|column| column.name == "node_id");
                if has_node {
                    conn.execute(
                        "INSERT OR IGNORE INTO events(event_id, ts, seq, stream, subject_kind, subject_id, event_type, payload, actor)
                         SELECT event_id, ts, COALESCE(seq, 0), ?1, 'node', node_id, event_type, payload, actor
                         FROM federation_events",
                        [stream],
                    )?;
                } else {
                    conn.execute(
                        "INSERT OR IGNORE INTO events(event_id, ts, seq, stream, subject_kind, subject_id, event_type, payload, actor)
                         SELECT event_id, ts, COALESCE(seq, 0), ?1, NULL, NULL, event_type, payload, actor
                         FROM federation_events",
                        [stream],
                    )?;
                }
            } else {
                let has_seq = layout.columns.iter().any(|column| column.name == "seq");
                if has_seq {
                    conn.execute(
                        &format!(
                            "INSERT OR IGNORE INTO events(event_id, ts, seq, stream, subject_kind, subject_id, event_type, payload, actor)
                             SELECT event_id, ts, seq, ?1, NULL, NULL, event_type, payload, actor FROM {table}"
                        ),
                        [stream],
                    )?;
                } else {
                    conn.execute(
                        &format!(
                            "INSERT OR IGNORE INTO events(event_id, ts, seq, stream, subject_kind, subject_id, event_type, payload, actor)
                             SELECT event_id, ts, 0, ?1, NULL, NULL, event_type, payload, actor FROM {table}"
                        ),
                        [stream],
                    )?;
                }
            }
            conn.execute(&format!("DROP TABLE IF EXISTS {table}"), [])?;
        }

        if let Some(layout) = schema.table("task_events") {
            let has_seq = layout.columns.iter().any(|column| column.name == "seq");
            if has_seq {
                conn.execute(
                    "INSERT OR IGNORE INTO events(event_id, ts, seq, stream, subject_kind, subject_id, event_type, payload, actor)
                     SELECT event_id, ts, COALESCE(seq, 0), 'todo', 'task', task_id, event_type, payload, actor
                     FROM task_events",
                    [],
                )?;
            } else {
                conn.execute(
                    "INSERT OR IGNORE INTO events(event_id, ts, seq, stream, subject_kind, subject_id, event_type, payload, actor)
                     SELECT event_id, ts, 0, 'todo', 'task', task_id, event_type, payload, actor
                     FROM task_events",
                    [],
                )?;
            }
            conn.execute("DROP TABLE IF EXISTS task_events", [])?;
        }

        let canonical_index_exists = sequence_indexes.contains(&"idx_events_stream_seq_unique");
        if sequence_indexes.is_empty() {
            if !journal_authority_exists {
                normalize_stream_sequences(conn)?;
            }
            // Reinstalling a missing index is safe only if existing sequence
            // identities remain untouched and already satisfy uniqueness.
            ensure_stream_sequences_are_unique(conn)?;
        }
        if !canonical_index_exists {
            conn.execute(schemas::EVENTS_TABLE_UNIQUE_STREAM_SEQUENCE_INDEX, [])?;
        }
        Ok(())
    })();

    if !owns_transaction {
        return result;
    }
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

/// Normalize legacy and concurrently-produced sequence values before the
/// unique stream-sequence index is installed. Ordering by the previous
/// sequence, timestamp, and event identity is deterministic and idempotent.
fn normalize_stream_sequences(conn: &Connection) -> Result<(), error::DecapodError> {
    for stream in STREAMS {
        conn.execute(
            "WITH ordered AS MATERIALIZED (
                 SELECT event_id,
                        ROW_NUMBER() OVER (ORDER BY seq, ts, event_id) AS next_seq
                 FROM events
                 WHERE stream = ?1
             )
             UPDATE events
             SET seq = (SELECT next_seq FROM ordered WHERE ordered.event_id = events.event_id)
             WHERE stream = ?1",
            [stream],
        )?;
    }
    Ok(())
}

fn ensure_stream_sequences_are_unique(conn: &Connection) -> Result<(), error::DecapodError> {
    let duplicate_groups: u64 = conn.query_row(
        "SELECT COUNT(*)
         FROM (
             SELECT stream, seq
             FROM events
             GROUP BY stream, seq
             HAVING COUNT(*) > 1
         )",
        [],
        |row| row.get(0),
    )?;
    if duplicate_groups > 0 {
        return Err(error::DecapodError::ValidationError(format!(
            "EVENT_SEQUENCE_NORMALIZATION_INCOMPLETE: {duplicate_groups} duplicate (stream, seq) group(s) remain after deterministic normalization; migration aborted before creating idx_events_stream_seq_unique"
        )));
    }
    Ok(())
}

pub fn append(root: &Path, stream: &str, event: &Value) -> Result<u64, error::DecapodError> {
    let path = canonical_db_path(root);
    // All standalone event writers use the shared per-database write
    // boundary. This closes the gap where events::append bypassed the
    // process-local pool and could race brokered writes in the same process.
    crate::core::pool::global_pool().with_write(&path, |conn| {
        ensure_tables(conn)?;
        append_on_conn(conn, stream, event)
    })
}

pub fn append_on_conn(
    conn: &Connection,
    stream: &str,
    event: &Value,
) -> Result<u64, error::DecapodError> {
    let owns_transaction = conn.is_autocommit();
    if owns_transaction {
        conn.execute_batch("BEGIN IMMEDIATE")?;
    }

    let result = append_on_conn_inner(conn, stream, event);
    if !owns_transaction {
        return result;
    }

    match result {
        Ok(seq) => {
            conn.execute_batch("COMMIT")?;
            Ok(seq)
        }
        Err(error) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(error)
        }
    }
}

fn append_on_conn_inner(
    conn: &Connection,
    stream: &str,
    event: &Value,
) -> Result<u64, error::DecapodError> {
    if !is_known_stream(stream) {
        return Err(error::DecapodError::ValidationError(format!(
            "unknown event stream: {stream}"
        )));
    }
    crate::core::storage_compaction::check_storage_format_compatibility(conn)?;
    let event_id = event_id(event);
    let ts = event
        .get("ts")
        .and_then(Value::as_str)
        .unwrap_or("1970-01-01T00:00:00Z")
        .to_string();
    let event_type = event
        .get("event_type")
        .or_else(|| event.get("op"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let actor = event
        .get("actor")
        .or_else(|| event.get("actor_id"))
        .and_then(Value::as_str)
        .unwrap_or("decapod");
    let (subject_kind, subject_id) = subject_for_stream(stream, event);
    // Federation domain writers and replay store only the inner payload object.
    // Other streams historically persist the full envelope as the payload column.
    let payload_value = domain_payload_for_storage(stream, event, &event_id, event_type)?;

    if let Some(existing) = load_canonical_event_shape(conn, stream, &event_id)? {
        if canonical_event_matches(stream, &existing, event)? {
            return conn
                .query_row(
                    "SELECT seq FROM events WHERE stream = ?1 AND event_id = ?2",
                    params![stream, event_id],
                    |row| row.get(0),
                )
                .map_err(error::DecapodError::StorageError);
        }
        return Err(error::DecapodError::ValidationError(format!(
            "EVENT_ID_CONFLICT: event '{event_id}' already exists in stream '{stream}' with different contents"
        )));
    }

    crate::core::storage_contracts::validate_event_append(
        stream,
        &event_id,
        &ts,
        event_type,
        actor,
        subject_kind.as_deref().filter(|s| !s.is_empty()),
        subject_id.as_deref().filter(|s| !s.is_empty()),
        event,
    )?;

    let stored_payload = compact_envelope_for_storage(
        stream,
        &event_id,
        &ts,
        event_type,
        actor,
        subject_kind.as_deref(),
        subject_id.as_deref(),
        &payload_value,
    );

    let max_live_seq: u64 = conn.query_row(
        "SELECT COALESCE(MAX(seq), 0) FROM events WHERE stream = ?1",
        [stream],
        |row| row.get(0),
    )?;
    // Zero extra queries on the non-empty hot write path: retained rows always
    // have seq > retention_floor_seq. Only consult the retention watermark when
    // the stream currently holds zero live rows (e.g. after full retention prune).
    let floor_seq = if max_live_seq == 0 {
        crate::core::projection_budget::retention_floor_seq_on_conn(conn, stream)?
    } else {
        0
    };
    let seq = max_live_seq.max(floor_seq).saturating_add(1);
    let inserted = conn.execute(
        "INSERT INTO events(event_id, ts, seq, stream, subject_kind, subject_id, event_type, payload, actor)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(event_id) DO NOTHING",
        params![
            event_id,
            ts,
            seq,
            stream,
            subject_kind,
            subject_id,
            event_type,
            serde_json::to_string(&stored_payload).unwrap(),
            actor
        ],
    )?;
    if inserted == 0 {
        let existing = load_canonical_event_shape(conn, stream, &event_id)?.ok_or_else(|| {
            error::DecapodError::ValidationError(format!(
                "event '{event_id}' was ignored without a readable canonical row"
            ))
        })?;
        if canonical_event_matches(stream, &existing, event)? {
            return conn
                .query_row(
                    "SELECT seq FROM events WHERE stream = ?1 AND event_id = ?2",
                    params![stream, event_id],
                    |row| row.get(0),
                )
                .map_err(error::DecapodError::StorageError);
        }
        return Err(error::DecapodError::ValidationError(format!(
            "EVENT_ID_CONFLICT: event '{event_id}' already exists in stream '{stream}' with different contents"
        )));
    }
    Ok(seq)
}

/// Choose the value written to `events.payload`.
///
/// For the federation stream, JSONL/API envelopes carry domain fields under a
/// nested `payload` object; only that inner object is stored (matching native
/// federation writers). Other streams keep the historical whole-envelope shape.
pub fn domain_payload_for_storage(
    stream: &str,
    event: &Value,
    event_id: &str,
    event_type: &str,
) -> Result<Value, error::DecapodError> {
    if stream != FEDERATION {
        return Ok(event.clone());
    }

    // Federation envelope form: a `payload` key is present. It must be an object;
    // only the inner object is stored.
    if let Some(inner) = event.get("payload") {
        if !inner.is_object() {
            return Err(error::DecapodError::ValidationError(format!(
                "LEGACY_EVENT_PAYLOAD: event '{event_id}' inner payload is not a JSON object"
            )));
        }
        let subject_id = event.get("node_id").and_then(Value::as_str);
        let actor = event
            .get("actor")
            .or_else(|| event.get("actor_id"))
            .and_then(Value::as_str)
            .unwrap_or("decapod");
        let ts = event
            .get("ts")
            .and_then(Value::as_str)
            .unwrap_or("1970-01-01T00:00:00Z");
        // When event_type is also present this is a full envelope; validate it.
        if event.get("event_type").is_some() {
            return normalize_event_payload(event_id, event_type, subject_id, actor, ts, event);
        }
        return Ok(inner.clone());
    }

    // Already a bare domain payload (native writer shape).
    Ok(event.clone())
}

/// True when `value` looks like a federation event envelope with a nested payload object.
pub fn looks_like_event_envelope(value: &Value) -> bool {
    let Some(obj) = value.as_object() else {
        return false;
    };
    obj.contains_key("event_type") && obj.get("payload").map(|p| p.is_object()).unwrap_or(false)
}

/// Recover the federation subject from legacy payload shapes.
///
/// Older consolidated stores may have lost the `events.subject_id` projection
/// while retaining the identity in either the event envelope or its nested
/// payload. Replay can safely restore that projection because the event stream
/// remains the authority for the node identity.
pub fn federation_subject_id_from_payload(payload: &Value) -> Option<String> {
    payload
        .get("node_id")
        .or_else(|| payload.pointer("/payload/node_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
}

/// Normalize a stored or incoming federation payload into the canonical inner
/// domain object. Accepts:
/// - canonical inner payloads (returned as-is)
/// - legacy double-wrapped envelopes (validated then unwrapped)
///
/// Contradictory envelopes fail closed; they are never silently unwrapped.
pub fn normalize_event_payload(
    event_id: &str,
    event_type: &str,
    subject_id: Option<&str>,
    actor: &str,
    ts: &str,
    payload: &Value,
) -> Result<Value, error::DecapodError> {
    if !looks_like_event_envelope(payload) {
        return Ok(payload.clone());
    }
    validate_envelope_against_row(event_id, event_type, subject_id, actor, ts, payload)?;
    let inner = payload.get("payload").cloned().ok_or_else(|| {
        error::DecapodError::ValidationError(format!(
            "LEGACY_EVENT_PAYLOAD: event '{event_id}' envelope missing object payload"
        ))
    })?;
    if !inner.is_object() {
        return Err(error::DecapodError::ValidationError(format!(
            "LEGACY_EVENT_PAYLOAD: event '{event_id}' inner payload is not a JSON object"
        )));
    }
    Ok(inner)
}

fn validate_envelope_against_row(
    event_id: &str,
    event_type: &str,
    subject_id: Option<&str>,
    actor: &str,
    ts: &str,
    envelope: &Value,
) -> Result<(), error::DecapodError> {
    let outer_type = envelope
        .get("event_type")
        .and_then(Value::as_str)
        .unwrap_or("");
    if outer_type != event_type {
        return Err(error::DecapodError::ValidationError(format!(
            "LEGACY_EVENT_PAYLOAD: event '{event_id}' envelope event_type '{outer_type}' does not match row event_type '{event_type}'"
        )));
    }

    if let Some(outer_id) = envelope.get("event_id").and_then(Value::as_str)
        && outer_id != event_id
    {
        return Err(error::DecapodError::ValidationError(format!(
            "LEGACY_EVENT_PAYLOAD: event '{event_id}' envelope event_id '{outer_id}' does not match row identity"
        )));
    }

    if let (Some(row_node), Some(outer_node)) =
        (subject_id, envelope.get("node_id").and_then(Value::as_str))
        && outer_node != row_node
    {
        return Err(error::DecapodError::ValidationError(format!(
            "LEGACY_EVENT_PAYLOAD: event '{event_id}' envelope node_id '{outer_node}' does not match row subject_id '{row_node}'"
        )));
    }

    if let Some(outer_actor) = envelope
        .get("actor")
        .or_else(|| envelope.get("actor_id"))
        .and_then(Value::as_str)
        && outer_actor != actor
    {
        return Err(error::DecapodError::ValidationError(format!(
            "LEGACY_EVENT_PAYLOAD: event '{event_id}' envelope actor '{outer_actor}' does not match row actor '{actor}'"
        )));
    }

    if let Some(outer_ts) = envelope.get("ts").and_then(Value::as_str)
        && outer_ts != ts
    {
        return Err(error::DecapodError::ValidationError(format!(
            "LEGACY_EVENT_PAYLOAD: event '{event_id}' envelope ts does not match row ts"
        )));
    }

    let inner = envelope.get("payload").ok_or_else(|| {
        error::DecapodError::ValidationError(format!(
            "LEGACY_EVENT_PAYLOAD: event '{event_id}' envelope missing payload field"
        ))
    })?;
    if !inner.is_object() {
        return Err(error::DecapodError::ValidationError(format!(
            "LEGACY_EVENT_PAYLOAD: event '{event_id}' inner payload is not a JSON object"
        )));
    }
    Ok(())
}

/// Summary of an unwrap repair pass over federation event rows.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct FederationPayloadRepairReport {
    pub candidates: usize,
    pub normalized: usize,
    pub subjects_repaired: usize,
    pub unchanged: usize,
}

/// Idempotent repair: unwrap double-wrapped federation `events.payload` values
/// into the canonical inner domain object. Runs in one transaction; any
/// consistency failure aborts with zero rows changed.
pub fn repair_double_wrapped_federation_payloads(
    conn: &Connection,
) -> Result<FederationPayloadRepairReport, error::DecapodError> {
    ensure_tables(conn)?;
    let table_exists = conn.has_table("events")?;
    if !table_exists {
        return Ok(FederationPayloadRepairReport::default());
    }

    conn.execute_batch("BEGIN IMMEDIATE")?;
    let result = (|| {
        let mut stmt = conn.prepare(
            "SELECT event_id, event_type, subject_id, actor, ts, payload
             FROM events
             WHERE stream = 'federation'
             ORDER BY seq, event_id",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;

        let mut report = FederationPayloadRepairReport::default();
        let mut updates: Vec<(String, String, Option<String>)> = Vec::new();

        for (event_id, event_type, subject_id, actor, ts, payload_raw) in rows {
            let payload: Value = serde_json::from_str(&payload_raw).map_err(|e| {
                error::DecapodError::ValidationError(format!(
                    "LEGACY_EVENT_PAYLOAD: event '{event_id}' has invalid JSON payload: {e}"
                ))
            })?;
            let recovered_subject_id = subject_id
                .as_deref()
                .filter(|value| !value.trim().is_empty())
                .map(ToString::to_string)
                .or_else(|| federation_subject_id_from_payload(&payload));
            let subject_repaired = subject_id != recovered_subject_id;
            if !looks_like_event_envelope(&payload) && !subject_repaired {
                report.unchanged += 1;
                continue;
            }
            if looks_like_event_envelope(&payload) {
                report.candidates += 1;
            }
            let inner = normalize_event_payload(
                &event_id,
                &event_type,
                recovered_subject_id.as_deref(),
                &actor,
                &ts,
                &payload,
            )?;
            let inner_raw = serde_json::to_string(&inner).map_err(|e| {
                error::DecapodError::ValidationError(format!(
                    "LEGACY_EVENT_PAYLOAD: failed to serialize repaired payload for '{event_id}': {e}"
                ))
            })?;
            let payload_repaired = inner_raw != payload_raw;
            if payload_repaired || subject_repaired {
                updates.push((event_id, inner_raw, recovered_subject_id));
                if subject_repaired {
                    report.subjects_repaired += 1;
                }
                if payload_repaired {
                    report.normalized += 1;
                }
            } else {
                report.unchanged += 1;
            }
        }

        for (event_id, inner_raw, subject_id) in updates {
            conn.execute(
                "UPDATE events
                 SET payload = ?1,
                     subject_kind = CASE WHEN ?2 IS NOT NULL THEN 'node' ELSE subject_kind END,
                     subject_id = COALESCE(?2, subject_id)
                 WHERE stream = 'federation' AND event_id = ?3",
                params![inner_raw, subject_id, event_id],
            )?;
        }
        Ok(report)
    })();

    match result {
        Ok(report) => {
            conn.execute_batch("COMMIT")?;
            if report.normalized > 0 {
                eprintln!(
                    "federation payload repair: candidates={} normalized={} subjects_repaired={} unchanged={}",
                    report.candidates,
                    report.normalized,
                    report.subjects_repaired,
                    report.unchanged
                );
            }
            Ok(report)
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(err)
        }
    }
}

fn event_id(event: &Value) -> String {
    if let Some(id) = event.get("event_id").and_then(Value::as_str) {
        return id.to_string();
    }
    crate::core::ulid::new_ulid()
}

/// Import the legacy JSONL streams into `events`, then retire the files.
///
/// Re-running is safe: already-imported files are skipped and retired if still
/// present. Each file is imported inside one SQLite transaction. A partial
/// parse or validation failure rolls back the file and does not mark it imported.
pub fn import_legacy_jsonl(
    data_root: &Path,
    conn: &Connection,
) -> Result<usize, error::DecapodError> {
    let imported = import_legacy_jsonl_without_retire(data_root, conn)?;
    let _ = retire_imported_legacy_jsonl(data_root, conn)?;
    Ok(imported)
}

/// Import only (no filesystem move). Prefer [`import_legacy_jsonl`].
fn import_legacy_jsonl_without_retire(
    data_root: &Path,
    conn: &Connection,
) -> Result<usize, error::DecapodError> {
    ensure_tables(conn)?;
    let mut imported = 0;
    for &(filename, stream) in LEGACY_FILES {
        let path = data_root.join(filename);
        if !path.is_file() {
            continue;
        }
        let already_imported: bool = conn.query_row(
            "SELECT EXISTS(
                 SELECT 1 FROM legacy_event_imports
                 WHERE filename = ?1
             )",
            [filename],
            |row| row.get(0),
        )?;
        if already_imported {
            continue;
        }
        let content_hash = file_content_hash(&path)?;
        let file = fs::File::open(&path).map_err(error::DecapodError::IoError)?;
        let mut record_count = 0usize;
        let mut file_imported = 0usize;

        conn.execute_batch("BEGIN IMMEDIATE")?;
        let file_result = (|| {
            for (line_no, line) in BufReader::new(file).lines().enumerate() {
                let line = line.map_err(error::DecapodError::IoError)?;
                if line.trim().is_empty() {
                    continue;
                }
                record_count += 1;
                let mut value: Value = serde_json::from_str(&line).map_err(|e| {
                    error::DecapodError::ValidationError(format!(
                        "invalid legacy event in {}:{}: {e}",
                        path.display(),
                        line_no + 1
                    ))
                })?;
                if value.get("event_id").and_then(Value::as_str).is_none() {
                    let mut digest = Sha256::new();
                    digest.update(stream.as_bytes());
                    digest.update([0]);
                    digest.update(line_no.to_string().as_bytes());
                    digest.update([0]);
                    digest.update(line.as_bytes());
                    let id = format!(
                        "legacy_{}",
                        digest
                            .finalize()
                            .iter()
                            .map(|byte| format!("{byte:02x}"))
                            .collect::<String>()
                    );
                    value["event_id"] = Value::String(id);
                }
                let event_id = value
                    .get("event_id")
                    .and_then(Value::as_str)
                    .unwrap()
                    .to_string();
                // Historical promotions ledgers often omit event_type; stamp one so
                // post-migration validation can still classify them as promotions.
                if filename.contains("promotion")
                    && value.get("event_type").and_then(Value::as_str).is_none()
                    && value.get("op").and_then(Value::as_str).is_none()
                {
                    value["event_type"] = Value::String("knowledge.promotion".to_string());
                }
                let event_type = value
                    .get("event_type")
                    .or_else(|| value.get("op"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                // Fail closed on contradictory federation envelopes before insert.
                if stream == FEDERATION {
                    domain_payload_for_storage(stream, &value, &event_id, event_type).map_err(
                        |e| {
                            error::DecapodError::ValidationError(format!(
                                "{}:{}: {e}",
                                path.display(),
                                line_no + 1
                            ))
                        },
                    )?;
                }
                if let Some(existing) = load_canonical_event_shape(conn, stream, &event_id)? {
                    let matches = canonical_event_matches(stream, &existing, &value)?;
                    if !matches {
                        return Err(error::DecapodError::ValidationError(format!(
                            "LEGACY_EVENT_CONFLICT: {}:{} event_id '{}' differs from the canonical {stream} event",
                            path.display(),
                            line_no + 1,
                            event_id
                        )));
                    }
                    continue;
                }
                append_on_conn(conn, stream, &value)?;
                file_imported += 1;
            }
            conn.execute(
                "INSERT INTO legacy_event_imports(filename, content_hash, record_count, imported_at)
                 VALUES(?1, ?2, ?3, ?4)
                 ON CONFLICT(filename) DO UPDATE SET
                     content_hash = excluded.content_hash,
                     record_count = excluded.record_count,
                     imported_at = excluded.imported_at",
                params![
                    filename,
                    content_hash,
                    i64::try_from(record_count).unwrap_or(i64::MAX),
                    crate::core::time::now_epoch_z()
                ],
            )?;
            Ok(file_imported)
        })();

        match file_result {
            Ok(count) => {
                conn.execute_batch("COMMIT")?;
                imported += count;
            }
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK");
                return Err(err);
            }
        }
    }
    Ok(imported)
}

/// Move imported legacy JSONL files out of the live data directory.
///
/// Only files already recorded in `legacy_event_imports` are retired. Unimported
/// files are left in place so a later import can still consume them.
pub fn retire_imported_legacy_jsonl(
    data_root: &Path,
    conn: &Connection,
) -> Result<usize, error::DecapodError> {
    ensure_tables(conn)?;
    let archive = data_root.join(RETIRED_JSONL_DIR);
    let mut retired = 0usize;
    for &(filename, _) in LEGACY_FILES {
        let path = data_root.join(filename);
        if !path.is_file() {
            continue;
        }
        let marked: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM legacy_event_imports WHERE filename = ?1)",
            [filename],
            |row| row.get(0),
        )?;
        if !marked {
            continue;
        }
        crate::core::fs_permissions::ensure_storage_dir(&archive)
            .map_err(error::DecapodError::IoError)?;
        let dest_name = filename.replace('/', "__");
        let mut dest = archive.join(&dest_name);
        if dest.exists() {
            // Avoid clobbering a previous retirement; append content hash suffix.
            let hash = file_content_hash(&path).unwrap_or_else(|_| "dup".into());
            dest = archive.join(format!("{dest_name}.{hash}"));
        }
        crate::core::fs_permissions::check_file(
            &path,
            crate::core::fs_permissions::shared_storage(),
        )
        .map_err(error::DecapodError::IoError)?;
        fs::rename(&path, &dest).map_err(error::DecapodError::IoError)?;
        retired += 1;
        eprintln!(
            "legacy jsonl retired: {} → {}",
            path.display(),
            dest.display()
        );
    }
    Ok(retired)
}

/// List any still-live legacy JSONL basenames under `data_root` (not retired).
pub fn live_legacy_jsonl_files(data_root: &Path) -> Vec<String> {
    LEGACY_FILES
        .iter()
        .filter_map(|(filename, _)| {
            let path = data_root.join(filename);
            if path.is_file() {
                Some((*filename).to_string())
            } else {
                None
            }
        })
        .collect()
}

/// A successful single-datastore migration already proved that its legacy
/// inputs were parsed and copied. Record that durable proof so later versions
/// never reinterpret those archives as live authority, then retire the files.
pub fn mark_previously_consolidated_legacy_inputs(
    data_root: &Path,
    conn: &Connection,
    migration_id: &str,
) -> Result<usize, error::DecapodError> {
    ensure_tables(conn)?;
    let mut marked = 0;
    for &(filename, _) in LEGACY_FILES {
        if !data_root.join(filename).is_file() {
            continue;
        }
        marked += conn.execute(
            "INSERT OR IGNORE INTO legacy_event_imports(
                 filename, content_hash, record_count, imported_at
             ) VALUES(?1, ?2, -1, ?3)",
            params![
                filename,
                format!("proven-by:{migration_id}"),
                crate::core::time::now_epoch_z()
            ],
        )?;
    }
    let _ = retire_imported_legacy_jsonl(data_root, conn)?;
    Ok(marked)
}

fn file_content_hash(path: &Path) -> Result<String, error::DecapodError> {
    crate::core::fs_permissions::check_file(path, crate::core::fs_permissions::shared_storage())
        .map_err(error::DecapodError::IoError)?;
    let mut file = fs::File::open(path).map_err(error::DecapodError::IoError)?;
    let mut digest = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(error::DecapodError::IoError)?;
        if read == 0 {
            break;
        }
        digest.update(&buffer[..read]);
    }
    Ok(format!("{:x}", digest.finalize()))
}

// ---------------------------------------------------------------------------
// Compact lossless event envelope codec (`_ce_v1`, #1630)
// ---------------------------------------------------------------------------

/// Internal sentinel key identifying a compact event envelope whose duplicated
/// column metadata and default/null BrokerEvent fields have been elided.
pub const COMPACT_ENVELOPE_KEY: &str = "_ce_v1";
/// Collision-escape wrapper key used when a caller-supplied JSON object itself
/// contains [`COMPACT_ENVELOPE_KEY`] or [`COMPACT_RAW_ESCAPE_KEY`].
pub const COMPACT_RAW_ESCAPE_KEY: &str = "_ce_raw";

const CE_BIT_EVENT_ID: u64 = 1 << 0;
const CE_BIT_TS: u64 = 1 << 1;
const CE_BIT_EVENT_TYPE: u64 = 1 << 2;
const CE_BIT_ACTOR: u64 = 1 << 3;
const CE_BIT_TASK_ID: u64 = 1 << 4;
const CE_BIT_CANDIDATE_SHA: u64 = 1 << 5;
const CE_BIT_STATUS_SUCCESS: u64 = 1 << 6;
const CE_BIT_ACTOR_ID_EQ_ACTOR: u64 = 1 << 7;
const CE_BIT_SCHEMA_V1_1_0: u64 = 1 << 8;
const CE_BIT_DB_ID_DECAPOD: u64 = 1 << 9;
const CE_BIT_NULL_SESSION_ID: u64 = 1 << 10;
const CE_BIT_NULL_CORRELATION_ID: u64 = 1 << 11;
const CE_BIT_NULL_CAUSATION_ID: u64 = 1 << 12;
const CE_BIT_NULL_IDEMPOTENCY_KEY: u64 = 1 << 13;
const CE_BIT_NULL_INTENT_REF: u64 = 1 << 14;
const CE_BIT_EMPTY_REQUEST_ID: u64 = 1 << 15;
const CE_BIT_EMPTY_CALLER_AGENT_ID: u64 = 1 << 16;
const CE_ALL_BITS: u64 = (1 << 17) - 1;

/// True when a stored JSON value uses the compact `_ce_v1` envelope representation.
pub fn is_compact_envelope_value(value: &Value) -> bool {
    value
        .as_object()
        .is_some_and(|map| map.contains_key(COMPACT_ENVELOPE_KEY))
}

/// Losslessly compact an event envelope by stripping fields that match the row's
/// canonical SQLite columns (`event_id`, `ts`, `event_type`, `actor`, `subject_id`)
/// or standard `BrokerEvent` defaults/nulls, recording an exact reconstruction
/// bitmask under `_ce_v1`.
///
/// - `federation` payloads are never touched here (they already store bare inner objects).
/// - Objects containing `_ce_v1` or `_ce_raw` are wrapped under `{"_ce_raw": ...}` so
///   arbitrary caller keys round-trip without ambiguity.
/// - Non-matching or non-string envelope values are left inline untouched.
#[allow(clippy::too_many_arguments)]
pub fn compact_envelope_for_storage(
    stream: &str,
    event_id: &str,
    ts: &str,
    event_type: &str,
    actor: &str,
    subject_kind: Option<&str>,
    subject_id: Option<&str>,
    payload_value: &Value,
) -> Value {
    if stream == FEDERATION {
        return payload_value.clone();
    }
    let Some(orig_map) = payload_value.as_object() else {
        return payload_value.clone();
    };
    if orig_map.contains_key(COMPACT_ENVELOPE_KEY) || orig_map.contains_key(COMPACT_RAW_ESCAPE_KEY)
    {
        return serde_json::json!({ COMPACT_RAW_ESCAPE_KEY: payload_value });
    }

    let mut map = orig_map.clone();
    let mut mask = 0u64;

    let mut strip_str = |key: &str, expected: &str, bit: u64| {
        if map.get(key).and_then(Value::as_str) == Some(expected) {
            map.remove(key);
            mask |= bit;
        }
    };

    strip_str("event_id", event_id, CE_BIT_EVENT_ID);
    strip_str("ts", ts, CE_BIT_TS);
    strip_str("event_type", event_type, CE_BIT_EVENT_TYPE);
    strip_str("actor", actor, CE_BIT_ACTOR);
    strip_str("status", "success", CE_BIT_STATUS_SUCCESS);

    if subject_kind == Some("task")
        && let Some(sid) = subject_id.filter(|s| !s.is_empty())
    {
        strip_str("task_id", sid, CE_BIT_TASK_ID);
    }
    if subject_kind == Some("commit")
        && let Some(sid) = subject_id.filter(|s| !s.is_empty())
    {
        strip_str("candidate_sha", sid, CE_BIT_CANDIDATE_SHA);
    }

    if stream == BROKER {
        strip_str("actor_id", actor, CE_BIT_ACTOR_ID_EQ_ACTOR);
        strip_str("schema_version", "1.1.0", CE_BIT_SCHEMA_V1_1_0);
        strip_str("db_id", schemas::LOCAL_DB_NAME, CE_BIT_DB_ID_DECAPOD);
        strip_str("request_id", "", CE_BIT_EMPTY_REQUEST_ID);
        strip_str("caller_agent_id", "", CE_BIT_EMPTY_CALLER_AGENT_ID);

        for (key, bit) in [
            ("session_id", CE_BIT_NULL_SESSION_ID),
            ("correlation_id", CE_BIT_NULL_CORRELATION_ID),
            ("causation_id", CE_BIT_NULL_CAUSATION_ID),
            ("idempotency_key", CE_BIT_NULL_IDEMPOTENCY_KEY),
            ("intent_ref", CE_BIT_NULL_INTENT_REF),
        ] {
            if map.get(key) == Some(&Value::Null) {
                map.remove(key);
                mask |= bit;
            }
        }
    }

    if mask == 0 {
        return payload_value.clone();
    }
    map.insert(COMPACT_ENVELOPE_KEY.to_owned(), Value::from(mask));
    let candidate = Value::Object(map);
    let orig_len = serde_json::to_vec(payload_value)
        .map(|b| b.len())
        .unwrap_or(usize::MAX);
    let cand_len = serde_json::to_vec(&candidate)
        .map(|b| b.len())
        .unwrap_or(usize::MAX);
    if cand_len < orig_len {
        candidate
    } else {
        payload_value.clone()
    }
}

/// Parse and losslessly reconstruct a stored `events.payload` column back into its
/// exact canonical `serde_json::Value`, supporting both legacy whole-envelope rows
/// and `_ce_v1` compact rows.
#[allow(clippy::too_many_arguments)]
pub fn reconstruct_stored_payload(
    stream: &str,
    event_id: &str,
    ts: &str,
    event_type: &str,
    actor: &str,
    subject_kind: Option<&str>,
    subject_id: Option<&str>,
    raw_payload: &str,
) -> Result<Value, error::DecapodError> {
    let parsed: Value = serde_json::from_str(raw_payload)
        .map_err(|e| error::DecapodError::ValidationError(format!("invalid JSON payload: {e}")))?;
    if stream == FEDERATION {
        return Ok(parsed);
    }
    let Value::Object(mut map) = parsed else {
        return Ok(parsed);
    };
    if map.len() == 1 && map.contains_key(COMPACT_RAW_ESCAPE_KEY) {
        return Ok(map
            .remove(COMPACT_RAW_ESCAPE_KEY)
            .expect("escape key checked"));
    }
    let Some(marker) = map.remove(COMPACT_ENVELOPE_KEY) else {
        return Ok(Value::Object(map));
    };
    let Some(mask) = marker
        .as_u64()
        .filter(|&m| m != 0 && (m & !CE_ALL_BITS) == 0)
    else {
        return Err(error::DecapodError::ValidationError(format!(
            "COMPACT_EVENT_ENVELOPE: event '{event_id}' has unsupported or corrupt _ce_v1 bitmask"
        )));
    };

    let restore = |map: &mut serde_json::Map<String, Value>,
                   key: &str,
                   val: Value|
     -> Result<(), error::DecapodError> {
        if map.contains_key(key) {
            return Err(error::DecapodError::ValidationError(format!(
                "COMPACT_EVENT_ENVELOPE: event '{event_id}' contains conflicting inline '{key}' alongside _ce_v1"
            )));
        }
        map.insert(key.to_owned(), val);
        Ok(())
    };

    if mask & CE_BIT_EVENT_ID != 0 {
        restore(&mut map, "event_id", Value::String(event_id.to_owned()))?;
    }
    if mask & CE_BIT_TS != 0 {
        restore(&mut map, "ts", Value::String(ts.to_owned()))?;
    }
    if mask & CE_BIT_EVENT_TYPE != 0 {
        restore(&mut map, "event_type", Value::String(event_type.to_owned()))?;
    }
    if mask & CE_BIT_ACTOR != 0 {
        restore(&mut map, "actor", Value::String(actor.to_owned()))?;
    }
    if mask & CE_BIT_TASK_ID != 0 {
        let sid = subject_id
            .filter(|_| subject_kind == Some("task"))
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                error::DecapodError::ValidationError(format!(
                    "COMPACT_EVENT_ENVELOPE: event '{event_id}' missing task subject_id for _ce_v1"
                ))
            })?;
        restore(&mut map, "task_id", Value::String(sid.to_owned()))?;
    }
    if mask & CE_BIT_CANDIDATE_SHA != 0 {
        let sid = subject_id
            .filter(|_| subject_kind == Some("commit"))
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                error::DecapodError::ValidationError(format!(
                    "COMPACT_EVENT_ENVELOPE: event '{event_id}' missing commit subject_id for _ce_v1"
                ))
            })?;
        restore(&mut map, "candidate_sha", Value::String(sid.to_owned()))?;
    }
    if mask & CE_BIT_STATUS_SUCCESS != 0 {
        restore(&mut map, "status", Value::String("success".to_owned()))?;
    }
    if mask & CE_BIT_ACTOR_ID_EQ_ACTOR != 0 {
        restore(&mut map, "actor_id", Value::String(actor.to_owned()))?;
    }
    if mask & CE_BIT_SCHEMA_V1_1_0 != 0 {
        restore(
            &mut map,
            "schema_version",
            Value::String("1.1.0".to_owned()),
        )?;
    }
    if mask & CE_BIT_DB_ID_DECAPOD != 0 {
        restore(
            &mut map,
            "db_id",
            Value::String(schemas::LOCAL_DB_NAME.to_owned()),
        )?;
    }
    if mask & CE_BIT_NULL_SESSION_ID != 0 {
        restore(&mut map, "session_id", Value::Null)?;
    }
    if mask & CE_BIT_NULL_CORRELATION_ID != 0 {
        restore(&mut map, "correlation_id", Value::Null)?;
    }
    if mask & CE_BIT_NULL_CAUSATION_ID != 0 {
        restore(&mut map, "causation_id", Value::Null)?;
    }
    if mask & CE_BIT_NULL_IDEMPOTENCY_KEY != 0 {
        restore(&mut map, "idempotency_key", Value::Null)?;
    }
    if mask & CE_BIT_NULL_INTENT_REF != 0 {
        restore(&mut map, "intent_ref", Value::Null)?;
    }
    if mask & CE_BIT_EMPTY_REQUEST_ID != 0 {
        restore(&mut map, "request_id", Value::String(String::new()))?;
    }
    if mask & CE_BIT_EMPTY_CALLER_AGENT_ID != 0 {
        restore(&mut map, "caller_agent_id", Value::String(String::new()))?;
    }

    Ok(Value::Object(map))
}

#[derive(Debug)]
struct CanonicalEventShape {
    ts: String,
    event_type: String,
    payload: Value,
    actor: String,
    node_id: Option<String>,
}

fn load_canonical_event_shape(
    conn: &Connection,
    stream: &str,
    event_id: &str,
) -> Result<Option<CanonicalEventShape>, error::DecapodError> {
    let existing = conn
        .query_row(
            "SELECT ts, event_type, payload, actor, subject_kind, subject_id
             FROM events WHERE stream = ?1 AND event_id = ?2",
            params![stream, event_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                ))
            },
        )
        .optional()?;
    let Some((ts, event_type, payload, actor, subject_kind, node_id)) = existing else {
        return Ok(None);
    };
    let payload = reconstruct_stored_payload(
        stream,
        event_id,
        &ts,
        &event_type,
        &actor,
        subject_kind.as_deref(),
        node_id.as_deref(),
        &payload,
    )
    .map_err(|e| {
        error::DecapodError::ValidationError(format!(
            "invalid canonical {stream} event payload for '{event_id}': {e}"
        ))
    })?;
    Ok(Some(CanonicalEventShape {
        ts,
        event_type,
        payload,
        actor,
        node_id,
    }))
}

fn canonical_event_matches(
    stream: &str,
    existing: &CanonicalEventShape,
    incoming: &Value,
) -> Result<bool, error::DecapodError> {
    if existing.payload == *incoming {
        return Ok(true);
    }

    // Some pre-boundary stream writers stored the domain payload separately
    // from the common event envelope columns. Compare that representation
    // semantically so an upgrade does not mistake a storage-shape change for
    // a conflicting event identity.
    let incoming_payload = incoming.get("payload");
    let incoming_ts = incoming
        .get("ts")
        .and_then(Value::as_str)
        .unwrap_or("1970-01-01T00:00:00Z");
    let incoming_event_type = incoming
        .get("event_type")
        .or_else(|| incoming.get("op"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let incoming_actor = incoming
        .get("actor")
        .or_else(|| incoming.get("actor_id"))
        .and_then(Value::as_str)
        .unwrap_or("decapod");
    let envelope_matches = incoming_payload == Some(&existing.payload)
        && incoming_ts == existing.ts
        && incoming_event_type == existing.event_type
        && incoming_actor == existing.actor;
    if !envelope_matches || stream != FEDERATION {
        return Ok(envelope_matches);
    }
    Ok(incoming.get("node_id").and_then(Value::as_str) == existing.node_id.as_deref())
}

#[cfg(test)]
#[path = "../../../tests/unit/core/events_tests.rs"]
mod tests;
