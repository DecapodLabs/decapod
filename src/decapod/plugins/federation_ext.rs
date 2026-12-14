use crate::core::broker::DbBroker;
use crate::core::error;
use crate::plugins::federation::{FederationNode, federation_db_path};
use std::path::Path;

pub fn list_nodes(
    root: &Path,
    node_type: Option<String>,
    status: Option<String>,
    priority: Option<String>,
    scope: Option<String>,
) -> Result<Vec<FederationNode>, error::DecapodError> {
    list_nodes_with_limit(root, node_type, status, priority, scope, None, None)
}

pub(crate) fn context_nodes(
    root: &Path,
    scopes: &std::collections::BTreeSet<String>,
) -> Result<Vec<FederationNode>, error::DecapodError> {
    list_nodes_with_limit(root, None, None, None, None, Some(257), Some(scopes))
}

/// Bounded read of historical (`deprecated`/`superseded`) decisions and
/// `observation` nodes in scope so `resolve_context` can evaluate point-in-time
/// `as_of` windows and surface bounded historical/dispute references without
/// consuming the active candidate budget (#2051).
pub(crate) fn context_temporal_audit_nodes(
    root: &Path,
    scopes: &std::collections::BTreeSet<String>,
) -> Result<Vec<FederationNode>, error::DecapodError> {
    if scopes.is_empty() {
        return Ok(Vec::new());
    }
    let broker = DbBroker::new(root);
    let db_path = federation_db_path(root);
    if !db_path.is_file() {
        return Ok(Vec::new());
    }
    broker.with_conn(&db_path, "decapod", None, "federation.list", |conn| {
        let mut param_values: Vec<Box<dyn crate::core::db::types::ToSql>> = vec![];
        let placeholders = scopes
            .iter()
            .map(|scope| {
                param_values.push(Box::new(scope.clone()));
                format!("?{}", param_values.len())
            })
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT id, node_type, status, priority, confidence, title, body, scope, tags,
                    created_at, updated_at, effective_from, effective_to, actor,
                    (SELECT COALESCE(json_group_array(json_extract(metadata, '$.source')), '[]')
                     FROM (SELECT metadata FROM node_edges
                           WHERE source_id = nodes.id AND edge_type = 'source'
                           ORDER BY json_extract(metadata, '$.source'))) AS sources_json
             FROM nodes
             WHERE scope IN ({placeholders})
               AND (
                    (node_type IN ('decision','preference','lesson') AND status IN ('deprecated','superseded'))
                 OR (node_type = 'observation' AND status IN ('active','disputed','deprecated','superseded'))
               )
             ORDER BY updated_at DESC, id ASC
             LIMIT 128"
        );
        let mut stmt = conn.prepare(&sql)?;
        let params_refs: Vec<&dyn crate::core::db::types::ToSql> =
            param_values.iter().map(|b| b.as_ref()).collect();
        let rows = stmt.query_map(params_refs.as_slice(), |row| {
            Ok(FederationNode {
                id: row.get(0)?,
                node_type: row.get(1)?,
                status: row.get(2)?,
                priority: row.get(3)?,
                confidence: row.get(4)?,
                title: row.get(5)?,
                body: row.get(6)?,
                scope: row.get(7)?,
                tags: row.get(8)?,
                created_at: row.get(9)?,
                updated_at: row.get(10)?,
                effective_from: row.get(11)?,
                effective_to: row.get(12)?,
                actor: row.get(13)?,
                sources: Some(
                    serde_json::from_str(&row.get::<_, String>(14)?).map_err(|e| {
                        crate::core::db::Error::FromSqlConversionFailure(
                            14,
                            crate::core::db::types::Type::Text,
                            Box::new(e),
                        )
                    })?,
                ),
                edges: None,
            })
        })?;
        let mut nodes = Vec::new();
        for r in rows {
            nodes.push(r?);
        }
        Ok(nodes)
    })
}

#[derive(Debug, Clone)]
pub(crate) struct FederationEventMeta {
    pub seq: u64,
    pub event_id: String,
    pub event_type: String,
    pub payload: serde_json::Value,
}

/// Keyset-paginated read of canonical `events` (`stream = 'federation'`)
/// ordered strictly by `(seq, event_id)` (never SQL `rowid`), grouped by
/// `node_id` so context projection can bind exact evolution lineage and
/// separated temporal facets (#2051).
pub(crate) fn context_federation_events(
    root: &Path,
) -> Result<std::collections::BTreeMap<String, Vec<FederationEventMeta>>, error::DecapodError> {
    let broker = DbBroker::new(root);
    let db_path = federation_db_path(root);
    if !db_path.is_file() {
        return Ok(std::collections::BTreeMap::new());
    }
    broker.with_conn(&db_path, "decapod", None, "federation.list", |conn| {
        let has_events: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='events'",
            [],
            |row| row.get(0),
        )?;
        if has_events == 0 {
            return Ok(std::collections::BTreeMap::new());
        }
        let mut by_node: std::collections::BTreeMap<String, Vec<FederationEventMeta>> =
            std::collections::BTreeMap::new();
        let mut last_seq = 0u64;
        let mut last_event_id = String::new();
        loop {
            let mut stmt = conn.prepare(
                "SELECT seq, event_id, ts, event_type, actor, subject_kind, subject_id, payload
                 FROM events
                 WHERE stream = 'federation'
                   AND (seq > ?1 OR (seq = ?1 AND event_id > ?2))
                 ORDER BY seq ASC, event_id ASC
                 LIMIT 512",
            )?;
            let rows =
                stmt.query_map(crate::core::db::params![last_seq, last_event_id], |row| {
                    Ok((
                        row.get::<_, u64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, Option<String>>(5)?,
                        row.get::<_, Option<String>>(6)?,
                        row.get::<_, String>(7)?,
                    ))
                })?;
            let batch = rows.collect::<Result<Vec<_>, _>>()?;
            if batch.is_empty() {
                break;
            }
            let last = batch.last().expect("non-empty batch");
            last_seq = last.0;
            last_event_id = last.1.clone();
            for (seq, event_id, ts, ev_type, actor, subject_kind, subject_id, raw) in batch {
                let Ok(reconstructed) = crate::core::events::reconstruct_stored_payload(
                    crate::core::events::FEDERATION,
                    &event_id,
                    &ts,
                    &ev_type,
                    &actor,
                    subject_kind.as_deref(),
                    subject_id.as_deref(),
                    &raw,
                ) else {
                    continue;
                };
                let inner = reconstructed
                    .get("payload")
                    .cloned()
                    .unwrap_or_else(|| reconstructed.clone());
                let node_id = subject_id
                    .or_else(|| {
                        reconstructed
                            .get("node_id")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_string)
                    })
                    .or_else(|| {
                        inner
                            .get("old_id")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_string)
                    });
                if let Some(nid) = node_id {
                    by_node.entry(nid).or_default().push(FederationEventMeta {
                        seq,
                        event_id,
                        event_type: ev_type,
                        payload: inner,
                    });
                }
            }
        }
        Ok(by_node)
    })
}

fn list_nodes_with_limit(
    root: &Path,
    node_type: Option<String>,
    status: Option<String>,
    priority: Option<String>,
    scope: Option<String>,
    limit: Option<usize>,
    scopes: Option<&std::collections::BTreeSet<String>>,
) -> Result<Vec<FederationNode>, error::DecapodError> {
    let broker = DbBroker::new(root);
    let db_path = federation_db_path(root);

    broker.with_conn(&db_path, "decapod", None, "federation.list", |conn| {
        let mut conditions = vec!["1=1".to_string()];
        let mut param_values: Vec<Box<dyn crate::core::db::types::ToSql>> = vec![];
        if let Some(scopes) = scopes {
            conditions.push("node_type IN ('decision','preference','lesson') AND status IN ('active','disputed')".into());
            let placeholders = scopes.iter().map(|scope| {
                param_values.push(Box::new(scope.clone())); format!("?{}", param_values.len())
            }).collect::<Vec<_>>().join(",");
            conditions.push(format!("scope IN ({placeholders})"));
        }

        if let Some(ref nt) = node_type {
            let idx = param_values.len() + 1;
            conditions.push(format!("node_type = ?{idx}"));
            param_values.push(Box::new(nt.clone()));
        }
        if let Some(ref s) = status {
            let idx = param_values.len() + 1;
            conditions.push(format!("status = ?{idx}"));
            param_values.push(Box::new(s.clone()));
        }
        if let Some(ref p) = priority {
            let idx = param_values.len() + 1;
            conditions.push(format!("priority = ?{idx}"));
            param_values.push(Box::new(p.clone()));
        }
        if let Some(ref sc) = scope {
            let idx = param_values.len() + 1;
            conditions.push(format!("scope = ?{idx}"));
            param_values.push(Box::new(sc.clone()));
        }

        let sql = format!(
            "SELECT id, node_type, status, priority, confidence, title, body, scope, tags,
                        created_at, updated_at, effective_from, effective_to, actor,
                        (SELECT COALESCE(json_group_array(json_extract(metadata, '$.source')), '[]')
                         FROM (SELECT metadata FROM node_edges
                               WHERE source_id = nodes.id AND edge_type = 'source'
                               ORDER BY json_extract(metadata, '$.source'))) AS sources_json
                 FROM nodes WHERE {} ORDER BY updated_at DESC, id {}",
            conditions.join(" AND "),
            limit
                .map(|limit| format!("LIMIT {limit}"))
                .unwrap_or_default()
        );

        let mut stmt = conn.prepare(&sql)?;
        let params_refs: Vec<&dyn crate::core::db::types::ToSql> =
            param_values.iter().map(|b| b.as_ref()).collect();

        let rows = stmt.query_map(params_refs.as_slice(), |row| {
            Ok(FederationNode {
                id: row.get(0)?,
                node_type: row.get(1)?,
                status: row.get(2)?,
                priority: row.get(3)?,
                confidence: row.get(4)?,
                title: row.get(5)?,
                body: row.get(6)?,
                scope: row.get(7)?,
                tags: row.get(8)?,
                created_at: row.get(9)?,
                updated_at: row.get(10)?,
                effective_from: row.get(11)?,
                effective_to: row.get(12)?,
                actor: row.get(13)?,
                sources: Some(
                    serde_json::from_str(&row.get::<_, String>(14)?).map_err(|e| {
                        crate::core::db::Error::FromSqlConversionFailure(
                            14,
                            crate::core::db::types::Type::Text,
                            Box::new(e),
                        )
                    })?,
                ),
                edges: None,
            })
        })?;

        let mut nodes = Vec::new();
        for r in rows {
            nodes.push(r?);
        }
        Ok(nodes)
    })
}

/// Return a deterministic map of `new_node_id -> superseded_target_id` from
/// federation `node_edges` (`edge_type = 'supersedes'`) for context projection.
pub(crate) fn context_supersedes_map(
    root: &Path,
) -> Result<std::collections::BTreeMap<String, String>, error::DecapodError> {
    let broker = DbBroker::new(root);
    let db_path = federation_db_path(root);
    if !db_path.is_file() {
        return Ok(std::collections::BTreeMap::new());
    }
    broker.with_conn(&db_path, "decapod", None, "federation.list", |conn| {
        let has_edges: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='node_edges'",
            [],
            |row| row.get(0),
        )?;
        if has_edges == 0 {
            return Ok(std::collections::BTreeMap::new());
        }
        let mut stmt = conn.prepare(
            "SELECT source_id, target_id FROM node_edges WHERE edge_type = 'supersedes' ORDER BY created_at ASC, id ASC LIMIT 1024",
        )?;
        let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
        let mut map = std::collections::BTreeMap::new();
        for row in rows {
            let (source_id, target_id) = row?;
            map.insert(source_id, target_id);
        }
        Ok(map)
    })
}
