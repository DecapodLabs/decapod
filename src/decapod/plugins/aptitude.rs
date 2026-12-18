//! Aptitude plugin: remembers user preferences and behaviors.
//!
//! This plugin catalogs distinct user expectations like:
//! - SSH key preferences for Git operations
//! - Branch naming conventions
//! - Code style preferences
//! - Commit message formats
//! - Workflow conventions
//! - Pattern recognition for auto-detection

use crate::core::broker::DbBroker;
use crate::core::db::params;
use crate::core::error;
use crate::core::schemas;
use crate::core::store::Store;
use crate::core::todo;
use fancy_regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

// ============================================================================
// DEFAULT DATA
// ============================================================================

#[allow(clippy::type_complexity)]
const DEFAULT_PATTERNS: &[(&str, &str, &str, Option<&str>, Option<&str>, &str)] = &[
    (
        "ssh_preference",
        "preferences",
        r"(?i)(?:use|prefer)\s+(?:ssh\s+)?key\s+(\w+)",
        Some("git"),
        Some("ssh_key"),
        "Detects SSH key preferences",
    ),
    (
        "commit_style_conventional",
        "preferences",
        r"(?i)(?:use|follow)\s+conventional\s+commits?",
        Some("git"),
        Some("commit_style"),
        "Detects conventional commit preference",
    ),
    (
        "branch_naming",
        "preferences",
        r"(?i)(?:branch\s+name|naming)\s+(?:with|using)\s+(\w+[/-]\w+)",
        Some("git"),
        Some("branch_pattern"),
        "Detects branch naming conventions",
    ),
    (
        "always_statement",
        "preferences",
        r"(?i)always\s+(\w+(?:\s+\w+){0,5})",
        None,
        None,
        "Detects 'always' preference statements",
    ),
    (
        "never_statement",
        "preferences",
        r"(?i)never\s+(\w+(?:\s+\w+){0,5})",
        None,
        None,
        "Detects 'never' preference statements",
    ),
    (
        "prefer_statement",
        "preferences",
        r"(?i)prefer\s+(?:to\s+)?(\w+(?:\s+\w+){0,10})",
        None,
        None,
        "Detects 'prefer' preference statements",
    ),
];

const DEFAULT_AGENT_PROMPTS: &[(&str, &str, i64)] = &[
    (
        "git_operations",
        "Check aptitude preferences for: SSH key usage, branch naming conventions, commit message style",
        100,
    ),
    (
        "code_style",
        "Check aptitude preferences for: formatting rules, naming conventions, style preferences",
        90,
    ),
    (
        "workflow",
        "Check aptitude preferences for: testing requirements, documentation needs, review processes",
        80,
    ),
    (
        "preference_recording",
        "When user expresses a preference (always/never/prefer), use 'decapod data aptitude add' to record it",
        95,
    ),
];

// ============================================================================
// DATA STRUCTURES
// ============================================================================

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Preference {
    pub id: String,
    pub category: String,
    pub key: String,
    pub value: String,
    pub context: Option<String>,
    pub source: String,
    pub confidence: i64,
    pub created_at: String,
    pub updated_at: Option<String>,
    pub last_accessed_at: Option<String>,
    pub access_count: i64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PreferenceInput {
    pub category: String,
    pub key: String,
    pub value: String,
    pub context: Option<String>,
    pub source: String,
    pub confidence: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Pattern {
    pub id: String,
    pub name: String,
    pub category: String,
    pub regex_pattern: String,
    pub preference_category: Option<String>,
    pub preference_key: Option<String>,
    pub description: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PatternInput {
    pub name: String,
    pub category: String,
    pub regex_pattern: String,
    pub preference_category: Option<String>,
    pub preference_key: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Observation {
    pub id: String,
    pub content: String,
    pub category: Option<String>,
    pub matched_pattern_id: Option<String>,
    pub processed: bool,
    pub created_at: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Consolidation {
    pub id: String,
    pub source_type: String,
    pub source_id: String,
    pub target_type: String,
    pub target_id: String,
    pub reason: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct AgentPrompt {
    pub id: String,
    pub context: String,
    pub prompt_text: String,
    pub priority: i64,
    pub active: bool,
    pub usage_count: i64,
    pub last_shown_at: Option<String>,
    pub created_at: String,
    pub updated_at: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SimilarityGroup {
    pub category: String,
    pub key: String,
    pub preferences: Vec<Preference>,
    pub similarity_reason: String,
}

// ============================================================================
// UTILITY FUNCTIONS
// ============================================================================

/// Shared meta namespace for aptitude key/value entries (patterns, observations).
const APTITUDE_META_NS: &str = "aptitude";

pub fn aptitude_db_path(root: &Path) -> PathBuf {
    root.join(crate::core::schemas::LOCAL_DB_NAME)
}

fn now_iso() -> String {
    crate::core::time::now_epoch_z()
}

fn pattern_meta_key(name: &str) -> String {
    format!("pattern:{name}")
}

fn observation_meta_key(id: &str) -> String {
    format!("observation:{id}")
}

// ============================================================================
// DATABASE INITIALIZATION
// ============================================================================

pub fn initialize_aptitude_db(root: &Path) -> Result<(), error::DecapodError> {
    // Broker policy is stored in the shared todo schema; initialize that
    // foundation before opening aptitude's tables in an isolated test/store.
    todo::initialize_todo_db(root)?;
    let broker = DbBroker::new(root);
    let db_path = aptitude_db_path(root);

    broker.with_conn(&db_path, "decapod", None, "aptitude.init", |conn| {
        // Shared meta table (namespace, key, value) holds patterns as JSON (#1131).
        conn.execute(schemas::TODO_DB_SCHEMA_META, [])?;
        // Keep preferences + agent_prompts as real tables (CLI still uses them).
        // patterns / observations / consolidations tables are no longer created.
        conn.execute(schemas::APTITUDE_DB_SCHEMA_PREFERENCES, [])?;
        conn.execute(schemas::APTITUDE_DB_SCHEMA_AGENT_PROMPTS, [])?;

        // Schema migrations: add columns if they don't exist
        // These will fail silently if columns already exist
        let _ = conn.execute("ALTER TABLE preferences ADD COLUMN confidence INTEGER DEFAULT 100", []);
        let _ = conn.execute("ALTER TABLE preferences ADD COLUMN last_accessed_at TEXT", []);
        let _ = conn.execute("ALTER TABLE preferences ADD COLUMN access_count INTEGER DEFAULT 0", []);

        // Create indexes
        conn.execute(schemas::APTITUDE_DB_SCHEMA_INDEX_PREF_KEY, [])?;
        conn.execute(schemas::APTITUDE_DB_SCHEMA_INDEX_PREF_ACCESS, [])?;
        conn.execute(schemas::APTITUDE_DB_SCHEMA_INDEX_PROMPT_CONTEXT, [])?;

        // Seed default patterns into meta (namespace=aptitude, key=pattern:{name})
        let now = now_iso();
        for (name, category, regex_pattern, pref_cat, pref_key, desc) in DEFAULT_PATTERNS {
            let pattern = Pattern {
                id: crate::core::ulid::new_ulid(),
                name: (*name).to_string(),
                category: (*category).to_string(),
                regex_pattern: (*regex_pattern).to_string(),
                preference_category: pref_cat.map(|s| s.to_string()),
                preference_key: pref_key.map(|s| s.to_string()),
                description: Some((*desc).to_string()),
                created_at: now.clone(),
            };
            let value = serde_json::to_string(&pattern).map_err(|e| {
                error::DecapodError::ValidationError(format!("serialize pattern: {e}"))
            })?;
            conn.execute(
                "INSERT OR IGNORE INTO meta(namespace, key, value) VALUES(?1, ?2, ?3)",
                params![APTITUDE_META_NS, pattern_meta_key(name), value],
            )?;
        }

        // Insert default agent prompts
        for (context, prompt, priority) in DEFAULT_AGENT_PROMPTS {
            conn.execute(
                "INSERT INTO agent_prompts(id, context, prompt_text, priority, active, usage_count, created_at)
                 SELECT ?1, ?2, ?3, ?4, 1, 0, ?5
                 WHERE NOT EXISTS(
                     SELECT 1 FROM agent_prompts WHERE context = ?2 AND prompt_text = ?3
                 )",
                params![crate::core::ulid::new_ulid(), context, prompt, priority, now],
            )?;
        }

        Ok(())
    })
}

// ============================================================================
// PREFERENCE CRUD
// ============================================================================

pub fn add_preference(
    store: &Store,
    input: PreferenceInput,
) -> Result<String, error::DecapodError> {
    crate::core::storage_contracts::validate_utf8_field(
        "category",
        &input.category,
        crate::core::storage_contracts::MAX_CATEGORY_BYTES,
        true,
    )?;
    crate::core::storage_contracts::validate_utf8_field(
        "key",
        &input.key,
        crate::core::storage_contracts::MAX_TITLE_BYTES,
        true,
    )?;
    crate::core::storage_contracts::validate_utf8_field(
        "value",
        &input.value,
        crate::core::storage_contracts::MAX_DESCRIPTION_BYTES,
        false,
    )?;
    crate::core::storage_contracts::validate_optional_utf8_field(
        "context",
        input.context.as_deref(),
        crate::core::storage_contracts::MAX_DESCRIPTION_BYTES,
        false,
    )?;
    crate::core::storage_contracts::validate_utf8_field(
        "source",
        &input.source,
        crate::core::storage_contracts::MAX_PATH_OR_REF_BYTES,
        true,
    )?;
    let broker = DbBroker::new(&store.root);
    let db_path = aptitude_db_path(&store.root);
    let id = crate::core::ulid::new_ulid();
    let now = now_iso();
    let confidence = input.confidence.unwrap_or(100);

    broker.with_conn(&db_path, "decapod", None, "aptitude.add", |conn| {
        conn.execute(
            "INSERT INTO preferences(id, category, key, value, context, source, confidence, created_at, updated_at, last_accessed_at, access_count)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, NULL, 0)
             ON CONFLICT(category, key) DO UPDATE SET
                value = excluded.value,
                context = excluded.context,
                source = excluded.source,
                confidence = excluded.confidence,
                updated_at = ?8",
            params![
                id,
                input.category,
                input.key,
                input.value,
                input.context,
                input.source,
                confidence,
                now
            ],
        )?;
        Ok(())
    })?;

    Ok(id)
}

pub fn get_preference(
    store: &Store,
    category: &str,
    key: &str,
) -> Result<Option<Preference>, error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = aptitude_db_path(&store.root);
    let now = now_iso();

    // Lookup updates access metrics, so it must use a write connection. The
    // operation name deliberately avoids the pure-read `.get` policy suffix.
    let pref = broker.with_conn(&db_path, "decapod", None, "aptitude.lookup", |conn| {
        // First, update access metrics
        conn.execute(
            "UPDATE preferences SET access_count = access_count + 1, last_accessed_at = ?1
             WHERE category = ?2 AND key = ?3",
            params![now, category, key],
        )?;

        let mut stmt = conn.prepare(
            "SELECT id, category, key, value, context, source, confidence, created_at, updated_at, last_accessed_at, access_count
             FROM preferences WHERE category = ?1 AND key = ?2",
        )?;
        let result = stmt.query_row(params![category, key], |row| {
            Ok(Preference {
                id: row.get(0)?,
                category: row.get(1)?,
                key: row.get(2)?,
                value: row.get(3)?,
                context: row.get(4)?,
                source: row.get(5)?,
                confidence: row.get(6)?,
                created_at: row.get(7)?,
                updated_at: row.get(8)?,
                last_accessed_at: row.get(9)?,
                access_count: row.get(10)?,
            })
        });

        match result {
            Ok(p) => Ok(Some(p)),
            Err(crate::core::db::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(error::DecapodError::StorageError(e)),
        }
    })?;

    Ok(pref)
}

pub fn get_preference_by_id(
    store: &Store,
    id: &str,
) -> Result<Option<Preference>, error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = aptitude_db_path(&store.root);

    let pref = broker.with_conn(&db_path, "decapod", None, "aptitude.get_by_id", |conn| {
        let mut stmt = conn.prepare(
            "SELECT id, category, key, value, context, source, confidence, created_at, updated_at, last_accessed_at, access_count
             FROM preferences WHERE id = ?1",
        )?;
        let result = stmt.query_row(params![id], |row| {
            Ok(Preference {
                id: row.get(0)?,
                category: row.get(1)?,
                key: row.get(2)?,
                value: row.get(3)?,
                context: row.get(4)?,
                source: row.get(5)?,
                confidence: row.get(6)?,
                created_at: row.get(7)?,
                updated_at: row.get(8)?,
                last_accessed_at: row.get(9)?,
                access_count: row.get(10)?,
            })
        });

        match result {
            Ok(p) => Ok(Some(p)),
            Err(crate::core::db::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(error::DecapodError::StorageError(e)),
        }
    })?;

    Ok(pref)
}

fn row_to_preference(row: &crate::core::db::Row) -> Result<Preference, crate::core::db::Error> {
    Ok(Preference {
        id: row.get(0)?,
        category: row.get(1)?,
        key: row.get(2)?,
        value: row.get(3)?,
        context: row.get(4)?,
        source: row.get(5)?,
        confidence: row.get(6)?,
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
        last_accessed_at: row.get(9)?,
        access_count: row.get(10)?,
    })
}

pub fn list_preferences(
    store: &Store,
    category: Option<&str>,
) -> Result<Vec<Preference>, error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = aptitude_db_path(&store.root);

    let entries = broker.with_conn(&db_path, "decapod", None, "aptitude.list", |conn| {
        let mut out = Vec::new();

        if let Some(cat) = category {
            let mut stmt = conn.prepare(
                "SELECT id, category, key, value, context, source, confidence, created_at, updated_at, last_accessed_at, access_count
                 FROM preferences WHERE category = ?1 ORDER BY key",
            )?;
            let rows = stmt.query_map([cat], row_to_preference)?;
            for r in rows {
                out.push(r?);
            }
        } else {
            let mut stmt = conn.prepare(
                "SELECT id, category, key, value, context, source, confidence, created_at, updated_at, last_accessed_at, access_count
                 FROM preferences ORDER BY category, key",
            )?;
            let rows = stmt.query_map([], row_to_preference)?;
            for r in rows {
                out.push(r?);
            }
        }

        Ok(out)
    })?;

    Ok(entries)
}

pub fn delete_preference(
    store: &Store,
    category: &str,
    key: &str,
) -> Result<bool, error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = aptitude_db_path(&store.root);

    let deleted = broker.with_conn(&db_path, "decapod", None, "aptitude.delete", |conn| {
        let rows = conn.execute(
            "DELETE FROM preferences WHERE category = ?1 AND key = ?2",
            params![category, key],
        )?;
        Ok(rows > 0)
    })?;

    Ok(deleted)
}

pub fn get_preferences_by_category(
    store: &Store,
) -> Result<HashMap<String, Vec<Preference>>, error::DecapodError> {
    let all = list_preferences(store, None)?;
    let mut grouped: HashMap<String, Vec<Preference>> = HashMap::new();

    for pref in all {
        grouped.entry(pref.category.clone()).or_default().push(pref);
    }

    Ok(grouped)
}

// ============================================================================
// PATTERN MANAGEMENT
// ============================================================================

pub fn add_pattern(store: &Store, input: PatternInput) -> Result<String, error::DecapodError> {
    crate::core::storage_contracts::validate_aptitude_pattern_write(
        &input.name,
        &input.category,
        &input.regex_pattern,
        input.preference_category.as_deref(),
        input.preference_key.as_deref(),
        input.description.as_deref(),
    )?;
    let broker = DbBroker::new(&store.root);
    let db_path = aptitude_db_path(&store.root);
    let now = now_iso();

    // Validate regex pattern
    if Regex::new(&input.regex_pattern).is_err() {
        return Err(error::DecapodError::ValidationError(
            "Invalid regex pattern".into(),
        ));
    }

    let id = broker.with_conn(&db_path, "decapod", None, "aptitude.pattern.add", |conn| {
        let key = pattern_meta_key(&input.name);
        // Preserve id + created_at on upsert (mirrors old ON CONFLICT(name) DO UPDATE).
        let existing = conn
            .query_row(
                "SELECT value FROM meta WHERE namespace = ?1 AND key = ?2",
                params![APTITUDE_META_NS, key],
                |row| row.get::<_, String>(0),
            )
            .ok()
            .and_then(|v| serde_json::from_str::<Pattern>(&v).ok());
        let id = existing
            .as_ref()
            .map(|p| p.id.clone())
            .unwrap_or_else(crate::core::ulid::new_ulid);
        let created_at = existing
            .as_ref()
            .map(|p| p.created_at.clone())
            .unwrap_or_else(|| now.clone());
        let pattern = Pattern {
            id: id.clone(),
            name: input.name.clone(),
            category: input.category.clone(),
            regex_pattern: input.regex_pattern.clone(),
            preference_category: input.preference_category.clone(),
            preference_key: input.preference_key.clone(),
            description: input.description.clone(),
            created_at,
        };
        let value = serde_json::to_string(&pattern)
            .map_err(|e| error::DecapodError::ValidationError(format!("serialize pattern: {e}")))?;
        conn.execute(
            "INSERT OR REPLACE INTO meta(namespace, key, value) VALUES(?1, ?2, ?3)",
            params![APTITUDE_META_NS, key, value],
        )?;
        Ok(id)
    })?;

    Ok(id)
}

pub fn list_patterns(store: &Store) -> Result<Vec<Pattern>, error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = aptitude_db_path(&store.root);

    let patterns =
        broker.with_conn(&db_path, "decapod", None, "aptitude.pattern.list", |conn| {
            let mut stmt = conn
                .prepare("SELECT value FROM meta WHERE namespace = ?1 AND key LIKE 'pattern:%'")?;
            let rows = stmt.query_map(params![APTITUDE_META_NS], |row| {
                let value: String = row.get(0)?;
                serde_json::from_str::<Pattern>(&value).map_err(|e| {
                    crate::core::db::Error::FromSqlConversionFailure(
                        0,
                        crate::core::db::types::Type::Text,
                        Box::new(e),
                    )
                })
            })?;

            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            out.sort_by(|a, b| {
                a.category
                    .cmp(&b.category)
                    .then_with(|| a.name.cmp(&b.name))
            });
            Ok(out)
        })?;

    Ok(patterns)
}

pub fn match_patterns(
    store: &Store,
    content: &str,
) -> Result<Vec<(Pattern, Vec<String>)>, error::DecapodError> {
    let patterns = list_patterns(store)?;
    let mut matches = Vec::new();

    for pattern in patterns {
        if let Ok(regex) = Regex::new(&pattern.regex_pattern) {
            let captures: Vec<String> = regex
                .captures_iter(content)
                .filter_map(|cap| cap.ok())
                .filter_map(|cap| cap.get(1).map(|m| m.as_str().to_string()))
                .collect();
            if !captures.is_empty() {
                matches.push((pattern, captures));
            }
        }
    }

    Ok(matches)
}

// ============================================================================
// OBSERVATION MANAGEMENT
// ============================================================================

pub fn record_observation(
    store: &Store,
    content: &str,
    category: Option<&str>,
) -> Result<String, error::DecapodError> {
    crate::core::storage_contracts::validate_aptitude_observation_write(content, category)?;
    let broker = DbBroker::new(&store.root);
    let db_path = aptitude_db_path(&store.root);
    let id = crate::core::ulid::new_ulid();
    let now = now_iso();

    // Try to match against patterns
    let patterns = match_patterns(store, content)?;
    let matched_pattern_id = patterns.first().map(|(p, _)| p.id.clone());

    let observation = Observation {
        id: id.clone(),
        content: content.to_string(),
        category: category.map(|s| s.to_string()),
        matched_pattern_id,
        processed: false,
        created_at: now,
    };
    let value = serde_json::to_string(&observation)
        .map_err(|e| error::DecapodError::ValidationError(format!("serialize observation: {e}")))?;

    broker.with_conn(&db_path, "decapod", None, "aptitude.observe", |conn| {
        // observations table folded away (#1131); store as meta JSON when needed for pending/CLI.
        conn.execute(
            "INSERT OR REPLACE INTO meta(namespace, key, value) VALUES(?1, ?2, ?3)",
            params![APTITUDE_META_NS, observation_meta_key(&id), value],
        )?;
        Ok(())
    })?;

    Ok(id)
}

pub fn list_pending_observations(
    store: &Store,
    limit: Option<usize>,
) -> Result<Vec<Observation>, error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = aptitude_db_path(&store.root);
    let limit = limit.unwrap_or(100);

    let observations = broker.with_conn(&db_path, "decapod", None, "aptitude.pending", |conn| {
        let mut stmt = conn
            .prepare("SELECT value FROM meta WHERE namespace = ?1 AND key LIKE 'observation:%'")?;
        let rows = stmt.query_map(params![APTITUDE_META_NS], |row| {
            let value: String = row.get(0)?;
            serde_json::from_str::<Observation>(&value).map_err(|e| {
                crate::core::db::Error::FromSqlConversionFailure(
                    0,
                    crate::core::db::types::Type::Text,
                    Box::new(e),
                )
            })
        })?;

        let mut out = Vec::new();
        for r in rows {
            let obs = r?;
            if !obs.processed {
                out.push(obs);
            }
        }
        out.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        out.truncate(limit);
        Ok(out)
    })?;

    Ok(observations)
}

pub fn mark_observation_processed(store: &Store, id: &str) -> Result<bool, error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = aptitude_db_path(&store.root);

    let updated = broker.with_conn(
        &db_path,
        "decapod",
        None,
        "aptitude.observe.process",
        |conn| {
            let key = observation_meta_key(id);
            let value: String = match conn.query_row(
                "SELECT value FROM meta WHERE namespace = ?1 AND key = ?2",
                params![APTITUDE_META_NS, key],
                |row| row.get(0),
            ) {
                Ok(v) => v,
                Err(crate::core::db::Error::QueryReturnedNoRows) => return Ok(false),
                Err(e) => return Err(e.into()),
            };
            let mut obs: Observation = serde_json::from_str(&value).map_err(|e| {
                error::DecapodError::ValidationError(format!("parse observation: {e}"))
            })?;
            if obs.processed {
                return Ok(false);
            }
            obs.processed = true;
            let new_value = serde_json::to_string(&obs).map_err(|e| {
                error::DecapodError::ValidationError(format!("serialize observation: {e}"))
            })?;
            conn.execute(
                "INSERT OR REPLACE INTO meta(namespace, key, value) VALUES(?1, ?2, ?3)",
                params![APTITUDE_META_NS, key, new_value],
            )?;
            Ok(true)
        },
    )?;

    Ok(updated)
}

// ============================================================================
// CONSOLIDATION MANAGEMENT
// ============================================================================

pub fn record_consolidation(
    _store: &Store,
    _source_type: &str,
    _source_id: &str,
    _target_type: &str,
    _target_id: &str,
    _reason: Option<&str>,
) -> Result<String, error::DecapodError> {
    // consolidations table folded away (#1131); nothing reads the audit log.
    // Keep the public API and return a fresh id without persistent storage.
    Ok(crate::core::ulid::new_ulid())
}

pub fn analyze_similarity(store: &Store) -> Result<Vec<SimilarityGroup>, error::DecapodError> {
    let preferences = list_preferences(store, None)?;
    let mut groups: HashMap<(String, String), Vec<Preference>> = HashMap::new();

    // Group by category and key prefix (first 3 chars)
    for pref in preferences {
        let key_prefix = if pref.key.len() >= 3 {
            pref.key[..3].to_string()
        } else {
            pref.key.clone()
        };
        groups
            .entry((pref.category.clone(), key_prefix))
            .or_default()
            .push(pref);
    }

    let mut similarity_groups = Vec::new();
    for ((category, key_prefix), prefs) in groups {
        if prefs.len() > 1 {
            similarity_groups.push(SimilarityGroup {
                category: category.clone(),
                key: format!("{key_prefix}*"),
                preferences: prefs,
                similarity_reason: format!(
                    "Multiple preferences with similar keys in category '{category}'"
                ),
            });
        }
    }

    Ok(similarity_groups)
}

pub fn execute_consolidation(
    store: &Store,
    group: &SimilarityGroup,
    target_id: &str,
) -> Result<bool, error::DecapodError> {
    // consolidations table folded away (#1131); retain preference-side analysis only.
    // Previously this only wrote audit rows (no preference mutation).
    let _ = (store, group, target_id);
    Ok(true)
}

// ============================================================================
// AGENT PROMPT MANAGEMENT
// ============================================================================

pub fn add_agent_prompt(
    store: &Store,
    context: &str,
    prompt_text: &str,
    priority: Option<i64>,
) -> Result<String, error::DecapodError> {
    crate::core::storage_contracts::validate_utf8_field(
        "context",
        context,
        crate::core::storage_contracts::MAX_SCOPE_BYTES,
        true,
    )?;
    crate::core::storage_contracts::validate_utf8_field(
        "prompt_text",
        prompt_text,
        crate::core::storage_contracts::MAX_DESCRIPTION_BYTES,
        true,
    )?;
    let broker = DbBroker::new(&store.root);
    let db_path = aptitude_db_path(&store.root);
    let candidate_id = crate::core::ulid::new_ulid();
    let now = now_iso();
    let priority = priority.unwrap_or(100);

    let effective_id =
        broker.with_conn(&db_path, "decapod", None, "aptitude.prompt.add", |conn| {
            let existing_id: Option<String> = conn
                .query_row(
                    "SELECT id FROM agent_prompts
                     WHERE context = ?1 AND prompt_text = ?2
                     ORDER BY created_at ASC, id ASC
                     LIMIT 1",
                    params![context, prompt_text],
                    |row| row.get(0),
                )
                .ok();
            if let Some(existing_id) = existing_id {
                conn.execute(
                    "UPDATE agent_prompts
                     SET priority = ?1, active = 1, updated_at = ?2
                     WHERE id = ?3",
                    params![priority, now, existing_id],
                )?;
                Ok(existing_id)
            } else {
                conn.execute(
                    "INSERT INTO agent_prompts(id, context, prompt_text, priority, active, usage_count, created_at)
                     VALUES(?1, ?2, ?3, ?4, 1, 0, ?5)",
                    params![candidate_id, context, prompt_text, priority, now],
                )?;
                Ok(candidate_id)
            }
        })?;

    Ok(effective_id)
}

pub fn get_prompts_for_context(
    store: &Store,
    context: &str,
    limit: Option<usize>,
) -> Result<Vec<AgentPrompt>, error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = aptitude_db_path(&store.root);
    let now = now_iso();

    let prompts = broker.with_conn(&db_path, "decapod", None, "aptitude.prompt.get", |conn| {
        let query = format!(
            "SELECT id, context, prompt_text, priority, active, usage_count, last_shown_at, created_at, updated_at
             FROM agent_prompts
             WHERE active = 1 AND (context = ?1 OR context = 'global')
             ORDER BY priority DESC, usage_count ASC
             LIMIT {}",
            limit.unwrap_or(5)
        );
        let mut stmt = conn.prepare(&query)?;
        let rows = stmt.query_map(params![context], |row| {
            Ok(AgentPrompt {
                id: row.get(0)?,
                context: row.get(1)?,
                prompt_text: row.get(2)?,
                priority: row.get(3)?,
                active: row.get::<_, i64>(4)? != 0,
                usage_count: row.get(5)?,
                last_shown_at: row.get(6)?,
                created_at: row.get(7)?,
                updated_at: row.get(8)?,
            })
        })?;

        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    })?;

    // Update usage metrics
    for prompt in &prompts {
        broker.with_conn(&db_path, "decapod", None, "aptitude.prompt.update_usage", |conn| {
            conn.execute(
                "UPDATE agent_prompts SET usage_count = usage_count + 1, last_shown_at = ?1 WHERE id = ?2",
                params![now, prompt.id],
            )?;
            Ok(())
        })?;
    }

    Ok(prompts)
}

pub fn list_agent_prompts(store: &Store) -> Result<Vec<AgentPrompt>, error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = aptitude_db_path(&store.root);

    let prompts = broker.with_conn(&db_path, "decapod", None, "aptitude.prompt.list", |conn| {
        let mut stmt = conn.prepare(
            "SELECT id, context, prompt_text, priority, active, usage_count, last_shown_at, created_at, updated_at
             FROM agent_prompts ORDER BY context, priority DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(AgentPrompt {
                id: row.get(0)?,
                context: row.get(1)?,
                prompt_text: row.get(2)?,
                priority: row.get(3)?,
                active: row.get::<_, i64>(4)? != 0,
                usage_count: row.get(5)?,
                last_shown_at: row.get(6)?,
                created_at: row.get(7)?,
                updated_at: row.get(8)?,
            })
        })?;

        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    })?;

    Ok(prompts)
}

pub fn generate_contextual_reminders(
    store: &Store,
    context: &str,
) -> Result<Vec<String>, error::DecapodError> {
    let mut reminders = Vec::new();

    // Get relevant prompts
    let prompts = get_prompts_for_context(store, context, Some(3))?;
    for prompt in prompts {
        reminders.push(prompt.prompt_text);
    }

    // Get relevant preferences
    let prefs = list_preferences(store, Some(context))?;
    for pref in prefs.iter().take(3) {
        reminders.push(format!(
            "Preference [{}.{}]: {} (confidence: {}%)",
            pref.category, pref.key, pref.value, pref.confidence
        ));
    }

    Ok(reminders)
}

// ============================================================================
// SCHEMA INFO
// ============================================================================

pub fn schema() -> serde_json::Value {
    serde_json::json!({
        "name": "aptitude",
        "aliases": ["memory"],
        "version": "0.2.0",
        "description": "User preference and behavior recall memory with pattern recognition",
        "commands": [
            { "name": "add", "description": "Add or update a preference", "parameters": ["category", "key", "value", "context", "source", "confidence"] },
            { "name": "get", "description": "Get a specific preference", "parameters": ["category", "key"] },
            { "name": "list", "description": "List all preferences", "parameters": ["category?"] },
            { "name": "delete", "description": "Delete a preference", "parameters": ["category", "key"] },
            { "name": "observe", "description": "Record an observation for pattern matching", "parameters": ["content", "category?"] },
            { "name": "pending", "description": "List pending observations", "parameters": ["limit?"] },
            { "name": "consolidate", "description": "Analyze and consolidate similar entries", "parameters": ["--dry-run", "--execute"] },
            { "name": "prompt", "description": "Get contextual prompts for agents", "parameters": ["--context", "--format"] },
            { "name": "remind", "description": "Generate contextual reminders", "parameters": ["--context"] }
        ],
        "storage": ["decapod.db"],
        "categories": [
            "git", "style", "workflow", "communication", "tooling"
        ],
        "features": [
            "access_tracking",
            "confidence_levels",
            "pattern_matching",
            "observations",
            "consolidation",
            "agent_prompts"
        ]
    })
}

// ============================================================================
// CLI TYPES AND HANDLERS
// ============================================================================

#[derive(clap::Args, Debug)]
pub struct AptitudeCli {
    #[clap(subcommand)]
    pub command: AptitudeCommand,
}

#[derive(clap::Subcommand, Debug)]
pub enum AptitudeCommand {
    /// Add or update a preference
    Add {
        /// Category (e.g., git, style, workflow)
        #[clap(long)]
        category: String,
        /// Preference key
        #[clap(long)]
        key: String,
        /// Preference value
        #[clap(long)]
        value: String,
        /// Optional context/explanation
        #[clap(long)]
        context: Option<String>,
        /// Source of the preference
        #[clap(long, default_value = "user_request")]
        source: String,
        /// Confidence level (0-100)
        #[clap(long)]
        confidence: Option<i64>,
    },
    /// Get a specific preference
    Get {
        /// Category
        #[clap(long)]
        category: String,
        /// Preference key
        #[clap(long)]
        key: String,
    },
    /// List preferences
    List {
        /// Filter by category
        #[clap(long)]
        category: Option<String>,
        /// Output format
        #[clap(long, default_value = "text")]
        format: String,
    },
    /// Delete a preference
    Delete {
        /// Category
        #[clap(long)]
        category: String,
        /// Preference key
        #[clap(long)]
        key: String,
    },
    /// Record an observation
    Observe {
        /// Observation content
        #[clap(long)]
        content: String,
        /// Optional category
        #[clap(long)]
        category: Option<String>,
    },
    /// List pending observations
    Pending {
        /// Maximum number of observations to show
        #[clap(long)]
        limit: Option<usize>,
    },
    /// Analyze and consolidate similar entries
    Consolidate {
        /// Show what would be consolidated without making changes
        #[clap(long)]
        dry_run: bool,
        /// Execute the consolidation
        #[clap(long)]
        execute: bool,
    },
    /// Get contextual prompts for agents
    Prompt {
        /// Context (e.g., git_operations, code_style)
        #[clap(long)]
        context: Option<String>,
        /// Output format (text, json)
        #[clap(long, default_value = "text")]
        format: String,
    },
    /// Generate contextual reminders
    Remind {
        /// Context for reminders
        #[clap(long)]
        context: String,
    },
}

pub fn run_aptitude_cli(store: &Store, cli: AptitudeCli) -> Result<(), error::DecapodError> {
    initialize_aptitude_db(&store.root)?;

    match cli.command {
        AptitudeCommand::Add {
            category,
            key,
            value,
            context,
            source,
            confidence,
        } => {
            let input = PreferenceInput {
                category,
                key: key.clone(),
                value: value.clone(),
                context,
                source,
                confidence,
            };
            let id = add_preference(store, input)?;
            println!("✓ Preference recorded: {key}={value} (id: {id})");
        }
        AptitudeCommand::Get { category, key } => match get_preference(store, &category, &key)? {
            Some(pref) => {
                println!("{}: {}", pref.key, pref.value);
                if let Some(ctx) = pref.context {
                    println!("  Context: {ctx}");
                }
                println!(
                    "  Source: {} | Confidence: {}%",
                    pref.source, pref.confidence
                );
                println!(
                    "  Created: {} | Accessed: {} times",
                    pref.created_at, pref.access_count
                );
                if let Some(last) = pref.last_accessed_at {
                    println!("  Last accessed: {last}");
                }
            }
            None => {
                println!("No preference found for {category}.{key}");
            }
        },
        AptitudeCommand::List { category, format } => {
            let prefs = list_preferences(store, category.as_deref())?;

            if format == "json" {
                println!("{}", serde_json::to_string_pretty(&prefs).unwrap());
            } else if prefs.is_empty() {
                println!("No preferences recorded yet.");
            } else {
                let grouped = get_preferences_by_category(store)?;
                for (cat, items) in grouped {
                    println!("\n[{cat}]");
                    for item in items {
                        println!(
                            "  {} = {} (confidence: {}%, accessed: {}x)",
                            item.key, item.value, item.confidence, item.access_count
                        );
                    }
                }
            }
        }
        AptitudeCommand::Delete { category, key } => {
            if delete_preference(store, &category, &key)? {
                println!("✓ Deleted preference {category}.{key}");
            } else {
                println!("✗ Preference {category}.{key} not found");
            }
        }
        AptitudeCommand::Observe { content, category } => {
            let id = record_observation(store, &content, category.as_deref())?;

            // Check for pattern matches
            let matches = match_patterns(store, &content)?;
            if !matches.is_empty() {
                println!("✓ Observation recorded (id: {id})");
                println!("  Pattern matches found:");
                for (pattern, captures) in matches {
                    println!("    - {}: {:?}", pattern.name, captures);
                    if let (Some(pref_cat), Some(pref_key)) =
                        (&pattern.preference_category, &pattern.preference_key)
                    {
                        println!("      → Suggested preference: {pref_cat}.{pref_key}");
                    }
                }
            } else {
                println!("✓ Observation recorded (id: {id})");
            }
        }
        AptitudeCommand::Pending { limit } => {
            let observations = list_pending_observations(store, limit)?;
            if observations.is_empty() {
                println!("No pending observations.");
            } else {
                println!("Pending observations:");
                for obs in observations {
                    println!("  [{}] {}", &obs.id[..8], obs.content);
                    if let Some(cat) = obs.category {
                        println!("      Category: {cat}");
                    }
                    if let Some(pattern_id) = obs.matched_pattern_id {
                        println!("      Matched pattern: {}", &pattern_id[..8]);
                    }
                }
            }
        }
        AptitudeCommand::Consolidate { dry_run, execute } => {
            let groups = analyze_similarity(store)?;

            if groups.is_empty() {
                println!("No similar preferences found for consolidation.");
            } else {
                println!("Found {} groups of similar preferences:", groups.len());
                for (i, group) in groups.iter().enumerate() {
                    println!(
                        "\n  Group {}: {} ({})",
                        i + 1,
                        group.key,
                        group.similarity_reason
                    );
                    for pref in &group.preferences {
                        println!(
                            "    - {}.{} = {} (confidence: {}%, accessed: {}x)",
                            pref.category, pref.key, pref.value, pref.confidence, pref.access_count
                        );
                    }
                }

                if execute && !dry_run {
                    for group in groups {
                        // Use the most accessed preference as target
                        if let Some(target) =
                            group.preferences.iter().max_by_key(|p| p.access_count)
                        {
                            execute_consolidation(store, &group, &target.id)?;
                            println!("\n  Consolidated into: {}.{}", target.category, target.key);
                        }
                    }
                    println!("\n✓ Consolidation complete.");
                } else if dry_run {
                    println!("\n(Dry run - no changes made)");
                } else {
                    println!("\nUse --execute to perform consolidation.");
                }
            }
        }
        AptitudeCommand::Prompt { context, format } => {
            let ctx = context.as_deref().unwrap_or("global");
            let prompts = get_prompts_for_context(store, ctx, None)?;

            if format == "json" {
                println!("{}", serde_json::to_string_pretty(&prompts).unwrap());
            } else {
                println!("Prompts for context '{ctx}':");
                for prompt in prompts {
                    println!(
                        "\n  [{}] (priority: {}, used: {}x)",
                        prompt.context, prompt.priority, prompt.usage_count
                    );
                    println!("  {}", prompt.prompt_text);
                }
            }
        }
        AptitudeCommand::Remind { context } => {
            let reminders = generate_contextual_reminders(store, &context)?;

            if reminders.is_empty() {
                println!("No reminders for context '{context}'.");
            } else {
                println!("Contextual reminders for '{context}':");
                for (i, reminder) in reminders.iter().enumerate() {
                    println!("\n  {}. {}", i + 1, reminder);
                }
            }
        }
    }

    Ok(())
}

// ============================================================================
// CORRECTION-DERIVED TEAM CONVENTIONS & HOST-PARITY GUIDANCE (#2045)
// ============================================================================

const CORRECTION_CONVENTION_KEY_PREFIX: &str = "correction_convention:";

/// Authority tier separating taste/preferences from governed team conventions (#2045).
///
/// Ordered from highest to lowest authority for deterministic ranking.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum CorrectionAuthorityTier {
    /// Highest tier: explicitly authorized AND enforceable (may bind a verifier/hook/criterion).
    EnforceablePolicy,
    /// Explicitly approved team/org convention; discoverable across hosts and fresh sessions.
    AuthorizedConvention,
    /// Recorded candidate from a rejection/correction; NOT an authorized rule.
    CandidateLesson,
    /// Task/project-specific preference; NEVER automatically generalized across tasks or repos.
    OneOffTaskPreference,
}

/// Lifecycle state of a recorded correction/convention.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum CorrectionLifecycleState {
    Active,
    Superseded {
        superseded_by_id: String,
        reason: String,
    },
    Revoked {
        revoked_by: String,
        reason: String,
    },
}

/// Audit entry recording disputes, overrides, or outcome feedback on a convention.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CorrectionDisputeEntry {
    pub actor: String,
    pub kind: String,
    pub note: String,
    pub recorded_at: String,
}

/// Governed correction-derived team convention stored in aptitude's shared `meta` table (#2045).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CorrectionConventionRecord {
    pub id: String,
    /// Specific property or behavior that was rejected.
    pub rejected_property: String,
    /// Proposed or approved reusable correction/guidance.
    pub proposed_correction: String,
    /// Stated rationale for why the rejected property failed expectations.
    pub stated_reason: String,
    pub authority_tier: CorrectionAuthorityTier,
    pub lifecycle: CorrectionLifecycleState,
    /// Optional organization boundary for explicit cross-repo inheritance (no implicit cross-org sharing).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<String>,
    /// Canonical repository scope where the correction originated or applies.
    pub repo_id: String,
    /// Optional repository-relative path prefixes limiting applicability.
    #[serde(default)]
    pub path_prefixes: Vec<String>,
    /// Optional task/domain tags limiting applicability.
    #[serde(default)]
    pub task_tags: Vec<String>,
    /// Task identifier (required for `OneOffTaskPreference`; preserved for provenance otherwise).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    /// Whether an explicitly authorized convention may be inherited by eligible repos in the same org.
    pub cross_repo_inheritable: bool,
    /// Authenticated provenance of the actor who recorded the correction.
    pub recorded_by: String,
    /// Origin agent host (e.g. "claude-code", "codex", "antigravity"); metadata only, never gates visibility.
    pub origin_host: String,
    /// Primary-source paths/commits/revisions cited when recording this correction.
    #[serde(default)]
    pub cited_sources: Vec<String>,
    /// Prior record superseded by this correction, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes_id: Option<String>,
    /// Existing objectively testable hook/test/criterion bound to an authorized/enforceable rule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verifier_ref: Option<String>,
    /// Separate approval receipt identifier required for `AuthorizedConvention` / `EnforceablePolicy`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_receipt_id: Option<String>,
    /// Authorized approver actor (distinct from ordinary agent endorsement).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approver_actor: Option<String>,
    /// Telemetry count of agent agreements; NEVER promotes authority tier.
    pub agent_endorsement_count: u32,
    /// Measured recurring defect avoidances linked to this rule.
    pub avoided_recurrence_count: u32,
    /// Measured false-applicability outcomes retained to prevent self-reinforcing bad guidance.
    pub false_applicability_count: u32,
    #[serde(default)]
    pub dispute_history: Vec<CorrectionDisputeEntry>,
    pub created_at: String,
    pub updated_at: String,
}

/// Input payload for recording a rejection-derived correction or preference (#2045).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CorrectionConventionInput {
    pub rejected_property: String,
    pub proposed_correction: String,
    pub stated_reason: String,
    pub authority_tier: CorrectionAuthorityTier,
    pub org_id: Option<String>,
    pub repo_id: String,
    pub path_prefixes: Vec<String>,
    pub task_tags: Vec<String>,
    pub task_id: Option<String>,
    pub cross_repo_inheritable: bool,
    pub recorded_by: String,
    pub origin_host: String,
    pub cited_sources: Vec<String>,
    pub supersedes_id: Option<String>,
    pub verifier_ref: Option<String>,
    pub approval_receipt_id: Option<String>,
    pub approver_actor: Option<String>,
}

/// Deterministic host-parity query for task-relevant guidance (#2045).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskConventionQuery {
    /// Requesting host name (e.g. "claude-code", "codex"); recorded in telemetry only, NEVER alters results.
    pub host_name: String,
    pub org_id: Option<String>,
    pub repo_id: String,
    pub task_id: Option<String>,
    pub target_paths: Vec<String>,
    pub task_tags: Vec<String>,
    /// Include `CandidateLesson` records explicitly labeled as non-authoritative candidates.
    pub include_candidates: bool,
    /// Maximum non-mandatory items returned (`EnforceablePolicy` items are never silently omitted).
    pub budget_limit: usize,
}

/// One resolved guidance item carrying explicit authority, provenance, and non-permission invariant.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ResolvedConventionItem {
    pub id: String,
    pub authority_tier: CorrectionAuthorityTier,
    pub inherited_from_org: bool,
    pub rejected_property: String,
    pub proposed_correction: String,
    pub stated_reason: String,
    pub recorded_by: String,
    pub origin_host: String,
    pub approval_receipt_id: Option<String>,
    pub verifier_ref: Option<String>,
    pub cited_sources: Vec<String>,
    pub avoided_recurrence_count: u32,
    pub false_applicability_count: u32,
    /// Always `false`: guidance retrieval NEVER grants execution or policy-mutation permission.
    pub grants_execution_permission: bool,
}

/// Explicit conflict disclosure when two active conventions give contradictory instructions for the same property.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConventionConflict {
    pub rejected_property: String,
    pub conflicting_ids: Vec<String>,
    pub resolution_required_reason: String,
}

/// Host-parity task convention resolution output (#2045).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TaskConventionResolution {
    pub host_parity_invariant: bool,
    pub grants_execution_permission: bool,
    pub repo_id: String,
    pub items: Vec<ResolvedConventionItem>,
    pub omitted_due_to_budget: usize,
    /// True if mandatory `EnforceablePolicy` items exceeded `budget_limit` (never silently omitted).
    pub mandatory_overflow: bool,
    pub conflict_resolution_required: bool,
    pub conflicts: Vec<ConventionConflict>,
}

fn correction_meta_key(id: &str) -> String {
    format!("{CORRECTION_CONVENTION_KEY_PREFIX}{id}")
}

fn normalize_non_empty_list(items: &[String]) -> Vec<String> {
    let mut out: Vec<String> = items
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    out.sort();
    out.dedup();
    out
}

fn load_all_correction_records(
    store: &Store,
) -> Result<Vec<CorrectionConventionRecord>, error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = aptitude_db_path(&store.root);
    let like_pat = format!("{CORRECTION_CONVENTION_KEY_PREFIX}%");

    broker.with_conn(
        &db_path,
        "decapod",
        None,
        "aptitude.correction.list",
        |conn| {
            let mut stmt = conn.prepare(
                "SELECT value FROM meta WHERE namespace = ?1 AND key LIKE ?2 ORDER BY key ASC",
            )?;
            let rows = stmt.query_map(params![APTITUDE_META_NS, like_pat], |row| {
                let raw: String = row.get(0)?;
                serde_json::from_str::<CorrectionConventionRecord>(&raw).map_err(|e| {
                    crate::core::db::Error::FromSqlConversionFailure(
                        0,
                        crate::core::db::types::Type::Text,
                        Box::new(e),
                    )
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        },
    )
}

fn save_correction_record(
    store: &Store,
    record: &CorrectionConventionRecord,
    op_name: &str,
) -> Result<(), error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = aptitude_db_path(&store.root);
    let key = correction_meta_key(&record.id);
    let encoded = serde_json::to_string(record).map_err(|e| {
        error::DecapodError::ValidationError(format!("serialize correction convention: {e}"))
    })?;

    broker.with_conn(&db_path, "decapod", None, op_name, |conn| {
        conn.execute(
            "INSERT OR REPLACE INTO meta(namespace, key, value) VALUES(?1, ?2, ?3)",
            params![APTITUDE_META_NS, key, encoded],
        )?;
        Ok(())
    })
}

/// Record a rejection-derived correction with explicit authority tier and provenance (#2045).
pub fn record_correction_convention(
    store: &Store,
    input: CorrectionConventionInput,
) -> Result<CorrectionConventionRecord, error::DecapodError> {
    let rejected_property = input.rejected_property.trim().to_string();
    let proposed_correction = input.proposed_correction.trim().to_string();
    let stated_reason = input.stated_reason.trim().to_string();
    let repo_id = input.repo_id.trim().to_string();
    let recorded_by = input.recorded_by.trim().to_string();
    let origin_host = input.origin_host.trim().to_string();

    if rejected_property.is_empty()
        || proposed_correction.is_empty()
        || stated_reason.is_empty()
        || repo_id.is_empty()
        || recorded_by.is_empty()
    {
        return Err(error::DecapodError::ValidationError(
            "Correction convention requires non-empty rejected_property, proposed_correction, stated_reason, repo_id, and recorded_by."
                .into(),
        ));
    }

    // Fail-closed authority checks:
    // - One-off preferences stay bound to a specific task and can never inherit across repos.
    // - AuthorizedConvention / EnforceablePolicy require explicit approval receipt + approver.
    if input.authority_tier == CorrectionAuthorityTier::OneOffTaskPreference {
        if input
            .task_id
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
        {
            return Err(error::DecapodError::ValidationError(
                "OneOffTaskPreference must be scoped to a concrete task_id so taste cannot generalize automatically."
                    .into(),
            ));
        }
        if input.cross_repo_inheritable {
            return Err(error::DecapodError::ValidationError(
                "OneOffTaskPreference cannot be marked cross_repo_inheritable.".into(),
            ));
        }
    }

    if matches!(
        input.authority_tier,
        CorrectionAuthorityTier::AuthorizedConvention | CorrectionAuthorityTier::EnforceablePolicy
    ) {
        let has_receipt = input
            .approval_receipt_id
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        let has_approver = input
            .approver_actor
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        if !has_receipt || !has_approver {
            return Err(error::DecapodError::ValidationError(
                "AuthorizedConvention and EnforceablePolicy require an explicit approval_receipt_id and approver_actor."
                    .into(),
            ));
        }
    }

    if input.cross_repo_inheritable
        && input
            .org_id
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
    {
        return Err(error::DecapodError::ValidationError(
            "cross_repo_inheritable conventions require an explicit org_id (no implicit cross-organization sharing)."
                .into(),
        ));
    }

    let now = now_iso();
    let id = format!(
        "corr_{}",
        crate::core::ulid::new_ulid().to_ascii_lowercase()
    );

    // If superseding a prior record, preserve it historically as `Superseded`.
    if let Some(prev_id) = input
        .supersedes_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && let Some(mut prev) = get_correction_convention(store, prev_id)?
    {
        prev.lifecycle = CorrectionLifecycleState::Superseded {
            superseded_by_id: id.clone(),
            reason: format!("Superseded by {id}: {stated_reason}"),
        };
        prev.updated_at = now.clone();
        save_correction_record(store, &prev, "aptitude.correction.supersede")?;
    }

    let record = CorrectionConventionRecord {
        id,
        rejected_property,
        proposed_correction,
        stated_reason,
        authority_tier: input.authority_tier,
        lifecycle: CorrectionLifecycleState::Active,
        org_id: input
            .org_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        repo_id,
        path_prefixes: normalize_non_empty_list(&input.path_prefixes),
        task_tags: normalize_non_empty_list(&input.task_tags),
        task_id: input
            .task_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        cross_repo_inheritable: input.cross_repo_inheritable,
        recorded_by,
        origin_host: if origin_host.is_empty() {
            "unknown-host".to_string()
        } else {
            origin_host
        },
        cited_sources: normalize_non_empty_list(&input.cited_sources),
        supersedes_id: input
            .supersedes_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        verifier_ref: input
            .verifier_ref
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        approval_receipt_id: input
            .approval_receipt_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        approver_actor: input
            .approver_actor
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        agent_endorsement_count: 0,
        avoided_recurrence_count: 0,
        false_applicability_count: 0,
        dispute_history: Vec::new(),
        created_at: now.clone(),
        updated_at: now,
    };

    save_correction_record(store, &record, "aptitude.correction.add")?;
    Ok(record)
}

/// Fetch a single correction/convention record by ID (including superseded/revoked history).
pub fn get_correction_convention(
    store: &Store,
    id: &str,
) -> Result<Option<CorrectionConventionRecord>, error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = aptitude_db_path(&store.root);
    let key = correction_meta_key(id);

    broker.with_conn(
        &db_path,
        "decapod",
        None,
        "aptitude.correction.get",
        |conn| {
            let mut stmt =
                conn.prepare("SELECT value FROM meta WHERE namespace = ?1 AND key = ?2")?;
            let res = stmt.query_row(params![APTITUDE_META_NS, key], |row| {
                row.get::<_, String>(0)
            });
            match res {
                Ok(raw) => serde_json::from_str::<CorrectionConventionRecord>(&raw)
                    .map(Some)
                    .map_err(|e| {
                        error::DecapodError::ValidationError(format!(
                            "deserialize correction convention: {e}"
                        ))
                    }),
                Err(crate::core::db::Error::QueryReturnedNoRows) => Ok(None),
                Err(e) => Err(error::DecapodError::StorageError(e)),
            }
        },
    )
}

/// Record agent agreement telemetry on a correction candidate.
///
/// Invariant (#2045): Repeated agent agreement NEVER promotes `authority_tier`.
pub fn record_agent_agreement(
    store: &Store,
    id: &str,
    agent_actor: &str,
) -> Result<CorrectionConventionRecord, error::DecapodError> {
    let mut record = get_correction_convention(store, id)?.ok_or_else(|| {
        error::DecapodError::ValidationError(format!("Correction convention '{id}' not found."))
    })?;
    record.agent_endorsement_count = record.agent_endorsement_count.saturating_add(1);
    record.dispute_history.push(CorrectionDisputeEntry {
        actor: agent_actor.trim().to_string(),
        kind: "agent_agreement_non_authoritative".to_string(),
        note: "Recorded agent endorsement telemetry only; authority tier unchanged.".to_string(),
        recorded_at: now_iso(),
    });
    record.updated_at = now_iso();
    save_correction_record(store, &record, "aptitude.correction.endorse")?;
    Ok(record)
}

/// Explicitly promote a correction's authority tier with fail-closed authorization checks (#2045).
///
/// Rejects:
/// - Promotion to `AuthorizedConvention` or `EnforceablePolicy` by unauthorized/agent callers.
/// - Missing `approval_receipt_id`.
/// - Agent attempts to mutate an already-bound `verifier_ref` (#2043 invariant).
pub fn promote_correction_authority(
    store: &Store,
    id: &str,
    target_tier: CorrectionAuthorityTier,
    actor: &str,
    is_authorized_human_or_policy: bool,
    approval_receipt_id: Option<&str>,
    verifier_ref: Option<&str>,
) -> Result<CorrectionConventionRecord, error::DecapodError> {
    let mut record = get_correction_convention(store, id)?.ok_or_else(|| {
        error::DecapodError::ValidationError(format!("Correction convention '{id}' not found."))
    })?;

    if !matches!(record.lifecycle, CorrectionLifecycleState::Active) {
        return Err(error::DecapodError::ValidationError(format!(
            "Cannot promote non-active correction '{id}'."
        )));
    }

    if matches!(
        target_tier,
        CorrectionAuthorityTier::AuthorizedConvention | CorrectionAuthorityTier::EnforceablePolicy
    ) {
        if !is_authorized_human_or_policy {
            return Err(error::DecapodError::ValidationError(
                "Unauthorized authority promotion denied: agents and repeated endorsements cannot promote candidates to authorized conventions or enforceable policy."
                    .into(),
            ));
        }
        let receipt = approval_receipt_id.map(str::trim).unwrap_or("");
        if receipt.is_empty() {
            return Err(error::DecapodError::ValidationError(
                "Authority promotion requires a non-empty approval_receipt_id.".into(),
            ));
        }
        record.approval_receipt_id = Some(receipt.to_string());
        record.approver_actor = Some(actor.trim().to_string());
    }

    if let Some(new_verifier) = verifier_ref.map(str::trim).filter(|s| !s.is_empty()) {
        if !is_authorized_human_or_policy {
            return Err(error::DecapodError::ValidationError(
                "Agents must not bind or modify a governing verifier_ref (#2043/#2045).".into(),
            ));
        }
        record.verifier_ref = Some(new_verifier.to_string());
    }

    record.authority_tier = target_tier;
    record.dispute_history.push(CorrectionDisputeEntry {
        actor: actor.trim().to_string(),
        kind: "authority_promotion".to_string(),
        note: format!("Promoted to {target_tier:?}."),
        recorded_at: now_iso(),
    });
    record.updated_at = now_iso();
    save_correction_record(store, &record, "aptitude.correction.promote")?;
    Ok(record)
}

/// Revoke a correction/convention while preserving its full historical audit record.
pub fn revoke_correction_convention(
    store: &Store,
    id: &str,
    actor: &str,
    reason: &str,
) -> Result<CorrectionConventionRecord, error::DecapodError> {
    let mut record = get_correction_convention(store, id)?.ok_or_else(|| {
        error::DecapodError::ValidationError(format!("Correction convention '{id}' not found."))
    })?;
    let now = now_iso();
    record.lifecycle = CorrectionLifecycleState::Revoked {
        revoked_by: actor.trim().to_string(),
        reason: reason.trim().to_string(),
    };
    record.dispute_history.push(CorrectionDisputeEntry {
        actor: actor.trim().to_string(),
        kind: "revocation".to_string(),
        note: reason.trim().to_string(),
        recorded_at: now.clone(),
    });
    record.updated_at = now;
    save_correction_record(store, &record, "aptitude.correction.revoke")?;
    Ok(record)
}

/// Retain positive and negative operational outcomes (defect avoidance vs false applicability).
pub fn record_correction_outcome(
    store: &Store,
    id: &str,
    avoided_recurrence: bool,
    false_applicability: bool,
    actor: &str,
    note: Option<&str>,
) -> Result<CorrectionConventionRecord, error::DecapodError> {
    let mut record = get_correction_convention(store, id)?.ok_or_else(|| {
        error::DecapodError::ValidationError(format!("Correction convention '{id}' not found."))
    })?;
    if avoided_recurrence {
        record.avoided_recurrence_count = record.avoided_recurrence_count.saturating_add(1);
    }
    if false_applicability {
        record.false_applicability_count = record.false_applicability_count.saturating_add(1);
    }
    record.dispute_history.push(CorrectionDisputeEntry {
        actor: actor.trim().to_string(),
        kind: if false_applicability {
            "false_applicability".to_string()
        } else {
            "recurrence_avoided".to_string()
        },
        note: note
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Outcome recorded.")
            .to_string(),
        recorded_at: now_iso(),
    });
    record.updated_at = now_iso();
    save_correction_record(store, &record, "aptitude.correction.outcome")?;
    Ok(record)
}

fn normalize_convention_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.bytes().any(|b| {
            b == 0 || b < 0x20 || b == 0x7f || matches!(b, b'*' | b'?' | b'[' | b']' | b'{' | b'}')
        })
    {
        return None;
    }
    let replaced = trimmed.replace('\\', "/");
    if replaced.starts_with('/')
        || (replaced.len() >= 2
            && replaced.as_bytes()[0].is_ascii_alphabetic()
            && replaced.as_bytes()[1] == b':')
    {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for seg in replaced.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            parts.pop()?;
            continue;
        }
        parts.push(seg);
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn scope_matches(record: &CorrectionConventionRecord, query: &TaskConventionQuery) -> bool {
    // 1. One-off task preference applies ONLY to its exact task_id in its own repo.
    if record.authority_tier == CorrectionAuthorityTier::OneOffTaskPreference {
        return record.repo_id == query.repo_id
            && query.task_id.is_some()
            && record.task_id == query.task_id;
    }

    // 2. Repository / org boundary:
    //    - Same repo matches directly.
    //    - Cross-repo inheritance requires: cross_repo_inheritable && Authorized/Enforceable && same org_id.
    let repo_or_org_ok = if record.repo_id == query.repo_id {
        true
    } else {
        record.cross_repo_inheritable
            && matches!(
                record.authority_tier,
                CorrectionAuthorityTier::AuthorizedConvention
                    | CorrectionAuthorityTier::EnforceablePolicy
            )
            && record.org_id.is_some()
            && record.org_id == query.org_id
    };
    if !repo_or_org_ok {
        return false;
    }

    // 3. Path-prefix scope (normalized and strictly `/` path-boundary matched).
    if !record.path_prefixes.is_empty() {
        let path_hit = query.target_paths.iter().any(|tp| {
            let Some(norm) = normalize_convention_path(tp) else {
                return false;
            };
            record.path_prefixes.iter().any(|prefix| {
                let Some(norm_prefix) = normalize_convention_path(prefix) else {
                    return false;
                };
                norm == norm_prefix || norm.starts_with(&format!("{norm_prefix}/"))
            })
        });
        if !path_hit {
            return false;
        }
    }

    // 4. Task-tag scope (if declared, at least one query tag must match).
    if !record.task_tags.is_empty() {
        let tag_hit = query.task_tags.iter().any(|t| {
            record
                .task_tags
                .iter()
                .any(|rt| rt.eq_ignore_ascii_case(t.trim()))
        });
        if !tag_hit {
            return false;
        }
    }

    true
}

/// Resolve deterministic, host-parity task guidance with authority ranking,
/// cross-repo org inheritance, repo-local override/revocation precedence, and conflict surfacing (#2045).
pub fn resolve_task_conventions_for_host(
    store: &Store,
    query: &TaskConventionQuery,
) -> Result<TaskConventionResolution, error::DecapodError> {
    // Intentionally never branch on `query.host_name`: host parity guarantees Claude Code,
    // Codex, and other supported hosts observe identical governed guidance for the same repo/task.
    let _host_audit_label = query.host_name.trim();

    let all_records = load_all_correction_records(store)?;

    // Track repo-local active/revoked properties so repo-local revocations or overrides
    // explicitly suppress inherited org-wide conventions on the same rejected_property.
    let repo_local_overridden_props: std::collections::BTreeSet<String> = all_records
        .iter()
        .filter(|r| r.repo_id == query.repo_id)
        .filter(|r| {
            matches!(r.lifecycle, CorrectionLifecycleState::Revoked { .. })
                || (matches!(r.lifecycle, CorrectionLifecycleState::Active)
                    && matches!(
                        r.authority_tier,
                        CorrectionAuthorityTier::AuthorizedConvention
                            | CorrectionAuthorityTier::EnforceablePolicy
                    ))
        })
        .map(|r| r.rejected_property.to_ascii_lowercase())
        .collect();

    let mut matched: Vec<&CorrectionConventionRecord> = all_records
        .iter()
        .filter(|r| matches!(r.lifecycle, CorrectionLifecycleState::Active))
        .filter(|r| {
            query.include_candidates || r.authority_tier != CorrectionAuthorityTier::CandidateLesson
        })
        .filter(|r| scope_matches(r, query))
        .filter(|r| {
            // Repo-local override or revocation takes precedence over inherited org conventions.
            if r.repo_id != query.repo_id
                && repo_local_overridden_props.contains(&r.rejected_property.to_ascii_lowercase())
            {
                return false;
            }
            true
        })
        .collect();

    // Deterministic ranking:
    // 1. Authority tier (EnforceablePolicy -> AuthorizedConvention -> CandidateLesson -> OneOffTaskPreference)
    // 2. Repo-local before org-inherited
    // 3. Higher net effectiveness (avoided_recurrence_count - false_applicability_count)
    // 4. Stable ID tiebreaker
    matched.sort_by(|a, b| {
        a.authority_tier
            .cmp(&b.authority_tier)
            .then_with(|| {
                let a_local = a.repo_id != query.repo_id;
                let b_local = b.repo_id != query.repo_id;
                a_local.cmp(&b_local)
            })
            .then_with(|| {
                let a_score =
                    a.avoided_recurrence_count as i64 - a.false_applicability_count as i64;
                let b_score =
                    b.avoided_recurrence_count as i64 - b.false_applicability_count as i64;
                b_score.cmp(&a_score)
            })
            .then_with(|| a.id.cmp(&b.id))
    });

    // Detect contradictory active guidance on the same rejected_property.
    let mut by_prop: std::collections::BTreeMap<String, Vec<&CorrectionConventionRecord>> =
        std::collections::BTreeMap::new();
    for rec in &matched {
        by_prop
            .entry(rec.rejected_property.to_ascii_lowercase())
            .or_default()
            .push(*rec);
    }
    let mut conflicts = Vec::new();
    for group in by_prop.values() {
        if group.len() > 1 {
            let distinct_instructions: std::collections::BTreeSet<String> = group
                .iter()
                .map(|r| r.proposed_correction.trim().to_ascii_lowercase())
                .collect();
            if distinct_instructions.len() > 1 {
                conflicts.push(ConventionConflict {
                    rejected_property: group[0].rejected_property.clone(),
                    conflicting_ids: group.iter().map(|r| r.id.clone()).collect(),
                    resolution_required_reason:
                        "Multiple active conventions specify contradictory corrections for the same property; explicit authorized supersession or revocation is required."
                            .to_string(),
                });
            }
        }
    }

    // Strict context budget that NEVER silently omits mandatory `EnforceablePolicy` items.
    let budget = query.budget_limit.max(1);
    let mut selected = Vec::new();
    let mut omitted_due_to_budget = 0usize;
    let mut mandatory_overflow = false;

    for rec in matched {
        let is_mandatory = rec.authority_tier == CorrectionAuthorityTier::EnforceablePolicy;
        if selected.len() < budget || is_mandatory {
            if selected.len() >= budget && is_mandatory {
                mandatory_overflow = true;
            }
            selected.push(ResolvedConventionItem {
                id: rec.id.clone(),
                authority_tier: rec.authority_tier,
                inherited_from_org: rec.repo_id != query.repo_id,
                rejected_property: rec.rejected_property.clone(),
                proposed_correction: rec.proposed_correction.clone(),
                stated_reason: rec.stated_reason.clone(),
                recorded_by: rec.recorded_by.clone(),
                origin_host: rec.origin_host.clone(),
                approval_receipt_id: rec.approval_receipt_id.clone(),
                verifier_ref: rec.verifier_ref.clone(),
                cited_sources: rec.cited_sources.clone(),
                avoided_recurrence_count: rec.avoided_recurrence_count,
                false_applicability_count: rec.false_applicability_count,
                grants_execution_permission: false,
            });
        } else {
            omitted_due_to_budget += 1;
        }
    }

    Ok(TaskConventionResolution {
        host_parity_invariant: true,
        grants_execution_permission: false,
        repo_id: query.repo_id.clone(),
        items: selected,
        omitted_due_to_budget,
        mandatory_overflow,
        conflict_resolution_required: !conflicts.is_empty(),
        conflicts,
    })
}

#[cfg(test)]
mod correction_convention_tests {
    use super::*;
    use crate::core::store::StoreKind;

    fn test_store() -> (tempfile::TempDir, Store) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path().to_path_buf();
        initialize_aptitude_db(&root).expect("init aptitude db");
        (
            tmp,
            Store {
                kind: StoreKind::Repo,
                root,
            },
        )
    }

    #[test]
    fn cold_session_second_host_parity_and_non_promotion_of_agent_agreement_2045() {
        let (_tmp, store) = test_store();

        // 1. Record a candidate correction from a Claude Code rejection.
        let cand = record_correction_convention(
            &store,
            CorrectionConventionInput {
                rejected_property: "unbounded_sql_query".into(),
                proposed_correction: "Always bind LIMIT on read-only projection queries".into(),
                stated_reason: "Unbounded scans caused timeout regressions".into(),
                authority_tier: CorrectionAuthorityTier::CandidateLesson,
                org_id: Some("org-decapod".into()),
                repo_id: "repo-decapod".into(),
                path_prefixes: vec!["src/decapod/core".into()],
                task_tags: vec!["observability".into()],
                task_id: Some("task-1".into()),
                cross_repo_inheritable: false,
                recorded_by: "eng-alice".into(),
                origin_host: "claude-code".into(),
                cited_sources: vec!["src/decapod/core/observability_projections".into()],
                supersedes_id: None,
                verifier_ref: None,
                approval_receipt_id: None,
                approver_actor: None,
            },
        )
        .expect("record candidate");

        // 2. Repeated agent agreement MUST NOT promote the candidate!
        for i in 0..5 {
            let after = record_agent_agreement(&store, &cand.id, &format!("agent-{i}"))
                .expect("record endorsement");
            assert_eq!(
                after.authority_tier,
                CorrectionAuthorityTier::CandidateLesson
            );
            assert_eq!(after.agent_endorsement_count, i + 1);
        }

        // Unauthorized agent promotion fails closed.
        assert!(
            promote_correction_authority(
                &store,
                &cand.id,
                CorrectionAuthorityTier::AuthorizedConvention,
                "agent-0",
                false,
                Some("fake-receipt"),
                Some("tests/observability_projections.rs"),
            )
            .is_err()
        );

        // Authorized human/policy promotion binds approval receipt + existing verifier ref.
        let promoted = promote_correction_authority(
            &store,
            &cand.id,
            CorrectionAuthorityTier::EnforceablePolicy,
            "eng-alice",
            true,
            Some("receipt-2045-01"),
            Some("tests/observability_projections.rs"),
        )
        .expect("authorized promotion");
        assert_eq!(
            promoted.authority_tier,
            CorrectionAuthorityTier::EnforceablePolicy
        );
        assert_eq!(
            promoted.verifier_ref.as_deref(),
            Some("tests/observability_projections.rs")
        );

        // Agent cannot alter the bound verifier_ref (#2043).
        assert!(
            promote_correction_authority(
                &store,
                &cand.id,
                CorrectionAuthorityTier::EnforceablePolicy,
                "agent-rogue",
                false,
                Some("receipt-2045-01"),
                Some("noop_verifier"),
            )
            .is_err()
        );

        // Cold-session second host ("codex") gets exact parity with "claude-code".
        let q_claude = TaskConventionQuery {
            host_name: "claude-code".into(),
            org_id: Some("org-decapod".into()),
            repo_id: "repo-decapod".into(),
            task_id: Some("task-later".into()),
            target_paths: vec!["src/decapod/core/observability_projections/snapshot.rs".into()],
            task_tags: vec!["observability".into()],
            include_candidates: false,
            budget_limit: 4,
        };
        let mut q_codex = q_claude.clone();
        q_codex.host_name = "codex".into();

        let res_claude =
            resolve_task_conventions_for_host(&store, &q_claude).expect("claude resolve");
        let res_codex = resolve_task_conventions_for_host(&store, &q_codex).expect("codex resolve");
        assert_eq!(res_claude, res_codex);
        assert_eq!(res_codex.items.len(), 1);
        assert!(!res_codex.grants_execution_permission);
        assert!(!res_codex.items[0].grants_execution_permission);

        // Unrelated task path/tag is completely unaffected.
        let q_unrelated = TaskConventionQuery {
            host_name: "codex".into(),
            org_id: Some("org-decapod".into()),
            repo_id: "repo-decapod".into(),
            task_id: Some("task-unrelated".into()),
            target_paths: vec!["docs/book/README.md".into()],
            task_tags: vec!["docs".into()],
            include_candidates: true,
            budget_limit: 4,
        };
        let res_unrelated =
            resolve_task_conventions_for_host(&store, &q_unrelated).expect("unrelated resolve");
        assert!(res_unrelated.items.is_empty());
    }

    #[test]
    fn supersession_one_off_isolation_cross_repo_org_and_conflict_resolution_2045() {
        let (_tmp, store) = test_store();

        // One-off task preference stays isolated to its task.
        let _one_off = record_correction_convention(
            &store,
            CorrectionConventionInput {
                rejected_property: "verbose_log_level".into(),
                proposed_correction: "Use trace logs for this debugging task only".into(),
                stated_reason: "Local debugging preference".into(),
                authority_tier: CorrectionAuthorityTier::OneOffTaskPreference,
                org_id: Some("org-decapod".into()),
                repo_id: "repo-a".into(),
                path_prefixes: vec![],
                task_tags: vec![],
                task_id: Some("task-only-a".into()),
                cross_repo_inheritable: false,
                recorded_by: "eng-bob".into(),
                origin_host: "claude-code".into(),
                cited_sources: vec![],
                supersedes_id: None,
                verifier_ref: None,
                approval_receipt_id: None,
                approver_actor: None,
            },
        )
        .expect("record one-off");

        let other_task = resolve_task_conventions_for_host(
            &store,
            &TaskConventionQuery {
                host_name: "codex".into(),
                org_id: Some("org-decapod".into()),
                repo_id: "repo-a".into(),
                task_id: Some("task-other".into()),
                target_paths: vec![],
                task_tags: vec![],
                include_candidates: true,
                budget_limit: 8,
            },
        )
        .expect("resolve other task");
        assert!(other_task.items.is_empty());

        // Authorized org convention inherited by same-org repo-b, NOT by other-org repo-c.
        let org_rule = record_correction_convention(
            &store,
            CorrectionConventionInput {
                rejected_property: "force_push".into(),
                proposed_correction: "Never force-push shared release branches".into(),
                stated_reason: "Protects audit history".into(),
                authority_tier: CorrectionAuthorityTier::AuthorizedConvention,
                org_id: Some("org-decapod".into()),
                repo_id: "repo-a".into(),
                path_prefixes: vec![],
                task_tags: vec!["release".into()],
                task_id: None,
                cross_repo_inheritable: true,
                recorded_by: "eng-alice".into(),
                origin_host: "claude-code".into(),
                cited_sources: vec!["AGENTS.md".into()],
                supersedes_id: None,
                verifier_ref: None,
                approval_receipt_id: Some("receipt-org-1".into()),
                approver_actor: Some("eng-alice".into()),
            },
        )
        .expect("record org rule");

        let same_org = resolve_task_conventions_for_host(
            &store,
            &TaskConventionQuery {
                host_name: "codex".into(),
                org_id: Some("org-decapod".into()),
                repo_id: "repo-b".into(),
                task_id: None,
                target_paths: vec![],
                task_tags: vec!["release".into()],
                include_candidates: false,
                budget_limit: 4,
            },
        )
        .expect("same org");
        assert_eq!(same_org.items.len(), 1);
        assert!(same_org.items[0].inherited_from_org);

        let cross_org = resolve_task_conventions_for_host(
            &store,
            &TaskConventionQuery {
                host_name: "codex".into(),
                org_id: Some("org-external".into()),
                repo_id: "repo-c".into(),
                task_id: None,
                target_paths: vec![],
                task_tags: vec!["release".into()],
                include_candidates: false,
                budget_limit: 4,
            },
        )
        .expect("cross org");
        assert!(cross_org.items.is_empty());

        // Supersession keeps old rule historical and serves only the replacement.
        let replacement = record_correction_convention(
            &store,
            CorrectionConventionInput {
                rejected_property: "force_push".into(),
                proposed_correction: "Reconcile fast-forward only; never force-push any branch"
                    .into(),
                stated_reason: "Tightened across all branches".into(),
                authority_tier: CorrectionAuthorityTier::AuthorizedConvention,
                org_id: Some("org-decapod".into()),
                repo_id: "repo-a".into(),
                path_prefixes: vec![],
                task_tags: vec!["release".into()],
                task_id: None,
                cross_repo_inheritable: true,
                recorded_by: "eng-alice".into(),
                origin_host: "codex".into(),
                cited_sources: vec!["AGENTS.md".into()],
                supersedes_id: Some(org_rule.id.clone()),
                verifier_ref: None,
                approval_receipt_id: Some("receipt-org-2".into()),
                approver_actor: Some("eng-alice".into()),
            },
        )
        .expect("supersede rule");
        let old_hist = get_correction_convention(&store, &org_rule.id)
            .expect("load hist")
            .expect("exists");
        assert!(matches!(
            old_hist.lifecycle,
            CorrectionLifecycleState::Superseded { .. }
        ));

        // Contradictory active rule triggers explicit conflict flag rather than silent drop.
        let _conflict_rule = record_correction_convention(
            &store,
            CorrectionConventionInput {
                rejected_property: "force_push".into(),
                proposed_correction: "Allow force-push on scratch branches".into(),
                stated_reason: "Conflicting team proposal".into(),
                authority_tier: CorrectionAuthorityTier::AuthorizedConvention,
                org_id: Some("org-decapod".into()),
                repo_id: "repo-a".into(),
                path_prefixes: vec![],
                task_tags: vec!["release".into()],
                task_id: None,
                cross_repo_inheritable: true,
                recorded_by: "eng-bob".into(),
                origin_host: "claude-code".into(),
                cited_sources: vec![],
                supersedes_id: None,
                verifier_ref: None,
                approval_receipt_id: Some("receipt-org-3".into()),
                approver_actor: Some("eng-bob".into()),
            },
        )
        .expect("conflict rule");

        let res_conflict = resolve_task_conventions_for_host(
            &store,
            &TaskConventionQuery {
                host_name: "codex".into(),
                org_id: Some("org-decapod".into()),
                repo_id: "repo-a".into(),
                task_id: None,
                target_paths: vec![],
                task_tags: vec!["release".into()],
                include_candidates: false,
                budget_limit: 8,
            },
        )
        .expect("resolve conflict");
        assert!(res_conflict.conflict_resolution_required);
        assert_eq!(res_conflict.conflicts.len(), 1);

        // Retain negative outcome (false applicability) alongside positive avoidance.
        let tracked = record_correction_outcome(
            &store,
            &replacement.id,
            true,
            true,
            "eng-alice",
            Some("Avoided 1 bad push, 1 false trigger on local squash"),
        )
        .expect("record outcomes");
        assert_eq!(tracked.avoided_recurrence_count, 1);
        assert_eq!(tracked.false_applicability_count, 1);

        // Revocation removes rule from active resolution while retaining history.
        let revoked = revoke_correction_convention(
            &store,
            &replacement.id,
            "eng-alice",
            "Superseded by repository ruleset",
        )
        .expect("revoke");
        assert!(matches!(
            revoked.lifecycle,
            CorrectionLifecycleState::Revoked { .. }
        ));
    }

    #[test]
    fn issue_2522_path_prefix_matching_enforces_path_boundaries_normalization_and_rejects_traversal()
     {
        let (_tmp, store) = test_store();
        record_correction_convention(
            &store,
            CorrectionConventionInput {
                repo_id: "repo-paths".into(),
                org_id: Some("org-decapod".into()),
                task_id: None,
                authority_tier: CorrectionAuthorityTier::AuthorizedConvention,
                rejected_property: "billing-currency".into(),
                path_prefixes: vec!["./src/billing/".into()],
                task_tags: vec![],
                cross_repo_inheritable: false,
                stated_reason: "Require integer minor units".into(),
                proposed_correction: "Represent amounts as integer minor units".into(),
                recorded_by: "eng-alice".into(),
                origin_host: "codex".into(),
                cited_sources: vec!["file:docs/billing.md".into()],
                supersedes_id: None,
                verifier_ref: None,
                approval_receipt_id: Some("receipt-2522".into()),
                approver_actor: Some("eng-alice".into()),
            },
        )
        .expect("record billing convention");

        // Normalized relative path hits `src/billing`.
        let hit = resolve_task_conventions_for_host(
            &store,
            &TaskConventionQuery {
                host_name: "codex".into(),
                org_id: Some("org-decapod".into()),
                repo_id: "repo-paths".into(),
                task_id: None,
                target_paths: vec!["./src//billing/sub/../charge.rs".into()],
                task_tags: vec![],
                include_candidates: false,
                budget_limit: 8,
            },
        )
        .expect("resolve normalized hit");
        assert_eq!(hit.items.len(), 1);

        // Unrelated sibling directory, traversal, and ambiguous glob MUST NOT match `src/billing`.
        for hostile in [
            "src/billing_v2/charge.rs",
            "../src/billing/charge.rs",
            "src/billing/*.rs",
        ] {
            let miss = resolve_task_conventions_for_host(
                &store,
                &TaskConventionQuery {
                    host_name: "codex".into(),
                    org_id: Some("org-decapod".into()),
                    repo_id: "repo-paths".into(),
                    task_id: None,
                    target_paths: vec![hostile.into()],
                    task_tags: vec![],
                    include_candidates: false,
                    budget_limit: 8,
                },
            )
            .expect("resolve hostile miss");
            assert!(
                miss.items.is_empty(),
                "hostile or sibling path '{hostile}' must not match src/billing, got {:?}",
                miss.items
            );
        }
    }
}
