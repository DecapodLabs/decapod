//! Centralized database schema definitions for Decapod's local datastore.
//!
//! A local Decapod project has one SQLite database. Subsystems remain isolated
//! by table ownership (and by the namespace used in the shared metadata table)
//! so the same logical model can be used by a cloud adapter later.

/// Canonical local datastore filename. The older names below are retained only
/// as migration source names; runtime paths must use this file.
pub const LOCAL_DB_NAME: &str = "decapod.db";

/// Unified append-only events table for every stream.
/// Stream identity is a column; optional subject_kind/subject_id replace
/// bespoke task_events / federation_events secondary keys (#1127).
pub const EVENTS_TABLE_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS events (
    event_id TEXT PRIMARY KEY,
    ts TEXT NOT NULL,
    seq INTEGER NOT NULL,
    stream TEXT NOT NULL,
    subject_kind TEXT,
    subject_id TEXT,
    event_type TEXT NOT NULL DEFAULT '',
    payload TEXT NOT NULL,
    actor TEXT NOT NULL DEFAULT 'decapod'
); CREATE INDEX IF NOT EXISTS idx_events_stream_seq ON events(stream, seq);
CREATE INDEX IF NOT EXISTS idx_events_subject ON events(subject_kind, subject_id);";

/// A stream sequence is an ordered identity, not a best-effort projection.
/// The unique constraint makes a concurrent allocator fail visibly instead of
/// silently dropping an event into an existing sequence slot.
pub const EVENTS_TABLE_UNIQUE_STREAM_SEQUENCE_INDEX: &str =
    "CREATE UNIQUE INDEX IF NOT EXISTS idx_events_stream_seq_unique ON events(stream, seq)";

/// Composite partial index for bounded subject-scoped cursor replay and
/// projection queries (`WHERE stream = ?1 AND subject_kind = ?2 AND subject_id = ?3
/// AND subject_kind IS NOT NULL AND subject_id IS NOT NULL AND seq > ?4 ORDER BY seq ASC`).
/// Omits NULL-subject streams from the B-tree and eliminates SQLite temp B-tree sorts (#1734).
pub const EVENTS_TABLE_STREAM_SUBJECT_SEQ_INDEX: &str = "CREATE INDEX IF NOT EXISTS idx_events_stream_subject_seq ON events(stream, subject_kind, subject_id, seq) WHERE subject_kind IS NOT NULL AND subject_id IS NOT NULL";

/// Shared `meta` namespace for cryptographic event-retention watermarks (#1734).
pub const EVENT_RETENTION_META_NAMESPACE: &str = "event_retention";

/// Physical event layout revision. Historical DDL above remains a migration
/// fixture; current initialization avoids the duplicate non-unique sequence tree
/// and uses the partial composite `(stream, subject_kind, subject_id, seq)` index.
pub const EVENTS_STORAGE_VERSION: u32 = 2;
pub const EVENTS_TABLE_SCHEMA_V2: &str = "CREATE TABLE IF NOT EXISTS events (
    event_id TEXT PRIMARY KEY,
    ts TEXT NOT NULL,
    seq INTEGER NOT NULL,
    stream TEXT NOT NULL,
    subject_kind TEXT,
    subject_id TEXT,
    event_type TEXT NOT NULL DEFAULT '',
    payload TEXT NOT NULL,
    actor TEXT NOT NULL DEFAULT 'decapod'
); CREATE INDEX IF NOT EXISTS idx_events_stream_subject_seq ON events(stream, subject_kind, subject_id, seq) WHERE subject_kind IS NOT NULL AND subject_id IS NOT NULL;";

/// Back-compat alias: historical per-stream DDL is no longer used for new tables.
#[deprecated(note = "use EVENTS_TABLE_SCHEMA; streams share one events table")]
pub const CANONICAL_EVENT_TABLE_SCHEMA: &str = EVENTS_TABLE_SCHEMA;

/// Consolidated agent surface (#1129). Replaces agent_presence, agent_trust,
/// agent_expertise, and agent_category_claims.
pub const AGENTS_TABLE_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS agents (
    agent_id TEXT PRIMARY KEY,
    trust_level TEXT NOT NULL DEFAULT 'basic',
    trust_granted_at TEXT,
    trust_granted_by TEXT NOT NULL DEFAULT 'system',
    last_seen TEXT,
    status TEXT NOT NULL DEFAULT 'active',
    expertise_json TEXT NOT NULL DEFAULT '[]',
    category_claims_json TEXT NOT NULL DEFAULT '[]',
    updated_at TEXT NOT NULL
); CREATE INDEX IF NOT EXISTS idx_agents_last_seen ON agents(last_seen);
CREATE INDEX IF NOT EXISTS idx_agents_status ON agents(status);";

/// Task tags junction (#1130).
pub const TODO_DB_SCHEMA_TASK_TAGS: &str = "CREATE TABLE IF NOT EXISTS task_tags (
    task_id TEXT NOT NULL,
    tag TEXT NOT NULL,
    PRIMARY KEY(task_id, tag),
    FOREIGN KEY(task_id) REFERENCES tasks(id) ON DELETE CASCADE
) WITHOUT ROWID; CREATE INDEX IF NOT EXISTS idx_task_tags_tag ON task_tags(tag);";

/// Knowledge edges with optional metadata (#1128). Prefer node_edges over edges.
pub const MEMORY_DB_SCHEMA_NODE_EDGES: &str = "CREATE TABLE IF NOT EXISTS node_edges (
    id TEXT PRIMARY KEY,
    source_id TEXT NOT NULL,
    target_id TEXT NOT NULL,
    edge_type TEXT NOT NULL,
    metadata TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL,
    actor TEXT NOT NULL DEFAULT 'decapod'
); CREATE INDEX IF NOT EXISTS idx_node_edges_source ON node_edges(source_id);
CREATE INDEX IF NOT EXISTS idx_node_edges_target ON node_edges(target_id);
CREATE INDEX IF NOT EXISTS idx_node_edges_type ON node_edges(edge_type);";

// --- 1. Governance Bin ---
pub const GOVERNANCE_DB_NAME: &str = "governance.db";

pub const POLICY_DB_SCHEMA_APPROVALS: &str = "
    CREATE TABLE IF NOT EXISTS approvals (
        approval_id TEXT PRIMARY KEY,
        action_fingerprint TEXT NOT NULL,
        actor TEXT NOT NULL,
        ts TEXT NOT NULL,
        scope TEXT NOT NULL,
        expires_at TEXT
    )
";
pub const POLICY_DB_SCHEMA_INDEX: &str =
    "CREATE INDEX IF NOT EXISTS idx_approvals_fingerprint ON approvals(action_fingerprint)";

pub const HEALTH_DB_SCHEMA_CLAIMS: &str = "
    CREATE TABLE IF NOT EXISTS claims (
        id TEXT PRIMARY KEY,
        subject TEXT NOT NULL,
        kind TEXT NOT NULL,
        provenance TEXT,
        created_at TEXT NOT NULL
    )
";
pub const HEALTH_DB_SCHEMA_PROOF_EVENTS: &str = "
    CREATE TABLE IF NOT EXISTS proof_events (
        event_id TEXT PRIMARY KEY,
        claim_id TEXT NOT NULL,
        ts TEXT NOT NULL,
        surface TEXT NOT NULL,
        result TEXT NOT NULL,
        sla_seconds INTEGER NOT NULL,
        FOREIGN KEY(claim_id) REFERENCES claims(id)
    )
";
pub const HEALTH_DB_SCHEMA_INDEX_PROOF_CLAIM: &str =
    "CREATE INDEX IF NOT EXISTS idx_proof_events_claim_id ON proof_events(claim_id)";

pub const HEALTH_DB_SCHEMA_HEALTH_CACHE: &str = "
    CREATE TABLE IF NOT EXISTS health_cache (
        claim_id TEXT PRIMARY KEY,
        computed_state TEXT NOT NULL,
        reason TEXT,
        updated_at TEXT NOT NULL,
        FOREIGN KEY(claim_id) REFERENCES claims(id)
    )
";

pub const FEEDBACK_DB_SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS feedback (
        id TEXT PRIMARY KEY,
        source TEXT NOT NULL,
        text TEXT NOT NULL,
        links TEXT,
        created_at TEXT NOT NULL
    )
";

pub const ARCHIVE_DB_SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS archives (
        id TEXT PRIMARY KEY,
        path TEXT NOT NULL,
        content_hash TEXT NOT NULL,
        summary_hash TEXT NOT NULL,
        created_at TEXT NOT NULL
    )
";

pub const GOVERNANCE_DB_SCHEMA_OBLIGATIONS: &str = "
    CREATE TABLE IF NOT EXISTS obligations (
        id TEXT PRIMARY KEY,
        intent_ref TEXT NOT NULL,
        risk_tier TEXT NOT NULL,
        required_proofs TEXT NOT NULL, -- JSON array of claim IDs or proof labels
        state_commit_root TEXT,
        status TEXT NOT NULL DEFAULT 'open', -- open, met, failed
        created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL,
        metadata TEXT -- JSON blob for extra info
    )
";

pub const GOVERNANCE_DB_SCHEMA_OBLIGATION_EDGES: &str = "
    CREATE TABLE IF NOT EXISTS obligation_edges (
        edge_id TEXT PRIMARY KEY,
        from_id TEXT NOT NULL,
        to_id TEXT NOT NULL,
        kind TEXT NOT NULL DEFAULT 'depends_on',
        created_at TEXT NOT NULL,
        UNIQUE(from_id, to_id),
        FOREIGN KEY(from_id) REFERENCES obligations(id) ON DELETE CASCADE,
        FOREIGN KEY(to_id) REFERENCES obligations(id) ON DELETE CASCADE
    )
";

// --- 2. Memory Bin ---
pub const MEMORY_DB_NAME: &str = "memory.db";
/// Historical basename for migration discovery only — not a runtime write target.
pub const MEMORY_EVENTS_NAME: &str = "memory.events.jsonl";
pub const MEMORY_SCHEMA_VERSION: u32 = 1;
pub const MEMORY_META_NAMESPACE: &str = "memory";
pub const FEDERATION_META_NAMESPACE: &str = "federation";
pub const TODO_META_NAMESPACE: &str = "todo";
pub const LCM_META_NAMESPACE: &str = "lcm";

pub const MEMORY_DB_SCHEMA_META: &str = "
    CREATE TABLE IF NOT EXISTS meta (
        namespace TEXT NOT NULL,
        key TEXT NOT NULL,
        value TEXT NOT NULL,
        PRIMARY KEY(namespace, key)
    ) WITHOUT ROWID
";

pub const MEMORY_DB_SCHEMA_NODES: &str = "
    CREATE TABLE IF NOT EXISTS nodes (
        id TEXT PRIMARY KEY,
        node_type TEXT NOT NULL,
        status TEXT NOT NULL DEFAULT 'active',
        priority TEXT NOT NULL DEFAULT 'notable',
        confidence TEXT NOT NULL DEFAULT 'agent_inferred',
        title TEXT NOT NULL,
        body TEXT NOT NULL DEFAULT '',
        scope TEXT NOT NULL DEFAULT 'repo',
        tags TEXT NOT NULL DEFAULT '',
        created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL,
        effective_from TEXT,
        effective_to TEXT,
        dir_path TEXT NOT NULL,
        actor TEXT NOT NULL DEFAULT 'decapod'
    )
";

#[deprecated(note = "sources fold into node_edges with edge_type='source' (#1128)")]
pub const MEMORY_DB_SCHEMA_SOURCES: &str = "
    CREATE TABLE IF NOT EXISTS sources (
        id TEXT PRIMARY KEY,
        node_id TEXT NOT NULL,
        source TEXT NOT NULL,
        created_at TEXT NOT NULL,
        FOREIGN KEY(node_id) REFERENCES nodes(id)
    )
";

#[deprecated(note = "use MEMORY_DB_SCHEMA_NODE_EDGES (#1128)")]
pub const MEMORY_DB_SCHEMA_EDGES: &str = "
    CREATE TABLE IF NOT EXISTS edges (
        id TEXT PRIMARY KEY,
        source_id TEXT NOT NULL,
        target_id TEXT NOT NULL,
        edge_type TEXT NOT NULL,
        created_at TEXT NOT NULL,
        actor TEXT NOT NULL DEFAULT 'decapod',
        FOREIGN KEY(source_id) REFERENCES nodes(id),
        FOREIGN KEY(target_id) REFERENCES nodes(id)
    )
";

#[deprecated(note = "use EVENTS_TABLE_SCHEMA with stream='federation' (#1127)")]
pub const MEMORY_DB_SCHEMA_EVENTS: &str = "
    CREATE TABLE IF NOT EXISTS federation_events (
        event_id TEXT PRIMARY KEY,
        ts TEXT NOT NULL,
        event_type TEXT NOT NULL,
        node_id TEXT,
        payload TEXT NOT NULL,
        actor TEXT NOT NULL
    )
";

pub const MEMORY_DB_INDEX_NODES_TYPE: &str =
    "CREATE INDEX IF NOT EXISTS idx_fed_nodes_type ON nodes(node_type)";
pub const MEMORY_DB_INDEX_NODES_STATUS: &str =
    "CREATE INDEX IF NOT EXISTS idx_fed_nodes_status ON nodes(status)";
pub const MEMORY_DB_INDEX_NODES_SCOPE: &str =
    "CREATE INDEX IF NOT EXISTS idx_fed_nodes_scope ON nodes(scope)";
pub const MEMORY_DB_INDEX_NODES_PRIORITY: &str =
    "CREATE INDEX IF NOT EXISTS idx_fed_nodes_priority ON nodes(priority)";
pub const MEMORY_DB_INDEX_NODES_UPDATED: &str =
    "CREATE INDEX IF NOT EXISTS idx_fed_nodes_updated ON nodes(updated_at)";
pub const MEMORY_DB_INDEX_SOURCES_NODE: &str =
    "CREATE INDEX IF NOT EXISTS idx_fed_sources_node ON sources(node_id)";
pub const MEMORY_DB_INDEX_EDGES_SOURCE: &str =
    "CREATE INDEX IF NOT EXISTS idx_fed_edges_source ON edges(source_id)";
pub const MEMORY_DB_INDEX_EDGES_TARGET: &str =
    "CREATE INDEX IF NOT EXISTS idx_fed_edges_target ON edges(target_id)";
pub const MEMORY_DB_INDEX_EDGES_TYPE: &str =
    "CREATE INDEX IF NOT EXISTS idx_fed_edges_type ON edges(edge_type)";
pub const MEMORY_DB_INDEX_EVENTS_NODE: &str =
    "CREATE INDEX IF NOT EXISTS idx_fed_events_node ON federation_events(node_id)";

pub const KNOWLEDGE_DB_SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS knowledge (
        id TEXT PRIMARY KEY,
        title TEXT NOT NULL,
        content TEXT NOT NULL,
        provenance TEXT NOT NULL,
        claim_id TEXT,
        tags TEXT DEFAULT '',
        created_at TEXT NOT NULL,
        updated_at TEXT,
        dir_path TEXT NOT NULL,
        scope TEXT NOT NULL,
        status TEXT NOT NULL DEFAULT 'active',
        merge_key TEXT DEFAULT '',
        supersedes_id TEXT,
        ttl_policy TEXT NOT NULL DEFAULT 'persistent',
        expires_ts TEXT
    )
";

pub const KNOWLEDGE_DB_INDEX_STATUS: &str =
    "CREATE INDEX IF NOT EXISTS idx_knowledge_status ON knowledge(status)";
pub const KNOWLEDGE_DB_INDEX_CREATED: &str =
    "CREATE INDEX IF NOT EXISTS idx_knowledge_created ON knowledge(created_at)";
pub const KNOWLEDGE_DB_INDEX_MERGE_KEY: &str =
    "CREATE INDEX IF NOT EXISTS idx_knowledge_merge_key ON knowledge(merge_key)";
pub const KNOWLEDGE_DB_INDEX_ACTIVE_MERGE_SCOPE: &str = "CREATE INDEX IF NOT EXISTS idx_knowledge_active_merge_scope ON knowledge(status, merge_key, scope)";

// Legacy Decide Schemas (preserved for migration)
pub const DECIDE_DB_SCHEMA_SESSIONS: &str = "
    CREATE TABLE IF NOT EXISTS sessions (
        id TEXT PRIMARY KEY,
        tree_id TEXT NOT NULL,
        title TEXT NOT NULL,
        description TEXT DEFAULT '',
        status TEXT NOT NULL DEFAULT 'active',
        federation_node_id TEXT,
        created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL,
        completed_at TEXT,
        dir_path TEXT NOT NULL,
        scope TEXT NOT NULL DEFAULT 'repo',
        actor TEXT NOT NULL DEFAULT 'decapod'
    )
";
pub const DECIDE_DB_SCHEMA_DECISIONS: &str = "
    CREATE TABLE IF NOT EXISTS decisions (
        id TEXT PRIMARY KEY,
        session_id TEXT NOT NULL,
        question_id TEXT NOT NULL,
        tree_id TEXT NOT NULL,
        question_text TEXT NOT NULL,
        chosen_value TEXT NOT NULL,
        chosen_label TEXT NOT NULL,
        rationale TEXT DEFAULT '',
        user_note TEXT DEFAULT '',
        federation_node_id TEXT,
        created_at TEXT NOT NULL,
        actor TEXT NOT NULL DEFAULT 'decapod',
        FOREIGN KEY(session_id) REFERENCES sessions(id)
    )
";

// Federation uses the same schema as Memory but stores data in a separate
// database file (`federation.db` vs `memory.db`). This allows subsystems
// like `primitives` to maintain an independent knowledge graph instance
// while sharing the identical table structure.
pub const KNOWLEDGE_DB_NAME: &str = "knowledge.db";
pub const FEDERATION_DB_NAME: &str = "federation.db";
/// Historical basename for migration discovery only — not a runtime write target.
pub const FEDERATION_EVENTS_NAME: &str = "federation.events.jsonl";
pub const FEDERATION_SCHEMA_VERSION: u32 = 1;
pub const FEDERATION_DB_SCHEMA_META: &str = MEMORY_DB_SCHEMA_META;
pub const FEDERATION_DB_SCHEMA_NODES: &str = MEMORY_DB_SCHEMA_NODES;
#[allow(deprecated)]
pub const FEDERATION_DB_SCHEMA_SOURCES: &str = MEMORY_DB_SCHEMA_SOURCES;
#[allow(deprecated)]
pub const FEDERATION_DB_SCHEMA_EDGES: &str = MEMORY_DB_SCHEMA_EDGES;
#[allow(deprecated)]
pub const FEDERATION_DB_SCHEMA_EVENTS: &str = MEMORY_DB_SCHEMA_EVENTS;
pub const FEDERATION_DB_INDEX_NODES_TYPE: &str = MEMORY_DB_INDEX_NODES_TYPE;
pub const FEDERATION_DB_INDEX_NODES_STATUS: &str = MEMORY_DB_INDEX_NODES_STATUS;
pub const FEDERATION_DB_INDEX_NODES_SCOPE: &str = MEMORY_DB_INDEX_NODES_SCOPE;
pub const FEDERATION_DB_INDEX_NODES_PRIORITY: &str = MEMORY_DB_INDEX_NODES_PRIORITY;
pub const FEDERATION_DB_INDEX_NODES_UPDATED: &str = MEMORY_DB_INDEX_NODES_UPDATED;
pub const FEDERATION_DB_INDEX_SOURCES_NODE: &str = MEMORY_DB_INDEX_SOURCES_NODE;
pub const FEDERATION_DB_INDEX_EDGES_SOURCE: &str = MEMORY_DB_INDEX_EDGES_SOURCE;
pub const FEDERATION_DB_INDEX_EDGES_TARGET: &str = MEMORY_DB_INDEX_EDGES_TARGET;
pub const FEDERATION_DB_INDEX_EDGES_TYPE: &str = MEMORY_DB_INDEX_EDGES_TYPE;
pub const FEDERATION_DB_INDEX_EVENTS_NODE: &str = MEMORY_DB_INDEX_EVENTS_NODE;

pub const DECIDE_DB_NAME: &str = "decisions.db";
pub const DECIDE_SCHEMA_VERSION: u32 = 1;
pub const DECIDE_DB_SCHEMA_META: &str = MEMORY_DB_SCHEMA_META;
pub const DECIDE_DB_INDEX_DECISIONS_SESSION: &str =
    "CREATE INDEX IF NOT EXISTS idx_decisions_session ON decisions(session_id)";
pub const DECIDE_DB_INDEX_DECISIONS_TREE: &str =
    "CREATE INDEX IF NOT EXISTS idx_decisions_tree ON decisions(tree_id)";
pub const DECIDE_DB_INDEX_SESSIONS_TREE: &str =
    "CREATE INDEX IF NOT EXISTS idx_sessions_tree ON sessions(tree_id)";
pub const DECIDE_DB_INDEX_SESSIONS_STATUS: &str =
    "CREATE INDEX IF NOT EXISTS idx_sessions_status ON sessions(status)";

// --- 3. Automation Bin ---
pub const AUTOMATION_DB_NAME: &str = "automation.db";
pub const CRON_DB_NAME: &str = "cron.db";
pub const REFLEX_DB_NAME: &str = "reflex.db";

pub const CRON_DB_SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS cron_jobs (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        description TEXT DEFAULT '',
        schedule TEXT NOT NULL,
        command TEXT NOT NULL,
        status TEXT NOT NULL DEFAULT 'active',
        last_run TEXT,
        next_run TEXT,
        tags TEXT DEFAULT '',
        created_at TEXT NOT NULL,
        updated_at TEXT,
        dir_path TEXT NOT NULL,
        scope TEXT NOT NULL
    )
";

pub const REFLEX_DB_SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS reflexes (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        description TEXT DEFAULT '',
        trigger_type TEXT NOT NULL,
        trigger_config TEXT DEFAULT '{}',
        action_type TEXT NOT NULL,
        action_config TEXT NOT NULL,
        status TEXT NOT NULL DEFAULT 'active',
        tags TEXT DEFAULT '',
        created_at TEXT NOT NULL,
        updated_at TEXT,
        dir_path TEXT NOT NULL,
        scope TEXT NOT NULL
    )
";

// --- 4. Transactional Bin (TODO) ---
pub const TODO_DB_NAME: &str = "todo.db";
/// Historical basename for migration discovery only — not a runtime write target.
pub const TODO_EVENTS_NAME: &str = "todo.events.jsonl";
pub const TODO_SCHEMA_VERSION: u32 = 18;

pub const TODO_DB_SCHEMA_META: &str = "
    CREATE TABLE IF NOT EXISTS meta (
        namespace TEXT NOT NULL,
        key TEXT NOT NULL,
        value TEXT NOT NULL,
        PRIMARY KEY(namespace, key)
    ) WITHOUT ROWID
";

pub const TODO_DB_SCHEMA_TASKS: &str = "
    CREATE TABLE IF NOT EXISTS tasks (
        id TEXT PRIMARY KEY,
        hash TEXT NOT NULL,
        title TEXT NOT NULL,
        description TEXT DEFAULT '',
        tags TEXT DEFAULT '',
        owner TEXT DEFAULT '',
        due TEXT,
        ref TEXT DEFAULT '',
        status TEXT NOT NULL DEFAULT 'open',
        created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL,
        completed_at TEXT,
        closed_at TEXT,
        dir_path TEXT NOT NULL,
        scope TEXT NOT NULL,
        parent_task_id TEXT,
        priority TEXT DEFAULT 'medium',
        depends_on TEXT DEFAULT '',
        blocks TEXT DEFAULT '',
        category TEXT DEFAULT '',
        component TEXT DEFAULT '',
        assigned_to TEXT DEFAULT '',
        assigned_at TEXT,
        one_shot INTEGER DEFAULT 0,
        lease_expires_at TEXT,
        lease_generation INTEGER DEFAULT 0,
        lease_lifecycle TEXT DEFAULT '',
        intent_anchor TEXT DEFAULT '',
        revision INTEGER NOT NULL DEFAULT 0
    )
";

#[deprecated(note = "use EVENTS_TABLE_SCHEMA with stream='todo' (#1127)")]
pub const TODO_DB_SCHEMA_TASK_EVENTS: &str = "
    CREATE TABLE IF NOT EXISTS task_events (
        event_id TEXT PRIMARY KEY,
        ts TEXT NOT NULL,
        event_type TEXT NOT NULL,
        task_id TEXT,
        payload TEXT NOT NULL,
        actor TEXT NOT NULL
    )
";

pub const TODO_DB_SCHEMA_INDEX_STATUS: &str =
    "CREATE INDEX IF NOT EXISTS idx_tasks_status ON tasks(status)";
pub const TODO_DB_SCHEMA_INDEX_SCOPE: &str =
    "CREATE INDEX IF NOT EXISTS idx_tasks_scope ON tasks(scope)";
pub const TODO_DB_SCHEMA_INDEX_DIR: &str =
    "CREATE INDEX IF NOT EXISTS idx_tasks_dir ON tasks(dir_path)";
pub const TODO_DB_SCHEMA_INDEX_HASH: &str =
    "CREATE INDEX IF NOT EXISTS idx_tasks_hash ON tasks(hash)";
pub const TODO_DB_SCHEMA_INDEX_EVENTS_TASK: &str =
    "CREATE INDEX IF NOT EXISTS idx_events_task ON task_events(task_id)";

pub const TODO_DB_SCHEMA_TASK_VERIFICATION: &str = "
    CREATE TABLE IF NOT EXISTS task_verification (
        todo_id TEXT PRIMARY KEY,
        proof_plan TEXT NOT NULL DEFAULT '[]',
        verification_artifacts TEXT,
        last_verified_at TEXT,
        last_verified_status TEXT,
        last_verified_notes TEXT,
        verification_policy_days INTEGER NOT NULL DEFAULT 90,
        updated_at TEXT NOT NULL,
        FOREIGN KEY(todo_id) REFERENCES tasks(id) ON DELETE CASCADE
    )
";

pub const TODO_DB_SCHEMA_INDEX_VERIFICATION_STATUS: &str = "
    CREATE INDEX IF NOT EXISTS idx_task_verification_status
    ON task_verification(last_verified_status)
";

pub const TODO_DB_SCHEMA_CATEGORIES: &str = "
    CREATE TABLE IF NOT EXISTS categories (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL UNIQUE,
        description TEXT DEFAULT '',
        keywords TEXT DEFAULT '',
        created_at TEXT NOT NULL
    )
";

#[deprecated(note = "use AGENTS_TABLE_SCHEMA category_claims_json (#1129)")]
pub const TODO_DB_SCHEMA_AGENT_CATEGORY_CLAIMS: &str = "
    CREATE TABLE IF NOT EXISTS agent_category_claims (
        id TEXT PRIMARY KEY,
        agent_id TEXT NOT NULL,
        category TEXT NOT NULL UNIQUE,
        claimed_at TEXT NOT NULL,
        updated_at TEXT NOT NULL
    )
";

pub const TODO_DB_SCHEMA_INDEX_AGENT_CATEGORY_AGENT: &str =
    "CREATE INDEX IF NOT EXISTS idx_agent_category_agent ON agent_category_claims(agent_id)";

#[deprecated(note = "use AGENTS_TABLE_SCHEMA (#1129)")]
pub const TODO_DB_SCHEMA_AGENT_PRESENCE: &str = "
    CREATE TABLE IF NOT EXISTS agent_presence (
        agent_id TEXT PRIMARY KEY,
        last_seen TEXT NOT NULL,
        status TEXT NOT NULL DEFAULT 'active',
        updated_at TEXT NOT NULL
    )
";

pub const TODO_DB_SCHEMA_INDEX_AGENT_PRESENCE_LAST_SEEN: &str =
    "CREATE INDEX IF NOT EXISTS idx_agent_presence_last_seen ON agent_presence(last_seen)";

#[deprecated(note = "use AGENTS_TABLE_SCHEMA trust_level (#1129)")]
pub const TODO_DB_SCHEMA_AGENT_TRUST: &str = "
    CREATE TABLE IF NOT EXISTS agent_trust (
        agent_id TEXT PRIMARY KEY,
        trust_level TEXT NOT NULL DEFAULT 'basic',
        granted_at TEXT NOT NULL,
        updated_at TEXT NOT NULL,
        granted_by TEXT NOT NULL DEFAULT 'system'
    )
";

pub const TODO_DB_SCHEMA_INDEX_AGENT_TRUST_LEVEL: &str =
    "CREATE INDEX IF NOT EXISTS idx_agent_trust_level ON agent_trust(trust_level)";

pub const TODO_DB_SCHEMA_RISK_ZONES: &str = "
    CREATE TABLE IF NOT EXISTS risk_zones (
        id TEXT PRIMARY KEY,
        zone_name TEXT NOT NULL UNIQUE,
        description TEXT DEFAULT '',
        required_trust_level TEXT NOT NULL DEFAULT 'basic',
        requires_approval BOOLEAN NOT NULL DEFAULT 0,
        created_at TEXT NOT NULL
    )
";

pub const TODO_DB_SCHEMA_TASK_OWNERS: &str = "
    CREATE TABLE IF NOT EXISTS task_owners (
        id TEXT PRIMARY KEY,
        task_id TEXT NOT NULL,
        agent_id TEXT NOT NULL,
        claimed_at TEXT NOT NULL,
        claim_type TEXT NOT NULL DEFAULT 'primary',
        FOREIGN KEY(task_id) REFERENCES tasks(id) ON DELETE CASCADE
    )
";

pub const TODO_DB_SCHEMA_INDEX_TASK_OWNERS_UNIQUE: &str = "CREATE UNIQUE INDEX IF NOT EXISTS idx_task_owners_task_agent ON task_owners(task_id, agent_id)";

pub const TODO_DB_SCHEMA_TASK_DEPENDENCIES: &str = "
    CREATE TABLE IF NOT EXISTS task_dependencies (
        id TEXT PRIMARY KEY,
        task_id TEXT NOT NULL,
        depends_on_task_id TEXT NOT NULL,
        created_at TEXT NOT NULL,
        UNIQUE(task_id, depends_on_task_id),
        FOREIGN KEY(task_id) REFERENCES tasks(id) ON DELETE CASCADE,
        FOREIGN KEY(depends_on_task_id) REFERENCES tasks(id) ON DELETE CASCADE
    )
";

pub const TODO_DB_SCHEMA_INDEX_TASK_DEPS_DEPENDS_ON: &str = "CREATE INDEX IF NOT EXISTS idx_task_dependencies_depends_on ON task_dependencies(depends_on_task_id)";

#[deprecated(note = "use AGENTS_TABLE_SCHEMA expertise_json (#1129)")]
pub const TODO_DB_SCHEMA_AGENT_EXPERTISE: &str = "
    CREATE TABLE IF NOT EXISTS agent_expertise (
        id TEXT PRIMARY KEY,
        agent_id TEXT NOT NULL,
        category TEXT NOT NULL,
        expertise_level TEXT NOT NULL DEFAULT 'intermediate',
        claimed_at TEXT NOT NULL,
        updated_at TEXT NOT NULL,
        UNIQUE(agent_id, category)
    )
";

pub const TODO_DB_SCHEMA_INDEX_AGENT_EXPERTISE_AGENT: &str =
    "CREATE INDEX IF NOT EXISTS idx_agent_expertise_agent ON agent_expertise(agent_id)";

pub const HEALTH_DB_NAME: &str = "health.db";
pub const POLICY_DB_NAME: &str = "policy.db";
pub const FEEDBACK_DB_NAME: &str = "feedback.db";
pub const ARCHIVE_DB_NAME: &str = "archive.db";
pub const APTITUDE_DB_NAME: &str = "aptitude.db";

// --- Aptitude Schemas ---

pub const APTITUDE_DB_SCHEMA_PREFERENCES: &str = "
    CREATE TABLE IF NOT EXISTS preferences (
        id TEXT PRIMARY KEY,
        category TEXT NOT NULL,
        key TEXT NOT NULL,
        value TEXT NOT NULL,
        context TEXT,
        source TEXT NOT NULL,
        confidence INTEGER DEFAULT 100,
        created_at TEXT NOT NULL,
        updated_at TEXT,
        last_accessed_at TEXT,
        access_count INTEGER DEFAULT 0,
        UNIQUE(category, key)
    )
";

#[deprecated(note = "patterns live in meta namespace aptitude (#1131)")]
pub const APTITUDE_DB_SCHEMA_PATTERNS: &str = "
    CREATE TABLE IF NOT EXISTS patterns (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL UNIQUE,
        category TEXT NOT NULL,
        regex_pattern TEXT NOT NULL,
        preference_category TEXT,
        preference_key TEXT,
        description TEXT,
        created_at TEXT NOT NULL
    )
";

pub const APTITUDE_DB_SCHEMA_OBSERVATIONS: &str = "
    CREATE TABLE IF NOT EXISTS observations (
        id TEXT PRIMARY KEY,
        content TEXT NOT NULL,
        category TEXT,
        matched_pattern_id TEXT,
        processed INTEGER DEFAULT 0,
        created_at TEXT NOT NULL,
        FOREIGN KEY(matched_pattern_id) REFERENCES patterns(id)
    )
";

pub const APTITUDE_DB_SCHEMA_CONSOLIDATIONS: &str = "
    CREATE TABLE IF NOT EXISTS consolidations (
        id TEXT PRIMARY KEY,
        source_type TEXT NOT NULL,
        source_id TEXT NOT NULL,
        target_type TEXT NOT NULL,
        target_id TEXT NOT NULL,
        reason TEXT,
        created_at TEXT NOT NULL
    )
";

pub const APTITUDE_DB_SCHEMA_AGENT_PROMPTS: &str = "
    CREATE TABLE IF NOT EXISTS agent_prompts (
        id TEXT PRIMARY KEY,
        context TEXT NOT NULL,
        prompt_text TEXT NOT NULL,
        priority INTEGER DEFAULT 100,
        active INTEGER DEFAULT 1,
        usage_count INTEGER DEFAULT 0,
        last_shown_at TEXT,
        created_at TEXT NOT NULL,
        updated_at TEXT
    )
";

pub const APTITUDE_DB_SCHEMA_INDEX_PREF_KEY: &str =
    "CREATE INDEX IF NOT EXISTS idx_preferences_key ON preferences(key)";
pub const APTITUDE_DB_SCHEMA_INDEX_PREF_ACCESS: &str =
    "CREATE INDEX IF NOT EXISTS idx_preferences_access ON preferences(last_accessed_at)";
pub const APTITUDE_DB_SCHEMA_INDEX_PATTERN_CATEGORY: &str =
    "CREATE INDEX IF NOT EXISTS idx_patterns_category ON patterns(category)";
pub const APTITUDE_DB_SCHEMA_INDEX_OBS_PROCESSED: &str =
    "CREATE INDEX IF NOT EXISTS idx_observations_processed ON observations(processed)";
pub const APTITUDE_DB_SCHEMA_INDEX_PROMPT_CONTEXT: &str =
    "CREATE INDEX IF NOT EXISTS idx_agent_prompts_context ON agent_prompts(context)";

// --- 5. LCM Bin (Lossless Context Management) ---
pub const LCM_DB_NAME: &str = "lcm.db";
/// Historical basename for migration discovery only — not a runtime write target.
pub const LCM_EVENTS_NAME: &str = "lcm.events.jsonl";

pub const LCM_DB_SCHEMA_ORIGINALS_INDEX: &str = "
    CREATE TABLE IF NOT EXISTS originals_index (
        content_hash TEXT PRIMARY KEY,
        event_id TEXT NOT NULL,
        ts TEXT NOT NULL,
        actor TEXT NOT NULL,
        kind TEXT NOT NULL,
        byte_size INTEGER NOT NULL,
        session_id TEXT
    )
";

pub const LCM_DB_SCHEMA_SUMMARIES: &str = "
    CREATE TABLE IF NOT EXISTS summaries (
        summary_hash TEXT PRIMARY KEY,
        ts TEXT NOT NULL,
        scope TEXT NOT NULL,
        original_hashes TEXT NOT NULL,
        summary_text TEXT NOT NULL,
        token_estimate INTEGER NOT NULL
    )
";

pub const LCM_DB_SCHEMA_META: &str = "
    CREATE TABLE IF NOT EXISTS meta (
        namespace TEXT NOT NULL,
        key TEXT NOT NULL,
        value TEXT NOT NULL,
        PRIMARY KEY(namespace, key)
    ) WITHOUT ROWID
";

pub const LCM_DB_INDEX_ORIGINALS_KIND: &str =
    "CREATE INDEX IF NOT EXISTS idx_lcm_originals_kind ON originals_index(kind)";
pub const LCM_DB_INDEX_ORIGINALS_TS: &str =
    "CREATE INDEX IF NOT EXISTS idx_lcm_originals_ts ON originals_index(ts)";
pub const LCM_DB_INDEX_SUMMARIES_SCOPE: &str =
    "CREATE INDEX IF NOT EXISTS idx_lcm_summaries_scope ON summaries(scope)";

// --- 6. Map Operators ---
/// Historical basename for migration discovery only — not a runtime write target.
pub const MAP_EVENTS_NAME: &str = "map.events.jsonl";

// --- 7. Lossless Compact Storage & Migration Manifests (#1630) ---

/// Shared `meta` namespace for physical storage format compatibility markers.
pub const STORAGE_FORMAT_META_NAMESPACE: &str = "storage";
/// Current physical compact storage format revision.
pub const STORAGE_FORMAT_VERSION: u32 = 2;
/// Minimum binary release able to read stores written in compact format v2.
/// First released with the `_ce_v1` event codec and component journal in v0.144.2 (#1663, #1739).
pub const STORAGE_MIN_READER_VERSION: &str = "0.144.2";
/// Minimum binary release able to write stores migrated to compact format v2.
/// First released with the `_ce_v1` event codec and component journal in v0.144.2 (#1663, #1739).
pub const STORAGE_MIN_WRITER_VERSION: &str = "0.144.2";

/// Domain-separated, codec-versioned, length-and-SHA256-keyed lossless component store.
/// Keyed by `(component_kind, codec_version, byte_len, content_sha256)` so distinct
/// domains, codecs, or lengths can never collide.
pub const STORAGE_COMPONENTS_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS storage_components (
    component_kind TEXT NOT NULL,
    codec_version INTEGER NOT NULL,
    byte_len INTEGER NOT NULL CHECK(byte_len >= 0),
    content_sha256 TEXT NOT NULL,
    stored_bytes BLOB NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY(component_kind, codec_version, byte_len, content_sha256)
) WITHOUT ROWID;";

/// Reachability reference index from durable owners (`task_checkpoint`, `task_transfer`, etc.)
/// to `storage_components`, supporting O(1) reference-aware garbage collection and SQLite FK safety.
pub const STORAGE_COMPONENT_REFS_SCHEMA: &str =
    "CREATE TABLE IF NOT EXISTS storage_component_refs (
    ref_scope TEXT NOT NULL,
    ref_id TEXT NOT NULL,
    component_kind TEXT NOT NULL,
    codec_version INTEGER NOT NULL,
    byte_len INTEGER NOT NULL,
    content_sha256 TEXT NOT NULL,
    PRIMARY KEY(ref_scope, ref_id, component_kind, codec_version, byte_len, content_sha256),
    FOREIGN KEY(component_kind, codec_version, byte_len, content_sha256)
        REFERENCES storage_components(component_kind, codec_version, byte_len, content_sha256)
        ON DELETE RESTRICT
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS idx_storage_component_refs_target
    ON storage_component_refs(component_kind, codec_version, byte_len, content_sha256);";

/// Redacted, source-bound pre/post checksum manifests for forward storage compaction migrations.
pub const STORAGE_MIGRATION_MANIFESTS_SCHEMA: &str =
    "CREATE TABLE IF NOT EXISTS storage_migration_manifests (
    migration_id TEXT PRIMARY KEY,
    schema_version TEXT NOT NULL,
    applied_at TEXT NOT NULL,
    binary_version TEXT NOT NULL,
    pre_digest TEXT NOT NULL,
    post_digest TEXT NOT NULL,
    manifest_json TEXT NOT NULL
) WITHOUT ROWID;";

/// Rebuildable causal-graph projection table for `decapod.causal-graph.v1` (#2446).
///
/// Strictly non-authoritative (`CHECK(grants_readiness = 0)`); lazily initialized
/// only on explicit projection rebuild or external observation ingestion so read-only
/// inquisitions remain physically zero-write and never mutate uninitialized stores.
pub const CAUSAL_EDGES_TABLE_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS causal_edges (
    edge_id TEXT PRIMARY KEY,
    repo_id TEXT NOT NULL,
    from_kind TEXT NOT NULL,
    from_id TEXT NOT NULL,
    to_kind TEXT NOT NULL,
    to_id TEXT NOT NULL,
    edge_kind TEXT NOT NULL,
    relationship_basis TEXT NOT NULL,
    commit_sha TEXT,
    hash_alg TEXT CHECK(hash_alg IS NULL OR hash_alg IN ('sha1', 'sha256')),
    branch TEXT,
    tag TEXT,
    valid_from TEXT,
    valid_until TEXT,
    observed_at TEXT NOT NULL,
    recorded_at TEXT NOT NULL,
    evidence_ref TEXT,
    grants_readiness INTEGER NOT NULL DEFAULT 0 CHECK(grants_readiness = 0),
    metadata_json TEXT NOT NULL DEFAULT '{}'
);
CREATE INDEX IF NOT EXISTS idx_causal_edges_from ON causal_edges(repo_id, from_kind, from_id);
CREATE INDEX IF NOT EXISTS idx_causal_edges_to ON causal_edges(repo_id, to_kind, to_id);
CREATE INDEX IF NOT EXISTS idx_causal_edges_commit ON causal_edges(repo_id, commit_sha);
CREATE INDEX IF NOT EXISTS idx_causal_edges_kind ON causal_edges(edge_kind);";

/// Bounded, secret-redacted local external SDLC observation table (#2446).
///
/// Enforces `CHECK(grants_readiness = 0)` at SQLite DDL level, bounds inline payload
/// size (`<= 262144` bytes) and TTL (`<= 31536000` seconds), keys observations by
/// composite `(extension_id, subject_key)`, and supports content-addressed payload
/// externalization into `storage_components`.
pub const EXTERNAL_OBSERVATIONS_TABLE_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS external_observations (
    observation_id TEXT PRIMARY KEY,
    repo_id TEXT NOT NULL,
    extension_id TEXT NOT NULL,
    subject_key TEXT NOT NULL,
    domain TEXT NOT NULL,
    entity_kind TEXT NOT NULL,
    schema_version TEXT NOT NULL,
    commit_sha TEXT,
    hash_alg TEXT CHECK(hash_alg IS NULL OR hash_alg IN ('sha1', 'sha256')),
    branch TEXT,
    tag TEXT,
    anchor_status TEXT NOT NULL CHECK(anchor_status IN ('anchored', 'unanchored_sha')),
    unanchored_reason TEXT,
    valid_from TEXT,
    valid_until TEXT,
    observed_at TEXT NOT NULL,
    recorded_at TEXT NOT NULL,
    fresh_until TEXT,
    expires_at TEXT,
    ttl_seconds INTEGER CHECK(ttl_seconds IS NULL OR (ttl_seconds > 0 AND ttl_seconds <= 31536000)),
    content_sha256 TEXT NOT NULL,
    payload_bytes INTEGER NOT NULL CHECK(payload_bytes >= 0 AND payload_bytes <= 262144),
    component_kind TEXT,
    component_codec_version INTEGER,
    inline_payload_json TEXT,
    grants_readiness INTEGER NOT NULL DEFAULT 0 CHECK(grants_readiness = 0),
    UNIQUE(repo_id, extension_id, subject_key, content_sha256)
);
CREATE INDEX IF NOT EXISTS idx_ext_obs_ext_subject ON external_observations(repo_id, extension_id, subject_key);
CREATE INDEX IF NOT EXISTS idx_ext_obs_commit ON external_observations(repo_id, commit_sha);
CREATE INDEX IF NOT EXISTS idx_ext_obs_domain_kind ON external_observations(domain, entity_kind);
CREATE INDEX IF NOT EXISTS idx_ext_obs_expires ON external_observations(expires_at);";
