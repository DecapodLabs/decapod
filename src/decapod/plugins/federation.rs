use crate::core::broker::DbBroker;
use crate::core::db::{Connection, OptionalExtension, params};
use crate::core::error;
use crate::core::schemas;
use crate::core::store::Store;
use crate::core::todo;
use clap::{Parser, Subcommand, ValueEnum};
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

// --- Constants ---

const VALID_NODE_TYPES: &[&str] = &[
    "decision",
    "commitment",
    "person",
    "preference",
    "lesson",
    "project",
    "handoff",
    "observation",
];

const CRITICAL_NODE_TYPES: &[&str] = &["decision", "commitment"];

const VALID_STATUSES: &[&str] = &["active", "superseded", "deprecated", "disputed"];

const VALID_PRIORITIES: &[&str] = &["critical", "notable", "background"];

const VALID_CONFIDENCES: &[&str] = &["human_confirmed", "agent_inferred", "imported"];

const VALID_EDGE_TYPES: &[&str] = &["relates_to", "depends_on", "supersedes", "invalidated_by"];

fn append_federation_event(
    conn: &Connection,
    event_id: &str,
    ts: &str,
    subject_id: Option<&str>,
    event_type: &str,
    payload: &JsonValue,
    actor: &str,
) -> Result<(), error::DecapodError> {
    let event = serde_json::json!({
        "event_id": event_id,
        "ts": ts,
        "node_id": subject_id,
        "event_type": event_type,
        "payload": payload,
        "actor": actor,
    });
    crate::core::events::append_on_conn(conn, crate::core::events::FEDERATION, &event)?;
    Ok(())
}

// --- CLI ---

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
pub enum OutputFormat {
    Text,
    Json,
}

#[derive(Parser, Debug)]
#[clap(
    name = "federation",
    about = "Governed agent memory — typed knowledge graph with provenance and lifecycle."
)]
pub struct FederationCli {
    #[clap(long, global = true, value_enum, default_value = "text")]
    pub format: OutputFormat,
    #[clap(subcommand)]
    pub command: FederationCommand,
}

#[derive(Subcommand, Debug)]
pub enum FederationCommand {
    /// Add a new memory node.
    Add {
        /// Node title
        #[clap(long)]
        title: String,
        /// Node type: decision, commitment, person, preference, lesson, project, handoff, observation
        #[clap(long = "type")]
        node_type: String,
        /// Priority: critical, notable, background
        #[clap(long, default_value = "notable")]
        priority: String,
        /// Confidence: human_confirmed, agent_inferred, imported
        #[clap(long, default_value = "agent_inferred")]
        confidence: String,
        /// Markdown body content
        #[clap(long, default_value = "")]
        body: String,
        /// Comma-separated provenance sources (scheme-prefixed: file:, url:, cmd:, commit:, event:, xrepo:)
        #[clap(long, default_value = "")]
        sources: String,
        /// Comma-separated tags
        #[clap(long, default_value = "")]
        tags: String,
        /// Scope: repo, user
        #[clap(long, default_value = "repo")]
        scope: String,
        /// When this claim became valid (ISO 8601)
        #[clap(long)]
        effective_from: Option<String>,
        /// Explicit actor override (must match authenticated DECAPOD_AGENT_ID when present; defaults to 'decapod' when omitted)
        #[clap(long)]
        actor: Option<String>,
    },
    /// Get a node by ID (with sources and edges).
    Get {
        #[clap(long)]
        id: String,
    },
    /// List nodes with filters.
    List {
        #[clap(long = "type")]
        node_type: Option<String>,
        #[clap(long)]
        status: Option<String>,
        #[clap(long)]
        priority: Option<String>,
        #[clap(long)]
        scope: Option<String>,
    },
    /// Search nodes by title and body text.
    Search {
        #[clap(long)]
        query: String,
        #[clap(long)]
        scope: Option<String>,
    },
    /// Edit a non-critical node's fields.
    Edit {
        #[clap(long)]
        id: String,
        #[clap(long)]
        title: Option<String>,
        #[clap(long)]
        body: Option<String>,
        #[clap(long)]
        tags: Option<String>,
        #[clap(long)]
        priority: Option<String>,
    },
    /// Supersede a node: transitions old to 'superseded' and creates a supersedes edge.
    Supersede {
        /// The node being superseded
        #[clap(long)]
        id: String,
        /// The new node that supersedes it
        #[clap(long)]
        by: String,
        /// Reason for supersession
        #[clap(long, default_value = "")]
        reason: String,
    },
    /// Mark a node as deprecated.
    Deprecate {
        #[clap(long)]
        id: String,
        #[clap(long, default_value = "")]
        reason: String,
    },
    /// Mark a node as disputed.
    Dispute {
        #[clap(long)]
        id: String,
        #[clap(long, default_value = "")]
        reason: String,
    },
    /// Add a typed edge between nodes.
    Link {
        /// Source node ID
        #[clap(long)]
        source: String,
        /// Target node ID
        #[clap(long)]
        target: String,
        /// Edge type: relates_to, depends_on, supersedes, invalidated_by
        #[clap(long = "type")]
        edge_type: String,
    },
    /// Remove an edge by ID.
    Unlink {
        #[clap(long)]
        id: String,
    },
    /// Show node neighborhood (graph traversal).
    Graph {
        #[clap(long)]
        id: String,
        /// Traversal depth
        #[clap(long, default_value = "1")]
        depth: u32,
    },
    /// Add a provenance source to an existing node.
    SourcesAdd {
        /// Node ID to add source to
        #[clap(long)]
        id: String,
        /// Provenance source (scheme-prefixed: file:, url:, cmd:, commit:, event:, xrepo:)
        #[clap(long)]
        source: String,
    },
    /// Initialize federation DB and events file (no-op if already initialized).
    Init,
    /// Export Obsidian-compatible vault notes under federation/vault/.
    VaultExport,
    /// Build deterministic index file at federation/_index.md.
    IndexBuild,
    /// Export deterministic graph file at federation/_graph.json.
    GraphExport,
    /// Rebuild federation projection tables deterministically from the
    /// canonical `events` stream (`stream = 'federation'`) in decapod.db.
    Rebuild,
    /// Print the JSON schema for the federation subsystem.
    Schema,
}

// --- Data Types ---

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct FederationNode {
    pub id: String,
    pub node_type: String,
    pub status: String,
    pub priority: String,
    pub confidence: String,
    pub title: String,
    pub body: String,
    pub scope: String,
    pub tags: String,
    pub created_at: String,
    pub updated_at: String,
    pub effective_from: Option<String>,
    pub effective_to: Option<String>,
    pub actor: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sources: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edges: Option<Vec<FederationEdge>>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct FederationEdge {
    pub id: String,
    pub source_id: String,
    pub target_id: String,
    pub edge_type: String,
    pub created_at: String,
    pub actor: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
struct FederationEvent {
    event_id: String,
    ts: String,
    event_type: String,
    #[serde(default = "default_federation_event_status")]
    status: String,
    node_id: Option<String>,
    payload: JsonValue,
    actor: String,
}

fn default_federation_event_status() -> String {
    "success".to_string()
}

// --- Helpers ---

fn now_ts() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!("{secs}Z")
}

pub fn federation_db_path(root: &Path) -> PathBuf {
    root.join(schemas::LOCAL_DB_NAME)
}

fn federation_derived_dir(root: &Path) -> PathBuf {
    root.join("federation")
}

fn federation_vault_dir(root: &Path) -> PathBuf {
    federation_derived_dir(root).join("vault")
}

fn federation_index_path(root: &Path) -> PathBuf {
    federation_derived_dir(root).join("_index.md")
}

fn federation_graph_path(root: &Path) -> PathBuf {
    federation_derived_dir(root).join("_graph.json")
}

fn validate_node_type(t: &str) -> Result<(), error::DecapodError> {
    if !VALID_NODE_TYPES.contains(&t) {
        return Err(error::DecapodError::ValidationError(format!(
            "Invalid node_type '{}'. Must be one of: {}",
            t,
            VALID_NODE_TYPES.join(", ")
        )));
    }
    Ok(())
}

fn validate_status(s: &str) -> Result<(), error::DecapodError> {
    if !VALID_STATUSES.contains(&s) {
        return Err(error::DecapodError::ValidationError(format!(
            "Invalid status '{}'. Must be one of: {}",
            s,
            VALID_STATUSES.join(", ")
        )));
    }
    Ok(())
}

fn validate_priority(p: &str) -> Result<(), error::DecapodError> {
    if !VALID_PRIORITIES.contains(&p) {
        return Err(error::DecapodError::ValidationError(format!(
            "Invalid priority '{}'. Must be one of: {}",
            p,
            VALID_PRIORITIES.join(", ")
        )));
    }
    Ok(())
}

fn validate_confidence(c: &str) -> Result<(), error::DecapodError> {
    if !VALID_CONFIDENCES.contains(&c) {
        return Err(error::DecapodError::ValidationError(format!(
            "Invalid confidence '{}'. Must be one of: {}",
            c,
            VALID_CONFIDENCES.join(", ")
        )));
    }
    Ok(())
}

fn validate_edge_type(t: &str) -> Result<(), error::DecapodError> {
    if !VALID_EDGE_TYPES.contains(&t) {
        return Err(error::DecapodError::ValidationError(format!(
            "Invalid edge_type '{}'. Must be one of: {}",
            t,
            VALID_EDGE_TYPES.join(", ")
        )));
    }
    Ok(())
}

fn validate_provenance(source: &str) -> Result<(), error::DecapodError> {
    if source.starts_with("xrepo:") {
        crate::core::federation_group::parse_xrepo_ref(source)?;
        return Ok(());
    }
    let prov_re = fancy_regex::Regex::new(
        r"^(file:[^#]+(#L\d+(-L\d+)?)?|url:[^ ]+|cmd:[^ ]+|commit:[a-f0-9]+|event:.+)$",
    )
    .unwrap();

    if !prov_re.is_match(source).unwrap_or(false) {
        return Err(error::DecapodError::ValidationError(format!(
            "Invalid provenance source: '{source}'. Must match scheme (file:|url:|cmd:|commit:|event:|xrepo:)"
        )));
    }
    Ok(())
}

const SOURCE_EDGE_TYPE: &str = "source";

fn source_metadata_json(source: &str) -> String {
    serde_json::json!({ "source": source }).to_string()
}

fn source_string_from_metadata(metadata: &str) -> Option<String> {
    serde_json::from_str::<JsonValue>(metadata)
        .ok()
        .and_then(|v| {
            v.get("source")
                .and_then(|s| s.as_str())
                .map(|s| s.to_string())
        })
}

fn is_critical(node_type: &str, priority: &str) -> bool {
    CRITICAL_NODE_TYPES.contains(&node_type) || priority == "critical"
}

fn node_exists(conn: &Connection, id: &str) -> Result<bool, error::DecapodError> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM nodes WHERE id = ?1",
        params![id],
        |r| r.get(0),
    )?;
    Ok(count > 0)
}

pub fn find_node_by_source(
    store: &Store,
    source_pattern: &str,
) -> Result<Option<String>, error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = federation_db_path(&store.root);

    broker.with_conn(
        &db_path,
        "decapod",
        None,
        "federation.find_by_source",
        |conn| {
            let node_id: Option<String> = conn
                .query_row(
                    "SELECT n.id FROM nodes n
             JOIN node_edges e ON n.id = e.source_id
             WHERE e.edge_type = 'source'
               AND json_extract(e.metadata, '$.source') = ?1
             LIMIT 1",
                    params![source_pattern],
                    |row| row.get(0),
                )
                .optional()?;
            Ok(node_id)
        },
    )
}

fn get_node_type_and_priority(
    conn: &Connection,
    id: &str,
) -> Result<(String, String), error::DecapodError> {
    conn.query_row(
        "SELECT node_type, priority FROM nodes WHERE id = ?1",
        params![id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .map_err(|_| error::DecapodError::NotFound(format!("Node '{id}' not found")))
}

fn get_node_status(conn: &Connection, id: &str) -> Result<String, error::DecapodError> {
    conn.query_row(
        "SELECT status FROM nodes WHERE id = ?1",
        params![id],
        |row| row.get(0),
    )
    .map_err(|_| error::DecapodError::NotFound(format!("Node '{id}' not found")))
}

fn read_node_full(conn: &Connection, id: &str) -> Result<FederationNode, error::DecapodError> {
    let node = conn
        .query_row(
            "SELECT id, node_type, status, priority, confidence, title, body, scope, tags,
                    created_at, updated_at, effective_from, effective_to, actor
             FROM nodes WHERE id = ?1",
            params![id],
            |row| {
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
                    sources: None,
                    edges: None,
                })
            },
        )
        .map_err(|_| error::DecapodError::NotFound(format!("Node '{id}' not found")))?;

    // Fetch sources (stored as node_edges with edge_type = 'source')
    let mut stmt = conn.prepare(
        "SELECT metadata FROM node_edges
         WHERE source_id = ?1 AND edge_type = 'source'
         ORDER BY json_extract(metadata, '$.source')",
    )?;
    let sources: Vec<String> = stmt
        .query_map(params![id], |row| row.get::<_, String>(0))?
        .filter_map(|r| r.ok())
        .filter_map(|meta| source_string_from_metadata(&meta))
        .collect();

    // Fetch relationship edges (both directions); exclude provenance self-edges
    let mut edge_stmt = conn.prepare(
        "SELECT id, source_id, target_id, edge_type, created_at, actor
             FROM node_edges
             WHERE (source_id = ?1 OR target_id = ?1) AND edge_type != 'source'",
    )?;
    let edges: Vec<FederationEdge> = edge_stmt
        .query_map(params![id], |row| {
            Ok(FederationEdge {
                id: row.get(0)?,
                source_id: row.get(1)?,
                target_id: row.get(2)?,
                edge_type: row.get(3)?,
                created_at: row.get(4)?,
                actor: row.get(5)?,
            })
        })?
        .filter_map(|r| r.ok())
        .collect();

    Ok(FederationNode {
        sources: Some(sources),
        edges: Some(edges),
        ..node
    })
}

// --- Initialization ---

pub fn initialize_federation_db(root: &Path) -> Result<(), error::DecapodError> {
    todo::initialize_todo_db(root)?;
    let db_path = federation_db_path(root);
    let broker = DbBroker::new(root);
    broker.with_conn(
        &db_path,
        "decapod",
        None,
        "federation.init",
        init_federation_on_conn,
    )
}

pub(crate) fn ensure_federation_schema_on_conn(
    conn: &Connection,
) -> Result<(), error::DecapodError> {
    if !conn.has_table("nodes")? || !conn.has_table("node_edges")? {
        init_federation_on_conn(conn)?;
    }
    Ok(())
}

fn init_federation_on_conn(conn: &Connection) -> Result<(), error::DecapodError> {
    conn.execute_batch(schemas::MEMORY_DB_SCHEMA_META)?;
    conn.execute_batch(schemas::MEMORY_DB_SCHEMA_NODES)?;
    conn.execute_batch(schemas::MEMORY_DB_SCHEMA_NODE_EDGES)?;
    crate::core::events::ensure_tables(conn)?;

    // Indexes (node_edges indexes are part of MEMORY_DB_SCHEMA_NODE_EDGES)
    conn.execute_batch(schemas::MEMORY_DB_INDEX_NODES_TYPE)?;
    conn.execute_batch(schemas::MEMORY_DB_INDEX_NODES_STATUS)?;
    conn.execute_batch(schemas::MEMORY_DB_INDEX_NODES_SCOPE)?;
    conn.execute_batch(schemas::MEMORY_DB_INDEX_NODES_PRIORITY)?;
    conn.execute_batch(schemas::MEMORY_DB_INDEX_NODES_UPDATED)?;

    // Version tracking
    conn.execute(
        "INSERT INTO meta(namespace, key, value) VALUES(?1, 'schema_version', ?2)
         ON CONFLICT(namespace, key) DO UPDATE SET value=excluded.value",
        params![
            schemas::FEDERATION_META_NAMESPACE,
            schemas::MEMORY_SCHEMA_VERSION.to_string()
        ],
    )?;
    Ok(())
}

// --- Core Operations ---

#[allow(clippy::too_many_arguments)]
pub fn add_node(
    store: &Store,
    title: &str,
    node_type: &str,
    priority: &str,
    confidence: &str,
    body: &str,
    sources_str: &str,
    tags: &str,
    scope: &str,
    effective_from: Option<&str>,
    actor: &str,
) -> Result<FederationNode, error::DecapodError> {
    add_node_with_connection(
        store,
        None,
        title,
        node_type,
        priority,
        confidence,
        body,
        sources_str,
        tags,
        scope,
        effective_from,
        actor,
    )
}

/// Materialize a task's system-authored commitment in its canonical transaction.
/// The ordinary federation operation retains its separate authorization path.
pub(crate) fn record_task_commitment_on_conn(
    conn: &Connection,
    store: &Store,
    task_id: &str,
    title: &str,
    description: &str,
    priority: &str,
    tags: &str,
) -> Result<FederationNode, error::DecapodError> {
    ensure_federation_schema_on_conn(conn)?;
    let display = format!("Task: {title}");
    let display = if display.len() <= crate::core::storage_contracts::MAX_TITLE_BYTES {
        &display
    } else {
        title
    };
    add_node_with_connection(
        store,
        Some(conn),
        display,
        "commitment",
        "notable",
        "agent_inferred",
        &format!("Task {task_id} created with priority {priority}. Description: {description}"),
        &format!("event:{task_id}"),
        tags,
        "repo",
        None,
        "decapod",
    )
}

#[allow(clippy::too_many_arguments)]
fn add_node_with_connection(
    store: &Store,
    conn: Option<&Connection>,
    title: &str,
    node_type: &str,
    priority: &str,
    confidence: &str,
    body: &str,
    sources_str: &str,
    tags: &str,
    scope: &str,
    effective_from: Option<&str>,
    actor: &str,
) -> Result<FederationNode, error::DecapodError> {
    validate_node_type(node_type)?;
    validate_priority(priority)?;
    validate_confidence(confidence)?;

    // Parse and validate sources
    let sources: Vec<String> = if sources_str.is_empty() {
        vec![]
    } else {
        sources_str
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    };

    for src in &sources {
        validate_provenance(src)?;
    }
    crate::core::storage_contracts::validate_federation_node_write(
        title,
        node_type,
        priority,
        confidence,
        body,
        &sources,
        tags,
        scope,
        effective_from,
        actor,
    )?;

    // Enforce provenance for critical types
    if is_critical(node_type, priority) && sources.is_empty() {
        return Err(error::DecapodError::ValidationError(format!(
            "Provenance required: node_type='{node_type}' with priority='{priority}' requires at least one source (file:|url:|cmd:|commit:|event:|xrepo:)"
        )));
    }

    let now = now_ts();
    let node_id = format!("F_{}", crate::core::ulid::new_ulid());
    let event_id = crate::core::ulid::new_ulid();

    let payload_json = serde_json::json!({
        "title": title,
        "node_type": node_type,
        "priority": priority,
        "confidence": confidence,
        "body": body,
        "sources": sources,
        "tags": tags,
        "scope": scope,
        "effective_from": effective_from,
        "dir_path": store.root.to_string_lossy().to_string(),
    });

    let write = |conn: &Connection| {
        conn.execute(
            "INSERT INTO nodes(id, node_type, status, priority, confidence, title, body, scope, tags, created_at, updated_at, effective_from, dir_path, actor)
             VALUES(?1, ?2, 'active', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                node_id, node_type, priority, confidence, title, body, scope, tags,
                now, now, effective_from, store.root.to_string_lossy().to_string(), actor
            ],
        )?;

        // Insert sources as node_edges (edge_type = 'source', metadata = {"source":...})
        for src in &sources {
            let src_id = format!("FS_{}", crate::core::ulid::new_ulid());
            let meta = source_metadata_json(src);
            conn.execute(
                "INSERT INTO node_edges(id, source_id, target_id, edge_type, metadata, created_at, actor)
                 VALUES(?1, ?2, ?2, ?3, ?4, ?5, 'decapod')",
                params![src_id, node_id, SOURCE_EDGE_TYPE, meta, now],
            )?;
        }

        append_federation_event(
            conn,
            &event_id,
            &now,
            Some(&node_id),
            "node.create",
            &payload_json,
            actor,
        )?;

        Ok(FederationNode {
            id: node_id.clone(),
            node_type: node_type.to_string(),
            status: "active".to_string(),
            priority: priority.to_string(),
            confidence: confidence.to_string(),
            title: title.to_string(),
            body: body.to_string(),
            scope: scope.to_string(),
            tags: tags.to_string(),
            created_at: now.clone(),
            updated_at: now.clone(),
            effective_from: effective_from.map(|s| s.to_string()),
            effective_to: None,
            actor: actor.to_string(),
            sources: Some(sources.clone()),
            edges: Some(vec![]),
        })
    };
    match conn {
        Some(conn) => write(conn),
        None => DbBroker::new(&store.root).with_transaction(
            &federation_db_path(&store.root),
            actor,
            None,
            "federation.add",
            write,
        ),
    }
}

pub fn edit_node(
    store: &Store,
    id: &str,
    title: Option<&str>,
    body: Option<&str>,
    tags: Option<&str>,
    priority: Option<&str>,
) -> Result<(), error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = federation_db_path(&store.root);

    if let Some(p) = priority {
        validate_priority(p)?;
    }

    let now = now_ts();

    broker.with_transaction(&db_path, "decapod", None, "federation.edit", |conn| {
        // Check node exists and is not critical
        let (nt, pri) = get_node_type_and_priority(conn, id)?;
        if is_critical(&nt, &pri) {
            return Err(error::DecapodError::ValidationError(format!(
                "Cannot edit critical node '{id}' (type={nt}, priority={pri}). Use 'supersede' instead."
            )));
        }

        let status = get_node_status(conn, id)?;
        if status != "active" {
            return Err(error::DecapodError::ValidationError(format!(
                "Cannot edit node '{id}' with status '{status}'. Only active nodes can be edited."
            )));
        }

        // Build dynamic update
        let mut sets = vec!["updated_at = ?1".to_string()];
        let mut param_idx = 2u32;
        let mut param_values: Vec<Box<dyn crate::core::db::types::ToSql>> = vec![Box::new(now.clone())];

        if let Some(t) = title {
            sets.push(format!("title = ?{param_idx}"));
            param_values.push(Box::new(t.to_string()));
            param_idx += 1;
        }
        if let Some(b) = body {
            sets.push(format!("body = ?{param_idx}"));
            param_values.push(Box::new(b.to_string()));
            param_idx += 1;
        }
        if let Some(tg) = tags {
            sets.push(format!("tags = ?{param_idx}"));
            param_values.push(Box::new(tg.to_string()));
            param_idx += 1;
        }
        if let Some(p) = priority {
            // Don't allow escalating to critical on edit
            if p == "critical" {
                return Err(error::DecapodError::ValidationError(
                    "Cannot escalate to 'critical' priority via edit. Create a new critical node instead.".to_string(),
                ));
            }
            sets.push(format!("priority = ?{param_idx}"));
            param_values.push(Box::new(p.to_string()));
            param_idx += 1;
        }
        let _ = param_idx; // suppress unused warning

        let sql = format!("UPDATE nodes SET {} WHERE id = ?{}", sets.join(", "), param_values.len() + 1);
        param_values.push(Box::new(id.to_string()));

        let params_refs: Vec<&dyn crate::core::db::types::ToSql> = param_values.iter().map(|b| b.as_ref()).collect();
        conn.execute(&sql, params_refs.as_slice())?;

        // Record event in DB
        let event_id = crate::core::ulid::new_ulid();
        let payload_json = serde_json::json!({
            "title": title,
            "body": body,
            "tags": tags,
            "priority": priority,
        });
        append_federation_event(
            conn,
            &event_id,
            &now,
            Some(id),
            "node.edit",
            &payload_json,
            "decapod",
        )?;


        Ok(())
    })?;

    Ok(())
}

pub fn supersede_node(
    store: &Store,
    old_id: &str,
    new_id: &str,
    reason: &str,
) -> Result<(), error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = federation_db_path(&store.root);
    let now = now_ts();

    broker.with_transaction(&db_path, "decapod", None, "federation.supersede", |conn| {
        // Verify both nodes exist
        if !node_exists(conn, old_id)? {
            return Err(error::DecapodError::NotFound(format!(
                "Node '{old_id}' not found"
            )));
        }
        if !node_exists(conn, new_id)? {
            return Err(error::DecapodError::NotFound(format!(
                "Node '{new_id}' not found"
            )));
        }

        // Old node must be active
        let old_status = get_node_status(conn, old_id)?;
        if old_status != "active" {
            return Err(error::DecapodError::ValidationError(format!(
                "Cannot supersede node '{old_id}' with status '{old_status}'. Only active nodes can be superseded."
            )));
        }

        // Transition old node
        conn.execute(
            "UPDATE nodes SET status = 'superseded', updated_at = ?1, effective_to = ?1 WHERE id = ?2",
            params![now, old_id],
        )?;

        // Create supersedes edge
        let edge_id = format!("FE_{}", crate::core::ulid::new_ulid());
        conn.execute(
            "INSERT INTO node_edges(id, source_id, target_id, edge_type, created_at, actor)
             VALUES(?1, ?2, ?3, 'supersedes', ?4, 'decapod')",
            params![edge_id, new_id, old_id, now],
        )?;

        // Record event
        let event_id = crate::core::ulid::new_ulid();
        let payload_json = serde_json::json!({
            "old_id": old_id,
            "new_id": new_id,
            "reason": reason,
            "edge_id": edge_id,
        });
        append_federation_event(
            conn,
            &event_id,
            &now,
            Some(old_id),
            "node.supersede",
            &payload_json,
            "decapod",
        )?;


        Ok(())
    })?;

    Ok(())
}

pub fn transition_node_status(
    store: &Store,
    id: &str,
    new_status: &str,
    event_type: &str,
    reason: &str,
) -> Result<(), error::DecapodError> {
    validate_status(new_status)?;

    let broker = DbBroker::new(&store.root);
    let db_path = federation_db_path(&store.root);
    let now = now_ts();

    broker.with_transaction(&db_path, "decapod", None, &format!("federation.{event_type}"), |conn| {
        let old_status = get_node_status(conn, id)?;
        if old_status != "active" {
            return Err(error::DecapodError::ValidationError(format!(
                "Cannot transition node '{id}' from '{old_status}' to '{new_status}'. Only active nodes can be transitioned."
            )));
        }

        conn.execute(
            "UPDATE nodes SET status = ?1, updated_at = ?2 WHERE id = ?3",
            params![new_status, now, id],
        )?;

        let event_id = crate::core::ulid::new_ulid();
        let payload_json = serde_json::json!({
            "new_status": new_status,
            "reason": reason,
        });
        append_federation_event(
            conn,
            &event_id,
            &now,
            Some(id),
            event_type,
            &payload_json,
            "decapod",
        )?;


        Ok(())
    })?;

    Ok(())
}

/// Revoke an active or disputed federation node at an explicit effective end
/// boundary (`decision_revoked_at`), preserving the node for historical
/// point-in-time audit while removing operative authority at and after the
/// revocation instant (#2051).
pub fn revoke_node_at(
    store: &Store,
    id: &str,
    revoked_at: Option<&str>,
    reason: &str,
    actor: &str,
) -> Result<(), error::DecapodError> {
    if actor.trim().is_empty() {
        return Err(error::DecapodError::ValidationError(
            "revocation actor cannot be empty".into(),
        ));
    }
    if let Some(ts) = revoked_at {
        let valid_rfc3339 = crate::core::time::parse_rfc3339(ts).is_ok();
        let valid_epoch_z = ts
            .strip_suffix('Z')
            .and_then(|digits| digits.parse::<u64>().ok())
            .is_some();
        if !valid_rfc3339 && !valid_epoch_z {
            return Err(error::DecapodError::ValidationError(format!(
                "invalid decision_revoked_at timestamp '{ts}'; expected RFC3339 with offset or <epoch>Z"
            )));
        }
    }

    let broker = DbBroker::new(&store.root);
    let db_path = federation_db_path(&store.root);
    let now = now_ts();
    let effective_to = revoked_at.unwrap_or(&now).to_string();

    broker.with_transaction(&db_path, actor, None, "federation.node.revoke", |conn| {
        let old_status = get_node_status(conn, id)?;
        if !matches!(old_status.as_str(), "active" | "disputed") {
            return Err(error::DecapodError::ValidationError(format!(
                "Cannot revoke node '{id}' with status '{old_status}'. Only active or disputed nodes can be revoked."
            )));
        }

        conn.execute(
            "UPDATE nodes SET status = 'deprecated', updated_at = ?1, effective_to = ?2 WHERE id = ?3",
            params![now, effective_to, id],
        )?;

        let event_id = crate::core::ulid::new_ulid();
        let payload_json = serde_json::json!({
            "new_status": "deprecated",
            "decision_revoked_at": effective_to,
            "authorized_by": actor,
            "reason": reason,
        });
        append_federation_event(
            conn,
            &event_id,
            &now,
            Some(id),
            "node.revoke",
            &payload_json,
            actor,
        )?;
        Ok(())
    })?;

    Ok(())
}

/// Attach separated temporal and evolution lineage metadata (`event_time`,
/// `observed_at`, `source_revision`, `repository`, `task_revision`,
/// `custody_generation`, `claim_evolution`, `claim_identity`) to an existing
/// federation node via the canonical `events` stream without schema migration
/// (#2051).
pub fn record_node_temporal_metadata(
    store: &Store,
    id: &str,
    metadata: &JsonValue,
    actor: &str,
) -> Result<String, error::DecapodError> {
    if actor.trim().is_empty() {
        return Err(error::DecapodError::ValidationError(
            "temporal metadata actor cannot be empty".into(),
        ));
    }
    if !metadata.is_object() {
        return Err(error::DecapodError::ValidationError(
            "temporal metadata payload must be a JSON object".into(),
        ));
    }

    let broker = DbBroker::new(&store.root);
    let db_path = federation_db_path(&store.root);
    let now = now_ts();
    let event_id = crate::core::ulid::new_ulid();

    broker.with_transaction(
        &db_path,
        actor,
        None,
        "federation.node.temporal_metadata",
        |conn| {
            if !node_exists(conn, id)? {
                return Err(error::DecapodError::NotFound(format!(
                    "Node '{id}' not found"
                )));
            }
            append_federation_event(
                conn,
                &event_id,
                &now,
                Some(id),
                "node.temporal_metadata",
                metadata,
                actor,
            )?;
            Ok(())
        },
    )?;

    Ok(event_id)
}

pub fn add_edge(
    store: &Store,
    source_id: &str,
    target_id: &str,
    edge_type: &str,
) -> Result<String, error::DecapodError> {
    crate::core::storage_contracts::validate_federation_edge_write(
        source_id, target_id, edge_type,
    )?;
    validate_edge_type(edge_type)?;

    let broker = DbBroker::new(&store.root);
    let db_path = federation_db_path(&store.root);
    let now = now_ts();
    let edge_id = format!("FE_{}", crate::core::ulid::new_ulid());

    broker.with_transaction(&db_path, "decapod", None, "federation.link", |conn| {
        if !node_exists(conn, source_id)? {
            return Err(error::DecapodError::NotFound(format!(
                "Source node '{source_id}' not found"
            )));
        }
        if !node_exists(conn, target_id)? {
            return Err(error::DecapodError::NotFound(format!(
                "Target node '{target_id}' not found"
            )));
        }

        conn.execute(
            "INSERT INTO node_edges(id, source_id, target_id, edge_type, created_at, actor)
             VALUES(?1, ?2, ?3, ?4, ?5, 'decapod')",
            params![edge_id, source_id, target_id, edge_type, now],
        )?;

        let event_id = crate::core::ulid::new_ulid();
        let payload_json = serde_json::json!({
            "edge_id": edge_id,
            "source_id": source_id,
            "target_id": target_id,
            "edge_type": edge_type,
        });
        append_federation_event(
            conn,
            &event_id,
            &now,
            Some(source_id),
            "edge.add",
            &payload_json,
            "decapod",
        )?;

        Ok(())
    })?;

    Ok(edge_id.clone())
}

fn remove_edge(store: &Store, edge_id: &str) -> Result<(), error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = federation_db_path(&store.root);
    let now = now_ts();

    broker.with_transaction(&db_path, "decapod", None, "federation.unlink", |conn| {
        let changes = conn.execute("DELETE FROM node_edges WHERE id = ?1", params![edge_id])?;

        if changes == 0 {
            return Err(error::DecapodError::NotFound(format!(
                "Edge '{edge_id}' not found"
            )));
        }

        let event_id = crate::core::ulid::new_ulid();
        let payload_json = serde_json::json!({ "edge_id": edge_id });
        append_federation_event(
            conn,
            &event_id,
            &now,
            None,
            "edge.remove",
            &payload_json,
            "decapod",
        )?;

        Ok(())
    })?;

    Ok(())
}

pub fn add_source_to_node(
    store: &Store,
    node_id: &str,
    source: &str,
) -> Result<String, error::DecapodError> {
    validate_provenance(source)?;

    let broker = DbBroker::new(&store.root);
    let db_path = federation_db_path(&store.root);
    let now = now_ts();
    let src_id = format!("FS_{}", crate::core::ulid::new_ulid());

    broker.with_transaction(
        &db_path,
        "decapod",
        None,
        "federation.sources.add",
        |conn| {
            if !node_exists(conn, node_id)? {
                return Err(error::DecapodError::NotFound(format!(
                    "Node '{node_id}' not found"
                )));
            }

            let meta = source_metadata_json(source);
            conn.execute(
                "INSERT INTO node_edges(id, source_id, target_id, edge_type, metadata, created_at, actor)
                 VALUES(?1, ?2, ?2, ?3, ?4, ?5, 'decapod')",
                params![src_id, node_id, SOURCE_EDGE_TYPE, meta, now],
            )?;

            // Update node timestamp
            conn.execute(
                "UPDATE nodes SET updated_at = ?1 WHERE id = ?2",
                params![now, node_id],
            )?;

            let event_id = crate::core::ulid::new_ulid();
            let payload_json = serde_json::json!({
                "source_id": src_id,
                "source": source,
            });
            append_federation_event(
                conn,
                &event_id,
                &now,
                Some(node_id),
                "source.add",
                &payload_json,
                "decapod",
            )?;


            Ok(())
        },
    )?;

    Ok(src_id.clone())
}

fn graph_neighbors(store: &Store, id: &str, depth: u32) -> Result<JsonValue, error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = federation_db_path(&store.root);

    broker.with_conn(&db_path, "decapod", None, "federation.graph", |conn| {
        if !node_exists(conn, id)? {
            return Err(error::DecapodError::NotFound(format!(
                "Node '{id}' not found"
            )));
        }

        let mut visited: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut frontier = vec![id.to_string()];
        let mut all_nodes = vec![];
        let mut all_edges = vec![];

        for _d in 0..depth {
            let mut next_frontier = vec![];
            for node_id in &frontier {
                if visited.contains(node_id) {
                    continue;
                }
                visited.insert(node_id.clone());

                let node = read_node_full(conn, node_id)?;
                if let Some(ref edges) = node.edges {
                    for edge in edges {
                        all_edges.push(serde_json::json!({
                            "id": edge.id,
                            "source_id": edge.source_id,
                            "target_id": edge.target_id,
                            "edge_type": edge.edge_type,
                        }));
                        let neighbor = if edge.source_id == *node_id {
                            &edge.target_id
                        } else {
                            &edge.source_id
                        };
                        if !visited.contains(neighbor) {
                            next_frontier.push(neighbor.clone());
                        }
                    }
                }
                all_nodes.push(serde_json::json!({
                    "id": node.id,
                    "title": node.title,
                    "node_type": node.node_type,
                    "status": node.status,
                    "priority": node.priority,
                }));
            }
            frontier = next_frontier;
        }

        // Also load the final frontier nodes (without their edges)
        for node_id in &frontier {
            if !visited.contains(node_id) {
                visited.insert(node_id.clone());
                if let Ok(node) = read_node_full(conn, node_id) {
                    all_nodes.push(serde_json::json!({
                        "id": node.id,
                        "title": node.title,
                        "node_type": node.node_type,
                        "status": node.status,
                        "priority": node.priority,
                    }));
                }
            }
        }

        Ok(serde_json::json!({
            "root": id,
            "depth": depth,
            "nodes": all_nodes,
            "edges": all_edges,
        }))
    })
}

fn parse_tags(tags: &str) -> Vec<String> {
    tags.split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn yaml_escape(v: &str) -> String {
    v.replace('\\', "\\\\").replace('"', "\\\"")
}

fn build_index_markdown(conn: &Connection) -> Result<String, error::DecapodError> {
    let mut out = String::new();
    out.push_str("# Federation Vault Index\n\n");
    out.push_str("| Note | Description |\n");
    out.push_str("|------|-------------|\n");

    let mut stmt = conn.prepare(
        "SELECT id, node_type, title, status, priority
         FROM nodes
         ORDER BY node_type, id",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let node_type: String = row.get(1)?;
        let title: String = row.get(2)?;
        let status: String = row.get(3)?;
        let priority: String = row.get(4)?;
        let note = format!("vault/{node_type}/{id}.md");
        let desc = format!("{} [{}|{}]", title.replace('|', "\\|"), status, priority);
        out.push_str(&format!("| {note} | {desc} |\n"));
    }

    Ok(out)
}

fn build_graph_json(conn: &Connection) -> Result<JsonValue, error::DecapodError> {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();

    {
        let mut stmt = conn.prepare(
            "SELECT id, node_type, status, priority, title
             FROM nodes ORDER BY id",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            nodes.push(serde_json::json!({
                "id": row.get::<_, String>(0)?,
                "node_type": row.get::<_, String>(1)?,
                "status": row.get::<_, String>(2)?,
                "priority": row.get::<_, String>(3)?,
                "title": row.get::<_, String>(4)?,
            }));
        }
    }

    {
        let mut stmt = conn.prepare(
            "SELECT id, source_id, target_id, edge_type
             FROM node_edges
             WHERE edge_type != 'source'
             ORDER BY source_id, edge_type, target_id, id",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            edges.push(serde_json::json!({
                "id": row.get::<_, String>(0)?,
                "source_id": row.get::<_, String>(1)?,
                "target_id": row.get::<_, String>(2)?,
                "edge_type": row.get::<_, String>(3)?,
            }));
        }
    }

    Ok(serde_json::json!({
        "version": "1",
        "nodes": nodes,
        "edges": edges
    }))
}

fn export_vault_notes(store: &Store) -> Result<usize, error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = federation_db_path(&store.root);
    let vault_dir = federation_vault_dir(&store.root);
    fs::create_dir_all(&vault_dir).map_err(error::DecapodError::IoError)?;

    broker.with_conn(
        &db_path,
        "decapod",
        None,
        "federation.vault.export",
        |conn| {
            let mut stmt = conn.prepare(
                "SELECT id, node_type, status, priority, confidence, title, body, scope, tags,
                    created_at, updated_at, effective_from, effective_to, actor
             FROM nodes ORDER BY id",
            )?;
            let rows = stmt.query_map([], |row| {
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
                    sources: None,
                    edges: None,
                })
            })?;

            let mut count = 0usize;
            for row in rows {
                let mut node = row?;

                let mut src_stmt = conn.prepare(
                    "SELECT metadata FROM node_edges
                 WHERE source_id = ?1 AND edge_type = 'source'
                 ORDER BY json_extract(metadata, '$.source')",
                )?;
                let sources = src_stmt
                    .query_map(params![node.id.clone()], |r| r.get::<_, String>(0))?
                    .filter_map(|r| r.ok())
                    .filter_map(|meta| source_string_from_metadata(&meta))
                    .collect::<Vec<String>>();
                node.sources = Some(sources);

                let mut edge_stmt = conn.prepare(
                    "SELECT edge_type, target_id FROM node_edges
                 WHERE source_id = ?1 AND edge_type != 'source'
                 ORDER BY edge_type, target_id",
                )?;
                let outgoing = edge_stmt
                    .query_map(params![node.id.clone()], |r| {
                        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                    })?
                    .collect::<Result<Vec<(String, String)>, _>>()?;

                let node_type_dir = vault_dir.join(&node.node_type);
                fs::create_dir_all(&node_type_dir).map_err(error::DecapodError::IoError)?;
                let note_path = node_type_dir.join(format!("{}.md", node.id));

                let tags = parse_tags(&node.tags);
                let tags_yaml = if tags.is_empty() {
                    "[]".to_string()
                } else {
                    format!(
                        "[{}]",
                        tags.iter()
                            .map(|t| format!("\"{}\"", yaml_escape(t)))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                };

                let mut md = String::new();
                md.push_str("---\n");
                md.push_str(&format!("id: \"{}\"\n", yaml_escape(&node.id)));
                md.push_str(&format!("type: \"{}\"\n", yaml_escape(&node.node_type)));
                md.push_str(&format!("status: \"{}\"\n", yaml_escape(&node.status)));
                md.push_str(&format!("priority: \"{}\"\n", yaml_escape(&node.priority)));
                md.push_str(&format!(
                    "confidence: \"{}\"\n",
                    yaml_escape(&node.confidence)
                ));
                md.push_str(&format!("title: \"{}\"\n", yaml_escape(&node.title)));
                md.push_str(&format!("scope: \"{}\"\n", yaml_escape(&node.scope)));
                md.push_str(&format!("tags: {tags_yaml}\n"));
                md.push_str(&format!(
                    "created_at: \"{}\"\n",
                    yaml_escape(&node.created_at)
                ));
                md.push_str(&format!(
                    "updated_at: \"{}\"\n",
                    yaml_escape(&node.updated_at)
                ));
                match node.effective_from.as_ref() {
                    Some(v) => md.push_str(&format!("effective_from: \"{}\"\n", yaml_escape(v))),
                    None => md.push_str("effective_from: null\n"),
                }
                match node.effective_to.as_ref() {
                    Some(v) => md.push_str(&format!("effective_to: \"{}\"\n", yaml_escape(v))),
                    None => md.push_str("effective_to: null\n"),
                }
                md.push_str(&format!("actor: \"{}\"\n", yaml_escape(&node.actor)));
                md.push_str("sources:\n");
                if let Some(ref srcs) = node.sources {
                    if srcs.is_empty() {
                        md.push_str("  []\n");
                    } else {
                        for src in srcs {
                            md.push_str(&format!("  - \"{}\"\n", yaml_escape(src)));
                        }
                    }
                } else {
                    md.push_str("  []\n");
                }
                md.push_str("edges:\n");
                if outgoing.is_empty() {
                    md.push_str("  []\n");
                } else {
                    for (edge_type, target_id) in outgoing {
                        md.push_str(&format!(
                            "  - {{ type: \"{}\", target: \"{}\" }}\n",
                            yaml_escape(&edge_type),
                            yaml_escape(&target_id)
                        ));
                    }
                }
                md.push_str("---\n\n");
                md.push_str(
                "<!-- Derived artifact. Edit through `decapod data federation` commands. -->\n\n",
            );
                md.push_str(&node.body);
                md.push('\n');

                fs::write(&note_path, md).map_err(error::DecapodError::IoError)?;
                count += 1;
            }

            Ok(count)
        },
    )
}

fn build_index_file(store: &Store) -> Result<usize, error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = federation_db_path(&store.root);
    let derived_dir = federation_derived_dir(&store.root);
    fs::create_dir_all(&derived_dir).map_err(error::DecapodError::IoError)?;
    let path = federation_index_path(&store.root);

    let content = broker.with_conn(
        &db_path,
        "decapod",
        None,
        "federation.index.build",
        build_index_markdown,
    )?;
    fs::write(path, content.as_bytes()).map_err(error::DecapodError::IoError)?;
    Ok(content.lines().count())
}

pub fn refresh_derived_files(store: &Store) -> Result<(), error::DecapodError> {
    build_index_file(store)?;
    export_graph_file(store)?;
    Ok(())
}

fn export_graph_file(store: &Store) -> Result<(usize, usize), error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = federation_db_path(&store.root);
    let derived_dir = federation_derived_dir(&store.root);
    fs::create_dir_all(&derived_dir).map_err(error::DecapodError::IoError)?;
    let path = federation_graph_path(&store.root);

    let graph = broker.with_conn(
        &db_path,
        "decapod",
        None,
        "federation.graph.export",
        build_graph_json,
    )?;
    let nodes = graph
        .get("nodes")
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    let edges = graph
        .get("edges")
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    fs::write(path, serde_json::to_string_pretty(&graph).unwrap())
        .map_err(error::DecapodError::IoError)?;
    Ok((nodes, edges))
}

// --- Rebuild ---

pub fn rebuild_from_events(root: &Path) -> Result<usize, error::DecapodError> {
    initialize_federation_db(root)?;
    let db_path = federation_db_path(root);
    let broker = DbBroker::new(root);

    broker.with_conn(&db_path, "decapod", None, "federation.rebuild", |conn| {
        // Normalize any remaining double-wrapped rows before load so rebuild
        // and later determinism checks share one storage shape.
        let repair = crate::core::events::repair_double_wrapped_federation_payloads(conn)?;
        if repair.normalized > 0 {
            eprintln!(
                "federation rebuild: normalized {} legacy double-wrapped event payload(s) before replay",
                repair.normalized
            );
        }

        let events = load_federation_events(conn)?;

        // Rebuild only federation tables. The canonical database also owns
        // todo, policy, and every other subsystem table, so swapping a
        // federation-only temporary database would destroy unrelated state.
        //
        // Invariant: either the full replay commits into a valid projection,
        // or the pre-rebuild projection remains intact.
        conn.execute_batch("BEGIN IMMEDIATE")?;
        let result = (|| {
            conn.execute("DELETE FROM node_edges", [])?;
            conn.execute("DELETE FROM nodes", [])?;
            conn.execute("DELETE FROM events WHERE stream = 'federation'", [])?;

            let mut count = 0;
            for event in &events {
                if event.status == "pending" {
                    continue;
                }
                replay_event(conn, event)?;
                count += 1;
            }
            validate_replayed_projection(conn)?;
            Ok::<usize, error::DecapodError>(count)
        })();

        match result {
            Ok(count) => {
                conn.execute_batch("COMMIT")?;
                Ok(count)
            }
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK");
                Err(error::DecapodError::ValidationError(format!(
                    "federation.rebuild rolled back; pre-rebuild projection preserved: {err}"
                )))
            }
        }
    })
}

fn load_federation_events(conn: &Connection) -> Result<Vec<FederationEvent>, error::DecapodError> {
    let mut stmt = conn.prepare(
        "SELECT event_id, ts, event_type, subject_id, payload, actor
         FROM events WHERE stream = 'federation' ORDER BY seq, event_id",
    )?;
    let rows = stmt
        .query_map([], |row| {
            let payload: String = row.get(4)?;
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                payload,
                row.get::<_, String>(5)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let mut events = Vec::with_capacity(rows.len());
    for (event_id, ts, event_type, node_id, payload_raw, actor) in rows {
        let raw_payload: JsonValue = serde_json::from_str(&payload_raw).map_err(|err| {
            error::DecapodError::ValidationError(format!(
                "invalid federation event payload for '{event_id}': {err}"
            ))
        })?;
        // Single normalization boundary for replay and determinism: accept
        // canonical inner payloads and known legacy double-wrapped envelopes.
        let node_id = node_id
            .or_else(|| crate::core::events::federation_subject_id_from_payload(&raw_payload));
        let payload = crate::core::events::normalize_event_payload(
            &event_id,
            &event_type,
            node_id.as_deref(),
            &actor,
            &ts,
            &raw_payload,
        )?;
        events.push(FederationEvent {
            event_id,
            ts,
            event_type,
            status: default_federation_event_status(),
            node_id,
            payload,
            actor,
        });
    }
    Ok(events)
}

fn require_nonempty_field(
    event: &FederationEvent,
    field: &str,
    value: Option<&str>,
) -> Result<String, error::DecapodError> {
    match value.map(str::trim).filter(|s| !s.is_empty()) {
        Some(v) => Ok(v.to_string()),
        None => Err(error::DecapodError::ValidationError(format!(
            "federation.replay: event '{}' ({}) missing required field '{field}'",
            event.event_id, event.event_type
        ))),
    }
}

fn replay_event(conn: &Connection, event: &FederationEvent) -> Result<(), error::DecapodError> {
    // Always record the event in the unified events table (stream = federation).
    // Payload is already normalized by load_federation_events.
    append_federation_event(
        conn,
        &event.event_id,
        &event.ts,
        event.node_id.as_deref(),
        &event.event_type,
        &event.payload,
        &event.actor,
    )?;

    match event.event_type.as_str() {
        "node.create" => {
            let p = &event.payload;
            let node_id = require_nonempty_field(event, "node_id", event.node_id.as_deref())?;
            let node_type = require_nonempty_field(
                event,
                "node_type",
                p.get("node_type").and_then(|v| v.as_str()),
            )?;
            let title = p.get("title").and_then(|v| v.as_str()).unwrap_or("");
            let dir_path = p.get("dir_path").and_then(|v| v.as_str()).unwrap_or("");

            conn.execute(
                "INSERT INTO nodes(id, node_type, status, priority, confidence, title, body, scope, tags, created_at, updated_at, effective_from, dir_path, actor)
                 VALUES(?1, ?2, 'active', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![
                    node_id,
                    node_type,
                    p.get("priority").and_then(|v| v.as_str()).unwrap_or("notable"),
                    p.get("confidence").and_then(|v| v.as_str()).unwrap_or("agent_inferred"),
                    title,
                    p.get("body").and_then(|v| v.as_str()).unwrap_or(""),
                    p.get("scope").and_then(|v| v.as_str()).unwrap_or("repo"),
                    p.get("tags").and_then(|v| v.as_str()).unwrap_or(""),
                    event.ts,
                    event.ts,
                    p.get("effective_from").and_then(|v| v.as_str()),
                    dir_path,
                    event.actor,
                ],
            )?;

            // Sources as node_edges (edge_type = 'source')
            if let Some(sources) = p.get("sources").and_then(|v| v.as_array()) {
                for src in sources {
                    if let Some(s) = src.as_str() {
                        if s.trim().is_empty() {
                            continue;
                        }
                        let src_id = format!("FS_{}", crate::core::ulid::new_ulid());
                        let meta = source_metadata_json(s);
                        conn.execute(
                            "INSERT INTO node_edges(id, source_id, target_id, edge_type, metadata, created_at, actor)
                             VALUES(?1, ?2, ?2, ?3, ?4, ?5, ?6)",
                            params![src_id, node_id, SOURCE_EDGE_TYPE, meta, event.ts, event.actor],
                        )?;
                    }
                }
            }
        }
        "node.edit" => {
            let node_id = require_nonempty_field(event, "node_id", event.node_id.as_deref())?;
            let p = &event.payload;
            if let Some(title) = p.get("title").and_then(|v| v.as_str()) {
                conn.execute(
                    "UPDATE nodes SET title = ?1, updated_at = ?2 WHERE id = ?3",
                    params![title, event.ts, node_id],
                )?;
            }
            if let Some(body) = p.get("body").and_then(|v| v.as_str()) {
                conn.execute(
                    "UPDATE nodes SET body = ?1, updated_at = ?2 WHERE id = ?3",
                    params![body, event.ts, node_id],
                )?;
            }
            if let Some(tags) = p.get("tags").and_then(|v| v.as_str()) {
                conn.execute(
                    "UPDATE nodes SET tags = ?1, updated_at = ?2 WHERE id = ?3",
                    params![tags, event.ts, node_id],
                )?;
            }
            if let Some(pri) = p.get("priority").and_then(|v| v.as_str()) {
                conn.execute(
                    "UPDATE nodes SET priority = ?1, updated_at = ?2 WHERE id = ?3",
                    params![pri, event.ts, node_id],
                )?;
            }
        }
        "node.supersede" => {
            let p = &event.payload;
            let old_id =
                require_nonempty_field(event, "old_id", p.get("old_id").and_then(|v| v.as_str()))?;
            let new_id =
                require_nonempty_field(event, "new_id", p.get("new_id").and_then(|v| v.as_str()))?;

            conn.execute(
                "UPDATE nodes SET status = 'superseded', updated_at = ?1, effective_to = ?1 WHERE id = ?2",
                params![event.ts, old_id],
            )?;

            let fallback_edge_id = format!("FE_{}", crate::core::ulid::new_ulid());
            let edge_id = p
                .get("edge_id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(&fallback_edge_id);
            conn.execute(
                "INSERT OR IGNORE INTO node_edges(id, source_id, target_id, edge_type, created_at, actor)
                 VALUES(?1, ?2, ?3, 'supersedes', ?4, ?5)",
                params![edge_id, new_id, old_id, event.ts, event.actor],
            )?;
        }
        "node.deprecate" => {
            let node_id = require_nonempty_field(event, "node_id", event.node_id.as_deref())?;
            conn.execute(
                "UPDATE nodes SET status = 'deprecated', updated_at = ?1 WHERE id = ?2",
                params![event.ts, node_id],
            )?;
        }
        "node.revoke" => {
            let node_id = require_nonempty_field(event, "node_id", event.node_id.as_deref())?;
            let revoked_at = event
                .payload
                .get("decision_revoked_at")
                .and_then(|v| v.as_str())
                .unwrap_or(&event.ts);
            conn.execute(
                "UPDATE nodes SET status = 'deprecated', updated_at = ?1, effective_to = ?2 WHERE id = ?3",
                params![event.ts, revoked_at, node_id],
            )?;
        }
        "node.temporal_metadata" => {
            let _ = require_nonempty_field(event, "node_id", event.node_id.as_deref())?;
        }
        "node.dispute" => {
            let node_id = require_nonempty_field(event, "node_id", event.node_id.as_deref())?;
            conn.execute(
                "UPDATE nodes SET status = 'disputed', updated_at = ?1 WHERE id = ?2",
                params![event.ts, node_id],
            )?;
        }
        "edge.add" => {
            let p = &event.payload;
            let edge_id = require_nonempty_field(
                event,
                "edge_id",
                p.get("edge_id").and_then(|v| v.as_str()),
            )?;
            let source_id = require_nonempty_field(
                event,
                "source_id",
                p.get("source_id").and_then(|v| v.as_str()),
            )?;
            let target_id = require_nonempty_field(
                event,
                "target_id",
                p.get("target_id").and_then(|v| v.as_str()),
            )?;
            let edge_type = require_nonempty_field(
                event,
                "edge_type",
                p.get("edge_type").and_then(|v| v.as_str()),
            )?;

            conn.execute(
                "INSERT OR IGNORE INTO node_edges(id, source_id, target_id, edge_type, created_at, actor)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
                params![edge_id, source_id, target_id, edge_type, event.ts, event.actor],
            )?;
        }
        "edge.remove" => {
            let edge_id = require_nonempty_field(
                event,
                "edge_id",
                event.payload.get("edge_id").and_then(|v| v.as_str()),
            )?;
            conn.execute("DELETE FROM node_edges WHERE id = ?1", params![edge_id])?;
        }
        "source.add" => {
            let p = &event.payload;
            let src_id = require_nonempty_field(
                event,
                "source_id",
                p.get("source_id").and_then(|v| v.as_str()),
            )?;
            let node_id = require_nonempty_field(event, "node_id", event.node_id.as_deref())?;
            let source =
                require_nonempty_field(event, "source", p.get("source").and_then(|v| v.as_str()))?;

            let meta = source_metadata_json(&source);
            conn.execute(
                "INSERT OR IGNORE INTO node_edges(id, source_id, target_id, edge_type, metadata, created_at, actor)
                 VALUES(?1, ?2, ?2, ?3, ?4, ?5, ?6)",
                params![src_id, node_id, SOURCE_EDGE_TYPE, meta, event.ts, event.actor],
            )?;

            // Update node timestamp to match write-time behavior
            conn.execute(
                "UPDATE nodes SET updated_at = ?1 WHERE id = ?2",
                params![event.ts, node_id],
            )?;
        }
        _ => {
            // Unknown event type — record the event row but skip projection mutation.
        }
    }

    Ok(())
}

/// Fail closed after replay: reject empty edge endpoints and empty node types
/// before the rebuild transaction commits.
fn validate_replayed_projection(conn: &Connection) -> Result<(), error::DecapodError> {
    let bad_edges: i64 = conn.query_row(
        "SELECT COUNT(*) FROM node_edges
         WHERE trim(COALESCE(source_id, '')) = ''
            OR trim(COALESCE(target_id, '')) = ''
            OR trim(COALESCE(id, '')) = ''
            OR trim(COALESCE(edge_type, '')) = ''",
        [],
        |r| r.get(0),
    )?;
    if bad_edges > 0 {
        return Err(error::DecapodError::ValidationError(format!(
            "replay produced {bad_edges} edge(s) with empty id/endpoints/type"
        )));
    }

    let bad_nodes: i64 = conn.query_row(
        "SELECT COUNT(*) FROM nodes
         WHERE trim(COALESCE(id, '')) = ''
            OR trim(COALESCE(node_type, '')) = ''",
        [],
        |r| r.get(0),
    )?;
    if bad_nodes > 0 {
        return Err(error::DecapodError::ValidationError(format!(
            "replay produced {bad_nodes} node(s) with empty id or node_type"
        )));
    }

    // source.add and node.create sources must surface as edge_type='source' when
    // the event stream contains them; detect missing representation by comparing
    // distinct source.add events to projected source edges is not required when
    // replay itself is strict — still ensure no orphan source edges lack metadata.
    let bad_sources: i64 = conn.query_row(
        "SELECT COUNT(*) FROM node_edges
         WHERE edge_type = 'source'
           AND (metadata IS NULL OR trim(metadata) = '' OR trim(metadata) = '{}')",
        [],
        |r| r.get(0),
    )?;
    if bad_sources > 0 {
        return Err(error::DecapodError::ValidationError(format!(
            "replay produced {bad_sources} source edge(s) without source metadata"
        )));
    }

    Ok(())
}

// --- Validation ---

/// Run federation-specific validation gates.
/// Returns a list of (gate_name, passed, message) tuples.
/// Compute a canonical state hash for a federation DB.
/// Stable ordering: nodes by id, sources by (node_id, source), edges by (source_id, edge_type, target_id).
/// Only event-derived timestamps are included — no rebuild-time artifacts.
fn canonical_state_hash(conn: &Connection) -> Result<String, error::DecapodError> {
    let mut hasher = Sha256::new();

    // Nodes sorted by id
    {
        let mut stmt = conn.prepare(
            "SELECT id, node_type, status, priority, confidence, title, body, scope, tags,
                    created_at, updated_at, effective_from, effective_to, dir_path, actor
             FROM nodes ORDER BY id",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            for i in 0..15 {
                let val: String = row.get::<_, Option<String>>(i)?.unwrap_or_default();
                hasher.update(val.as_bytes());
                hasher.update(b"|");
            }
            hasher.update(b"\n");
        }
    }

    // Sources sorted by (node_id, source) — stored as edge_type = 'source'
    {
        let mut stmt = conn.prepare(
            "SELECT source_id, metadata FROM node_edges
             WHERE edge_type = 'source'
             ORDER BY source_id, json_extract(metadata, '$.source')",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let node_id: String = row.get(0)?;
            let metadata: String = row.get(1)?;
            let source = source_string_from_metadata(&metadata).unwrap_or_default();
            hasher.update(node_id.as_bytes());
            hasher.update(b"|");
            hasher.update(source.as_bytes());
            hasher.update(b"\n");
        }
    }

    // Relationship edges sorted by (source_id, edge_type, target_id)
    {
        let mut stmt = conn.prepare(
            "SELECT source_id, edge_type, target_id FROM node_edges
             WHERE edge_type != 'source'
             ORDER BY source_id, edge_type, target_id",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let source_id: String = row.get(0)?;
            let edge_type: String = row.get(1)?;
            let target_id: String = row.get(2)?;
            hasher.update(source_id.as_bytes());
            hasher.update(b"|");
            hasher.update(edge_type.as_bytes());
            hasher.update(b"|");
            hasher.update(target_id.as_bytes());
            hasher.update(b"\n");
        }
    }

    Ok(format!("{:x}", hasher.finalize()))
}

/// Count nodes, sources, and edges in a federation DB for diff hints.
fn db_counts(conn: &Connection) -> Result<(i64, i64, i64), error::DecapodError> {
    let nodes: i64 = conn.query_row("SELECT COUNT(*) FROM nodes", [], |r| r.get(0))?;
    let sources: i64 = conn.query_row(
        "SELECT COUNT(*) FROM node_edges WHERE edge_type = 'source'",
        [],
        |r| r.get(0),
    )?;
    let edges: i64 = conn.query_row(
        "SELECT COUNT(*) FROM node_edges WHERE edge_type != 'source'",
        [],
        |r| r.get(0),
    )?;
    Ok((nodes, sources, edges))
}

pub fn validate_federation(
    store_root: &Path,
) -> Result<Vec<(String, bool, String)>, error::DecapodError> {
    let mut results = Vec::new();
    let db_path = federation_db_path(store_root);

    if !db_path.exists() {
        // No federation DB — all gates trivially pass (nothing to validate)
        results.push((
            "federation.store_purity".to_string(),
            true,
            "No federation.db found (clean state)".to_string(),
        ));
        return Ok(results);
    }

    let conn = crate::core::db::db_connect(&db_path.to_string_lossy())?;

    // Gate 1: Store purity — federation.db exists under store root (already true if we got here)
    results.push((
        "federation.store_purity".to_string(),
        true,
        "federation.db located under store root".to_string(),
    ));

    // Gate 2: Provenance — all critical nodes have ≥1 valid source
    {
        let mut stmt = conn.prepare(
            "SELECT n.id, n.title, n.node_type, n.priority
                 FROM nodes n
                 WHERE n.status = 'active'
                   AND (n.node_type IN ('decision', 'commitment') OR n.priority = 'critical')
                   AND NOT EXISTS (
                       SELECT 1 FROM node_edges e
                       WHERE e.source_id = n.id AND e.edge_type = 'source'
                   )",
        )?;

        let violations: Vec<String> = stmt
            .query_map([], |row| {
                let id: String = row.get(0)?;
                let title: String = row.get(1)?;
                Ok(format!("{id} ({title})"))
            })?
            .filter_map(|r| r.ok())
            .collect();

        if violations.is_empty() {
            results.push((
                "federation.provenance".to_string(),
                true,
                "All critical nodes have provenance sources".to_string(),
            ));
        } else {
            results.push((
                "federation.provenance".to_string(),
                false,
                format!(
                    "Critical nodes missing provenance: {}. Fix: decapod data federation sources add --id <node> --source <scheme:ref>. See constitution.json#plugins/FEDERATION §4.2",
                    violations.join(", ")
                ),
            ));
        }
    }

    // Gate 3: Write safety — no node.edit events for critical types
    {
        let mut stmt = conn.prepare(
            "SELECT fe.subject_id
                 FROM events fe
                 JOIN nodes n ON fe.subject_id = n.id
                 WHERE fe.stream = 'federation'
                   AND fe.event_type = 'node.edit'
                   AND (n.node_type IN ('decision', 'commitment') OR n.priority = 'critical')",
        )?;

        let violations: Vec<String> = stmt
            .query_map([], |row| row.get(0))?
            .filter_map(|r| r.ok())
            .collect();

        if violations.is_empty() {
            results.push((
                "federation.write_safety".to_string(),
                true,
                "No edit events found for critical nodes".to_string(),
            ));
        } else {
            results.push((
                "federation.write_safety".to_string(),
                false,
                format!(
                    "Critical nodes with edit events (append-only policy violation): {}. Critical types must use 'supersede', not 'edit'. See constitution.json#plugins/FEDERATION §6",
                    violations.join(", ")
                ),
            ));
        }
    }

    // Gate 4: Lifecycle DAG — no cycles in supersedes edges
    {
        let mut stmt = conn.prepare(
            "SELECT source_id, target_id FROM node_edges WHERE edge_type = 'supersedes'",
        )?;

        let edges: Vec<(String, String)> = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .filter_map(|r| r.ok())
            .collect();

        let has_cycle = detect_cycle_in_edges(&edges);

        if !has_cycle {
            results.push((
                "federation.lifecycle_dag".to_string(),
                true,
                "Supersedes edges form a DAG (no cycles)".to_string(),
            ));
        } else {
            results.push((
                "federation.lifecycle_dag".to_string(),
                false,
                "Cycle detected in supersedes edges. Run: decapod data federation graph --id <node> --depth 5 to trace. See constitution.json#plugins/FEDERATION §7".to_string(),
            ));
        }
    }

    // Gate 5: Rebuild determinism — rebuild to temp DB, compare canonical hashes
    {
        let events = load_federation_events(&conn)?;
        if !events.is_empty() {
            // Hash current DB
            let current_hash = canonical_state_hash(&conn)?;
            let (cur_nodes, cur_sources, cur_edges) = db_counts(&conn)?;

            // Own the whole temporary directory so SQLite's lock and sidecars
            // share its private boundary and are cleaned up on every return path.
            // In particular, never place a governed database directly in /tmp.
            let mut temporary = tempfile::Builder::new();
            temporary.prefix("decapod_federation_validate_");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                temporary.permissions(fs::Permissions::from_mode(0o700));
            }
            let temporary = match temporary.tempdir() {
                Ok(directory) => directory,
                Err(e) => {
                    results.push((
                        "federation.rebuild_determinism".to_string(),
                        false,
                        format!(
                            "federation.validate could not create a private rebuild directory: {e}"
                        ),
                    ));
                    return Ok(results);
                }
            };
            let tmp_db = temporary.path().join("rebuild.db");

            let tmp_conn = match crate::core::db::db_connect(&tmp_db.to_string_lossy()) {
                Ok(conn) => conn,
                Err(e) => {
                    results.push((
                        "federation.rebuild_determinism".to_string(),
                        false,
                        format!(
                            "federation.validate rebuild open failed for {}: {}",
                            tmp_db.display(),
                            e
                        ),
                    ));
                    return Ok(results);
                }
            };
            if let Err(e) = tmp_conn.execute_batch(schemas::FEDERATION_DB_SCHEMA_META) {
                results.push((
                    "federation.rebuild_determinism".to_string(),
                    false,
                    format!(
                        "federation.validate rebuild schema failed (meta) for {}: {}",
                        tmp_db.display(),
                        e
                    ),
                ));
                drop(tmp_conn);
                return Ok(results);
            }
            if let Err(e) = tmp_conn.execute_batch(schemas::FEDERATION_DB_SCHEMA_NODES) {
                results.push((
                    "federation.rebuild_determinism".to_string(),
                    false,
                    format!(
                        "federation.validate rebuild schema failed (nodes) for {}: {}",
                        tmp_db.display(),
                        e
                    ),
                ));
                drop(tmp_conn);
                return Ok(results);
            }
            if let Err(e) = tmp_conn.execute_batch(schemas::MEMORY_DB_SCHEMA_NODE_EDGES) {
                results.push((
                    "federation.rebuild_determinism".to_string(),
                    false,
                    format!(
                        "federation.validate rebuild schema failed (node_edges) for {}: {}",
                        tmp_db.display(),
                        e
                    ),
                ));
                drop(tmp_conn);
                return Ok(results);
            }
            if let Err(e) = crate::core::events::ensure_tables(&tmp_conn) {
                results.push((
                    "federation.rebuild_determinism".to_string(),
                    false,
                    format!(
                        "federation.validate rebuild schema failed (events) for {}: {}",
                        tmp_db.display(),
                        e
                    ),
                ));
                drop(tmp_conn);
                return Ok(results);
            }

            let mut replay_error: Option<String> = None;
            for event in &events {
                if event.status == "pending" {
                    continue;
                }
                if let Err(err) = replay_event(&tmp_conn, event) {
                    replay_error = Some(format!(
                        "event '{}' ({}): {err}",
                        event.event_id, event.event_type
                    ));
                    break;
                }
            }

            if let Some(err) = replay_error {
                drop(tmp_conn);
                results.push((
                    "federation.rebuild_determinism".to_string(),
                    false,
                    format!(
                        "Event replay failed during determinism check ({err}). Run: decapod data federation rebuild after repairing event payloads"
                    ),
                ));
            } else {
                let rebuilt_hash = canonical_state_hash(&tmp_conn)?;
                let (reb_nodes, reb_sources, reb_edges) = db_counts(&tmp_conn)?;

                drop(tmp_conn);

                if current_hash == rebuilt_hash {
                    results.push((
                        "federation.rebuild_determinism".to_string(),
                        true,
                        format!(
                            "DB matches event replay (hash: {}…, {} nodes, {} sources, {} edges)",
                            &current_hash[..12],
                            cur_nodes,
                            cur_sources,
                            cur_edges
                        ),
                    ));
                } else {
                    results.push((
                        "federation.rebuild_determinism".to_string(),
                        false,
                        format!(
                            "DB diverged from event replay. Current: {cur_nodes} nodes/{cur_sources} sources/{cur_edges} edges. Rebuilt: {reb_nodes} nodes/{reb_sources} sources/{reb_edges} edges. Run: decapod data federation rebuild"
                        ),
                    ));
                }
            }
        } else {
            results.push((
                "federation.rebuild_determinism".to_string(),
                true,
                "No federation events found (clean state)".to_string(),
            ));
        }
    }

    // Gate 6: Derived index freshness — federation/_index.md matches deterministic render
    {
        let (node_count, _source_count, edge_count) = db_counts(&conn)?;
        if node_count == 0 && edge_count == 0 {
            results.push((
                "federation.derived_index_fresh".to_string(),
                true,
                "No nodes/edges found (clean state)".to_string(),
            ));
        } else {
            let path = federation_index_path(store_root);
            let expected = build_index_markdown(&conn)?;
            match fs::read_to_string(&path) {
                Ok(actual) => {
                    if actual == expected {
                        results.push((
                            "federation.derived_index_fresh".to_string(),
                            true,
                            "Derived index is fresh".to_string(),
                        ));
                    } else {
                        results.push((
                        "federation.derived_index_fresh".to_string(),
                        false,
                        "Derived index drift detected. Run: decapod data federation index-build"
                            .to_string(),
                    ));
                    }
                }
                Err(_) => {
                    results.push((
                        "federation.derived_index_fresh".to_string(),
                        false,
                        "Derived index missing. Run: decapod data federation index-build"
                            .to_string(),
                    ));
                }
            }
        }
    }

    // Gate 7: Derived graph freshness — federation/_graph.json matches deterministic render
    {
        let (node_count, _source_count, edge_count) = db_counts(&conn)?;
        if node_count == 0 && edge_count == 0 {
            results.push((
                "federation.derived_graph_fresh".to_string(),
                true,
                "No nodes/edges found (clean state)".to_string(),
            ));
        } else {
            let path = federation_graph_path(store_root);
            let expected = serde_json::to_string_pretty(&build_graph_json(&conn)?).unwrap();
            match fs::read_to_string(&path) {
                Ok(actual) => {
                    if actual == expected {
                        results.push((
                            "federation.derived_graph_fresh".to_string(),
                            true,
                            "Derived graph is fresh".to_string(),
                        ));
                    } else {
                        results.push((
                        "federation.derived_graph_fresh".to_string(),
                        false,
                        "Derived graph drift detected. Run: decapod data federation graph-export"
                            .to_string(),
                    ));
                    }
                }
                Err(_) => {
                    results.push((
                        "federation.derived_graph_fresh".to_string(),
                        false,
                        "Derived graph missing. Run: decapod data federation graph-export"
                            .to_string(),
                    ));
                }
            }
        }
    }

    Ok(results)
}

fn detect_cycle_in_edges(edges: &[(String, String)]) -> bool {
    use std::collections::{HashMap, HashSet};

    // Build adjacency list
    let mut adj: HashMap<&str, Vec<&str>> = HashMap::new();
    for (from, to) in edges {
        adj.entry(from.as_str()).or_default().push(to.as_str());
    }

    // DFS cycle detection
    let mut visited = HashSet::new();
    let mut in_stack = HashSet::new();

    fn dfs<'a>(
        node: &'a str,
        adj: &HashMap<&'a str, Vec<&'a str>>,
        visited: &mut HashSet<&'a str>,
        in_stack: &mut HashSet<&'a str>,
    ) -> bool {
        visited.insert(node);
        in_stack.insert(node);

        if let Some(neighbors) = adj.get(node) {
            for &next in neighbors {
                if !visited.contains(next) {
                    if dfs(next, adj, visited, in_stack) {
                        return true;
                    }
                } else if in_stack.contains(next) {
                    return true;
                }
            }
        }

        in_stack.remove(node);
        false
    }

    let all_nodes: HashSet<&str> = edges
        .iter()
        .flat_map(|(a, b)| vec![a.as_str(), b.as_str()])
        .collect();

    for node in &all_nodes {
        if !visited.contains(node) && dfs(node, &adj, &mut visited, &mut in_stack) {
            return true;
        }
    }

    false
}

// --- CLI Runner ---

pub fn run_federation_cli(store: &Store, cli: FederationCli) -> Result<(), error::DecapodError> {
    initialize_federation_db(&store.root)?;

    match cli.command {
        FederationCommand::Add {
            title,
            node_type,
            priority,
            confidence,
            body,
            sources,
            tags,
            scope,
            effective_from,
            actor,
        } => {
            let authenticated = crate::current_agent_id();
            let resolved_actor = match actor {
                Some(explicit) => {
                    let trimmed = explicit.trim();
                    if !crate::core::todo::authoring::is_missing_or_unknown_actor(&authenticated)
                        && trimmed != authenticated
                    {
                        return Err(error::DecapodError::ValidationError(format!(
                            "AGENT_IDENTITY_FORGED: explicit --actor '{trimmed}' conflicts with authenticated DECAPOD_AGENT_ID '{authenticated}'"
                        )));
                    }
                    if trimmed.is_empty() {
                        "decapod".to_string()
                    } else {
                        trimmed.to_string()
                    }
                }
                None => "decapod".to_string(),
            };
            let node = add_node(
                store,
                &title,
                &node_type,
                &priority,
                &confidence,
                &body,
                &sources,
                &tags,
                &scope,
                effective_from.as_deref(),
                &resolved_actor,
            )?;

            match cli.format {
                OutputFormat::Json => {
                    println!("{}", serde_json::to_string_pretty(&node).unwrap());
                }
                OutputFormat::Text => {
                    println!("Node created: {} ({})", node.id, node.title);
                }
            }
        }

        FederationCommand::Get { id } => {
            let broker = DbBroker::new(&store.root);
            let db_path = federation_db_path(&store.root);

            let node = broker.with_conn(&db_path, "decapod", None, "federation.get", |conn| {
                read_node_full(conn, &id)
            })?;

            match cli.format {
                OutputFormat::Json => {
                    println!("{}", serde_json::to_string_pretty(&node).unwrap());
                }
                OutputFormat::Text => {
                    println!("ID:         {}", node.id);
                    println!("Title:      {}", node.title);
                    println!("Type:       {}", node.node_type);
                    println!("Status:     {}", node.status);
                    println!("Priority:   {}", node.priority);
                    println!("Confidence: {}", node.confidence);
                    println!("Scope:      {}", node.scope);
                    println!("Tags:       {}", node.tags);
                    println!("Created:    {}", node.created_at);
                    println!("Updated:    {}", node.updated_at);
                    if let Some(ref ef) = node.effective_from {
                        println!("Effective:  {ef}");
                    }
                    if let Some(ref et) = node.effective_to {
                        println!("Expired:    {et}");
                    }
                    println!("Actor:      {}", node.actor);
                    if let Some(ref sources) = node.sources
                        && !sources.is_empty()
                    {
                        println!("Sources:");
                        for s in sources {
                            println!("  - {s}");
                        }
                    }
                    if let Some(ref edges) = node.edges
                        && !edges.is_empty()
                    {
                        println!("Edges:");
                        for e in edges {
                            println!("  {} --[{}]--> {}", e.source_id, e.edge_type, e.target_id);
                        }
                    }
                    if !node.body.is_empty() {
                        println!("\n{}", node.body);
                    }
                }
            }
        }

        FederationCommand::List {
            node_type,
            status,
            priority,
            scope,
        } => {
            let broker = DbBroker::new(&store.root);
            let db_path = federation_db_path(&store.root);

            let nodes = broker.with_conn(&db_path, "decapod", None, "federation.list", |conn| {
                let mut conditions = vec!["1=1".to_string()];
                let mut param_values: Vec<Box<dyn crate::core::db::types::ToSql>> = vec![];
                let mut idx = 1u32;

                if let Some(ref nt) = node_type {
                    conditions.push(format!("node_type = ?{idx}"));
                    param_values.push(Box::new(nt.clone()));
                    idx += 1;
                }
                if let Some(ref s) = status {
                    conditions.push(format!("status = ?{idx}"));
                    param_values.push(Box::new(s.clone()));
                    idx += 1;
                }
                if let Some(ref p) = priority {
                    conditions.push(format!("priority = ?{idx}"));
                    param_values.push(Box::new(p.clone()));
                    idx += 1;
                }
                if let Some(ref sc) = scope {
                    conditions.push(format!("scope = ?{idx}"));
                    param_values.push(Box::new(sc.clone()));
                    idx += 1;
                }
                let _ = idx;

                let sql = format!(
                    "SELECT id, node_type, status, priority, confidence, title, body, scope, tags,
                                created_at, updated_at, effective_from, effective_to, actor
                         FROM nodes WHERE {} ORDER BY updated_at DESC",
                    conditions.join(" AND ")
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
                        sources: None,
                        edges: None,
                    })
                })?;

                let mut nodes = Vec::new();
                for r in rows {
                    nodes.push(r?);
                }
                Ok(nodes)
            })?;

            match cli.format {
                OutputFormat::Json => {
                    println!("{}", serde_json::to_string_pretty(&nodes).unwrap());
                }
                OutputFormat::Text => {
                    if nodes.is_empty() {
                        println!("No nodes found.");
                    } else {
                        for n in &nodes {
                            println!(
                                "[{}] {} | {} | {} | {}",
                                n.status, n.id, n.node_type, n.priority, n.title
                            );
                        }
                        println!("\n{} node(s)", nodes.len());
                    }
                }
            }
        }

        FederationCommand::Search { query, scope } => {
            let broker = DbBroker::new(&store.root);
            let db_path = federation_db_path(&store.root);

            let nodes =
                broker.with_conn(&db_path, "decapod", None, "federation.search", |conn| {
                    let q = format!("%{query}%");
                    let (sql, param_values): (String, Vec<Box<dyn crate::core::db::types::ToSql>>) =
                        if let Some(ref sc) = scope {
                            (
                                "SELECT id, node_type, status, priority, confidence, title, body, scope, tags,
                                        created_at, updated_at, effective_from, effective_to, actor
                                 FROM nodes WHERE (title LIKE ?1 OR body LIKE ?1) AND scope = ?2
                                 ORDER BY updated_at DESC".to_string(),
                                vec![Box::new(q), Box::new(sc.clone())],
                            )
                        } else {
                            (
                                "SELECT id, node_type, status, priority, confidence, title, body, scope, tags,
                                        created_at, updated_at, effective_from, effective_to, actor
                                 FROM nodes WHERE title LIKE ?1 OR body LIKE ?1
                                 ORDER BY updated_at DESC".to_string(),
                                vec![Box::new(q)],
                            )
                        };

                    let mut stmt = conn.prepare(&sql)?;
                    let params_refs: Vec<&dyn crate::core::db::types::ToSql> =
                        param_values.iter().map(|b| b.as_ref()).collect();

                    let rows = stmt
                        .query_map(params_refs.as_slice(), |row| {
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
                                sources: None,
                                edges: None,
                            })
                        })
                        ?;

                    let mut nodes = Vec::new();
                    for r in rows {
                        nodes.push(r?);
                    }
                    Ok(nodes)
                })?;

            match cli.format {
                OutputFormat::Json => {
                    println!("{}", serde_json::to_string_pretty(&nodes).unwrap());
                }
                OutputFormat::Text => {
                    if nodes.is_empty() {
                        println!("No results for '{query}'.");
                    } else {
                        for n in &nodes {
                            println!(
                                "[{}] {} | {} | {} | {}",
                                n.status, n.id, n.node_type, n.priority, n.title
                            );
                        }
                        println!("\n{} result(s)", nodes.len());
                    }
                }
            }
        }

        FederationCommand::Edit {
            id,
            title,
            body,
            tags,
            priority,
        } => {
            edit_node(
                store,
                &id,
                title.as_deref(),
                body.as_deref(),
                tags.as_deref(),
                priority.as_deref(),
            )?;

            match cli.format {
                OutputFormat::Json => {
                    println!(
                        "{}",
                        serde_json::json!({"status": "ok", "id": id, "op": "edit"})
                    );
                }
                OutputFormat::Text => {
                    println!("Node '{id}' updated.");
                }
            }
        }

        FederationCommand::Supersede { id, by, reason } => {
            supersede_node(store, &id, &by, &reason)?;

            match cli.format {
                OutputFormat::Json => {
                    println!(
                        "{}",
                        serde_json::json!({
                            "status": "ok",
                            "op": "supersede",
                            "old_id": id,
                            "new_id": by,
                        })
                    );
                }
                OutputFormat::Text => {
                    println!("Node '{id}' superseded by '{by}'.");
                }
            }
        }

        FederationCommand::Deprecate { id, reason } => {
            transition_node_status(store, &id, "deprecated", "node.deprecate", &reason)?;

            match cli.format {
                OutputFormat::Json => {
                    println!(
                        "{}",
                        serde_json::json!({"status": "ok", "id": id, "op": "deprecate"})
                    );
                }
                OutputFormat::Text => {
                    println!("Node '{id}' deprecated.");
                }
            }
        }

        FederationCommand::Dispute { id, reason } => {
            transition_node_status(store, &id, "disputed", "node.dispute", &reason)?;

            match cli.format {
                OutputFormat::Json => {
                    println!(
                        "{}",
                        serde_json::json!({"status": "ok", "id": id, "op": "dispute"})
                    );
                }
                OutputFormat::Text => {
                    println!("Node '{id}' disputed.");
                }
            }
        }

        FederationCommand::Link {
            source,
            target,
            edge_type,
        } => {
            let edge_id = add_edge(store, &source, &target, &edge_type)?;

            match cli.format {
                OutputFormat::Json => {
                    println!(
                        "{}",
                        serde_json::json!({
                            "status": "ok",
                            "edge_id": edge_id,
                            "source": source,
                            "target": target,
                            "edge_type": edge_type,
                        })
                    );
                }
                OutputFormat::Text => {
                    println!("Edge created: {source} --[{edge_type}]--> {target} ({edge_id})");
                }
            }
        }

        FederationCommand::Unlink { id } => {
            remove_edge(store, &id)?;

            match cli.format {
                OutputFormat::Json => {
                    println!(
                        "{}",
                        serde_json::json!({"status": "ok", "edge_id": id, "op": "unlink"})
                    );
                }
                OutputFormat::Text => {
                    println!("Edge '{id}' removed.");
                }
            }
        }

        FederationCommand::Graph { id, depth } => {
            let result = graph_neighbors(store, &id, depth)?;

            match cli.format {
                OutputFormat::Json => {
                    println!("{}", serde_json::to_string_pretty(&result).unwrap());
                }
                OutputFormat::Text => {
                    let nodes = result
                        .get("nodes")
                        .and_then(|v| v.as_array())
                        .map(|a| a.len())
                        .unwrap_or(0);
                    let edges = result
                        .get("edges")
                        .and_then(|v| v.as_array())
                        .map(|a| a.len())
                        .unwrap_or(0);
                    println!("Graph from '{id}' (depth {depth}): {nodes} nodes, {edges} edges");
                    println!("{}", serde_json::to_string_pretty(&result).unwrap());
                }
            }
        }

        FederationCommand::Rebuild => {
            let count = rebuild_from_events(&store.root)?;

            match cli.format {
                OutputFormat::Json => {
                    println!(
                        "{}",
                        serde_json::json!({"status": "ok", "events_replayed": count})
                    );
                }
                OutputFormat::Text => {
                    println!("Federation DB rebuilt from events ({count} events replayed).");
                }
            }
        }

        FederationCommand::SourcesAdd { id, source } => {
            let src_id = add_source_to_node(store, &id, &source)?;

            match cli.format {
                OutputFormat::Json => {
                    println!(
                        "{}",
                        serde_json::json!({
                            "status": "ok",
                            "op": "sources.add",
                            "node_id": id,
                            "source_id": src_id,
                            "source": source,
                        })
                    );
                }
                OutputFormat::Text => {
                    println!("Source added to node '{id}': {source} ({src_id})");
                }
            }
        }

        FederationCommand::Init => {
            // initialize_federation_db is already called at the top of run_federation_cli
            match cli.format {
                OutputFormat::Json => {
                    println!(
                        "{}",
                        serde_json::json!({"status": "ok", "op": "init", "store": store.root.to_string_lossy()})
                    );
                }
                OutputFormat::Text => {
                    println!("Federation initialized at {}", store.root.to_string_lossy());
                }
            }
        }

        FederationCommand::VaultExport => {
            let count = export_vault_notes(store)?;
            match cli.format {
                OutputFormat::Json => {
                    println!(
                        "{}",
                        serde_json::json!({
                            "status":"ok",
                            "op":"vault.export",
                            "nodes_exported":count,
                            "path":federation_vault_dir(&store.root)
                        })
                    );
                }
                OutputFormat::Text => {
                    println!(
                        "Vault exported: {} note(s) under {}",
                        count,
                        federation_vault_dir(&store.root).to_string_lossy()
                    );
                }
            }
        }

        FederationCommand::IndexBuild => {
            let lines = build_index_file(store)?;
            match cli.format {
                OutputFormat::Json => {
                    println!(
                        "{}",
                        serde_json::json!({
                            "status":"ok",
                            "op":"index.build",
                            "lines":lines,
                            "path":federation_index_path(&store.root)
                        })
                    );
                }
                OutputFormat::Text => {
                    println!(
                        "Index built ({} lines): {}",
                        lines,
                        federation_index_path(&store.root).to_string_lossy()
                    );
                }
            }
        }

        FederationCommand::GraphExport => {
            let (nodes, edges) = export_graph_file(store)?;
            match cli.format {
                OutputFormat::Json => {
                    println!(
                        "{}",
                        serde_json::json!({
                            "status":"ok",
                            "op":"graph.export",
                            "nodes":nodes,
                            "edges":edges,
                            "path":federation_graph_path(&store.root)
                        })
                    );
                }
                OutputFormat::Text => {
                    println!(
                        "Graph exported: {} nodes, {} edges -> {}",
                        nodes,
                        edges,
                        federation_graph_path(&store.root).to_string_lossy()
                    );
                }
            }
        }

        FederationCommand::Schema => {
            println!("{}", serde_json::to_string_pretty(&schema()).unwrap());
        }
    }

    Ok(())
}

// --- Schema Export ---

pub fn schema() -> serde_json::Value {
    serde_json::json!({
        "name": "federation",
        "version": "0.1.0",
        "description": "Governed agent memory — typed knowledge graph with provenance and lifecycle",
        "node_types": VALID_NODE_TYPES,
        "critical_types": CRITICAL_NODE_TYPES,
        "statuses": VALID_STATUSES,
        "priorities": VALID_PRIORITIES,
        "confidences": VALID_CONFIDENCES,
        "edge_types": VALID_EDGE_TYPES,
        "commands": [
            {"name": "add", "description": "Create a new memory node"},
            {"name": "get", "description": "Get a node by ID with sources and edges"},
            {"name": "list", "description": "List nodes with filters"},
            {"name": "search", "description": "Search nodes by title and body"},
            {"name": "edit", "description": "Edit non-critical node fields"},
            {"name": "supersede", "description": "Supersede a node with a replacement"},
            {"name": "deprecate", "description": "Mark a node as deprecated"},
            {"name": "dispute", "description": "Mark a node as disputed"},
            {"name": "link", "description": "Add a typed edge between nodes"},
            {"name": "unlink", "description": "Remove an edge"},
            {"name": "graph", "description": "Show node neighborhood"},
            {"name": "vault-export", "description": "Export vault markdown notes under federation/vault"},
            {"name": "index-build", "description": "Build deterministic federation/_index.md"},
            {"name": "graph-export", "description": "Build deterministic federation/_graph.json"},
            {"name": "rebuild", "description": "Rebuild projection from canonical events table"},
            {"name": "schema", "description": "Print JSON schema"},
        ],
        "storage": [
            "decapod.db (nodes, node_edges, events stream=federation)",
            "federation/_index.md",
            "federation/_graph.json",
            "federation/vault/"
        ],
        "provenance_schemes": ["file:", "url:", "cmd:", "commit:", "event:", "xrepo:"],
        "note": "Runtime authority is decapod.db only. Historical federation.events.jsonl is one-shot-migrated then retired under .decapod/data/.retired-jsonl/."
    })
}
