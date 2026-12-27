use crate::core::broker::DbBroker;
use crate::core::db::{OptionalExtension, params};
use crate::core::error;
use crate::core::events;
use crate::core::store::Store;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Default)]
#[serde(rename_all = "snake_case")]
pub enum TemporalPrecision {
    Exact,
    DateOnly,
    Partial,
    Ambiguous,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Default)]
#[serde(rename_all = "snake_case")]
pub enum ClaimEvolutionKind {
    #[default]
    Original,
    RepeatedAllegation,
    Correction,
    DistinctRecurrence,
}

/// Distinct temporal facets preserved without collapsing source-authored event
/// time, independent observation/recording time, immutable source revision, and
/// authorized decision effective/revoked boundaries (#2051).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct TemporalFacets {
    /// Source-authored time when the event allegedly/actually occurred.
    /// Remains `None` when absent on legacy records; never synthesized from
    /// observed/recorded or current wall-clock time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_time: Option<String>,
    /// Explicit precision or uncertainty status of `event_time`.
    #[serde(default)]
    pub event_time_precision: TemporalPrecision,
    /// Independently observed time when Decapod attested/observed the source or event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_at: Option<String>,
    /// Immutable store recording time (`created_at` / canonical event `ts`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recorded_at: Option<String>,
    /// Immutable commit/tree/artifact/blob revision the record describes, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_revision: Option<String>,
    /// When an authorized decision became effective.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_effective_at: Option<String>,
    /// When an authorized decision was revoked or superseded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_revoked_at: Option<String>,
    /// Typed temporal uncertainty or revision-mismatch markers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uncertainty_flags: Vec<String>,
}

/// Evolution and temporal lineage identity bound to `(repository, stream,
/// sequence)` + `event_id`, `source_revision`, `task_revision`, and
/// `custody_generation` — never globally ordered SQL `rowid` (#2051).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct TemporalLineageRef {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    pub stream: String,
    pub sequence: u64,
    pub event_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_revision: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custody_generation: Option<i64>,
}

/// Bounded historical, revoked, superseded, late-retelling, or subordinate
/// dispute reference surfaced separately from active operative `records`
/// without exposing unresolved conflict bodies or private records (#2051).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TemporalContextReference {
    pub id: String,
    pub title: String,
    pub scope: String,
    pub status: String,
    pub relation: String,
    pub provenance: Vec<String>,
    pub provenance_class: String,
    pub authority: String,
    pub temporal: TemporalFacets,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lineage: Option<TemporalLineageRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes_id: Option<String>,
    #[serde(default)]
    pub claim_evolution: ClaimEvolutionKind,
    #[serde(default = "default_allegation_count")]
    pub allegation_count: usize,
}

/// Optional separated temporal and lineage metadata recorded into the canonical
/// `events` stream (`stream = 'knowledge'`) without schema migration (#2051).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct KnowledgeTemporalMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_effective_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_revoked_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_revision: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custody_generation: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_evolution: Option<ClaimEvolutionKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_identity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor_trust: Option<String>,
}

fn default_allegation_count() -> usize {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct KnowledgeContext {
    pub schema_version: String,
    pub status: String,
    pub records: Vec<KnowledgeContextRecord>,
    pub conflicts: Vec<Vec<String>>,
    pub excluded: BTreeMap<String, usize>,
    pub content_bytes: usize,
    pub source_hash: String,
    pub valid_until: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evaluation_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_of: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub historical_references: Vec<TemporalContextReference>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_observation: Option<crate::core::cloud_context::CloudContextObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_unavailable_reason: Option<String>,
    /// Result-set-level / unattributed feedback counts from events without
    /// unambiguous single-entry attribution or explicit per-item ratings (#2493).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unattributed_feedback: Option<KnowledgeFeedbackSummary>,
}

/// Separate counter for explicit per-item ratings declared on feedback events (#2493).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ExplicitItemFeedbackSummary {
    pub helped: usize,
    pub neutral: usize,
    pub hurt: usize,
    pub unknown: usize,
}

impl ExplicitItemFeedbackSummary {
    fn is_empty(&self) -> bool {
        self.helped == 0 && self.neutral == 0 && self.hurt == 0 && self.unknown == 0
    }

    fn record(&mut self, outcome: &str) {
        match outcome {
            "helped" => self.helped += 1,
            "neutral" => self.neutral += 1,
            "hurt" => self.hurt += 1,
            _ => self.unknown += 1,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct KnowledgeFeedbackSummary {
    pub helped: usize,
    pub neutral: usize,
    pub hurt: usize,
    pub unknown: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explicit_item_ratings: Option<ExplicitItemFeedbackSummary>,
}

impl KnowledgeFeedbackSummary {
    fn is_empty(&self) -> bool {
        self.helped == 0
            && self.neutral == 0
            && self.hurt == 0
            && self.unknown == 0
            && self
                .explicit_item_ratings
                .as_ref()
                .is_none_or(ExplicitItemFeedbackSummary::is_empty)
    }

    fn record(&mut self, outcome: &str) {
        match outcome {
            "helped" => self.helped += 1,
            "neutral" => self.neutral += 1,
            "hurt" => self.hurt += 1,
            _ => self.unknown += 1,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KnowledgeContextRecord {
    pub id: String,
    pub title: String,
    pub excerpt: String,
    pub scope: String,
    pub status: String,
    pub provenance: Vec<String>,
    pub provenance_class: String,
    pub freshness: String,
    pub authority: String,
    pub source_hash: String,
    pub reasons: Vec<String>,
    pub source_observation: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feedback_summary: Option<KnowledgeFeedbackSummary>,
    #[serde(default)]
    pub temporal: TemporalFacets,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lineage: Option<TemporalLineageRef>,
    #[serde(default)]
    pub claim_evolution: ClaimEvolutionKind,
    #[serde(default = "default_allegation_count")]
    pub allegation_count: usize,
}

/// Parse an exact UTC timestamp in either canonical `<epoch>Z` or RFC3339
/// (with explicit timezone offset) format. Rejects date-only, partial, or
/// timezone-less strings rather than fabricating an exact instant (#2051).
pub fn parse_exact_timestamp(ts: &str) -> Result<i64, error::DecapodError> {
    let trimmed = ts.trim();
    if let Ok(epoch) = parse_epoch_z(trimmed) {
        return i64::try_from(epoch).map_err(|_| {
            error::DecapodError::ValidationError(format!("Timestamp out of range: {ts}"))
        });
    }
    if let Ok(dt) = crate::core::time::parse_rfc3339(trimmed) {
        return Ok(dt.unix_timestamp());
    }
    Err(error::DecapodError::ValidationError(format!(
        "Invalid exact timestamp '{ts}': expected <epoch>Z or RFC3339 with explicit offset"
    )))
}

/// Classify a source-authored `event_time` string without synthesizing exact
/// dates from partial, date-only, timezone-less, or missing inputs (#2051).
pub fn classify_temporal_string(
    raw: Option<&str>,
) -> (
    Option<String>,
    TemporalPrecision,
    Option<i64>,
    Option<&'static str>,
) {
    let Some(value) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return (
            None,
            TemporalPrecision::Unknown,
            None,
            Some("event_time_unknown"),
        );
    };
    if let Ok(epoch) = parse_exact_timestamp(value) {
        return (
            Some(value.to_string()),
            TemporalPrecision::Exact,
            Some(epoch),
            None,
        );
    }
    let bytes = value.as_bytes();
    if bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[0..4].iter().all(u8::is_ascii_digit)
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[8..10].iter().all(u8::is_ascii_digit)
    {
        return (
            Some(value.to_string()),
            TemporalPrecision::DateOnly,
            None,
            Some("event_time_date_only_precision"),
        );
    }
    if (bytes.len() == 7
        && bytes[4] == b'-'
        && bytes[0..4].iter().all(u8::is_ascii_digit)
        && bytes[5..7].iter().all(u8::is_ascii_digit))
        || (bytes.len() == 4 && bytes.iter().all(u8::is_ascii_digit))
    {
        return (
            Some(value.to_string()),
            TemporalPrecision::Partial,
            None,
            Some("event_time_partial_precision"),
        );
    }
    if bytes.len() >= 16
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && (bytes[10] == b'T' || bytes[10] == b' ')
    {
        return (
            Some(value.to_string()),
            TemporalPrecision::Ambiguous,
            None,
            Some("event_time_ambiguous_timezone"),
        );
    }
    (
        Some(value.to_string()),
        TemporalPrecision::Ambiguous,
        None,
        Some("event_time_unparseable_ambiguous"),
    )
}

fn extract_provenance_revision(provenance: &[String]) -> Option<String> {
    provenance
        .iter()
        .find(|p| p.starts_with("commit:"))
        .cloned()
}

fn push_unique(vec: &mut Vec<String>, item: impl Into<String>) {
    let val = item.into();
    if !vec.iter().any(|existing| existing == &val) {
        vec.push(val);
    }
}

fn include_context_deadline_epoch(valid_until: &mut Option<String>, deadline_epoch: i64) {
    if deadline_epoch < 0 {
        return;
    }
    let formatted = format!("{deadline_epoch}Z");
    include_context_deadline(valid_until, &formatted);
}

fn context_json(value: &impl Serialize) -> Result<Vec<u8>, error::DecapodError> {
    serde_json::to_vec(value).map_err(|e| {
        error::DecapodError::ValidationError(format!("knowledge context serialization: {e}"))
    })
}

fn include_context_deadline(valid_until: &mut Option<String>, deadline: &str) {
    if let Ok(deadline_epoch) = parse_epoch_z(deadline)
        && valid_until
            .as_deref()
            .and_then(|current| parse_epoch_z(current).ok())
            .is_none_or(|current| deadline_epoch < current)
    {
        *valid_until = Some(deadline.to_string());
    }
}

struct CandidateMeta {
    record: KnowledgeContextRecord,
    is_accepted_decision: bool,
    is_low_trust_observation: bool,
    event_epoch: Option<i64>,
    decision_effective_epoch: Option<i64>,
    claim_identity: Option<String>,
    conflict_keys: Vec<String>,
    topic_key: Option<String>,
}

fn is_safe_reference_record(record: &KnowledgeContextRecord) -> bool {
    if record.id.len() > 256
        || record.title.len() > 512
        || record.provenance.is_empty()
        || record.provenance.iter().map(String::len).sum::<usize>() > 1024
        || record
            .provenance
            .iter()
            .any(|src| !is_valid_provenance(src))
    {
        return false;
    }
    ![&record.id, &record.title, &record.excerpt]
        .into_iter()
        .chain(record.provenance.iter())
        .any(|text| crate::core::gatekeeper::contains_secret_material(text))
}

fn to_historical_reference(
    record: &KnowledgeContextRecord,
    status_override: Option<&str>,
    relation: &str,
) -> TemporalContextReference {
    TemporalContextReference {
        id: record.id.clone(),
        title: record.title.clone(),
        scope: record.scope.clone(),
        status: status_override
            .map(str::to_string)
            .unwrap_or_else(|| record.status.clone()),
        relation: relation.to_string(),
        provenance: record.provenance.clone(),
        provenance_class: record.provenance_class.clone(),
        authority: record.authority.clone(),
        temporal: record.temporal.clone(),
        lineage: record.lineage.clone(),
        supersedes_id: record.supersedes_id.clone(),
        claim_evolution: record.claim_evolution,
        allegation_count: record.allegation_count,
    }
}

fn parse_claim_evolution(raw: Option<&str>, has_supersedes: bool) -> ClaimEvolutionKind {
    match raw {
        Some("repeated_allegation") => ClaimEvolutionKind::RepeatedAllegation,
        Some("correction") => ClaimEvolutionKind::Correction,
        Some("distinct_recurrence" | "recurrence") => ClaimEvolutionKind::DistinctRecurrence,
        Some("original") => ClaimEvolutionKind::Original,
        _ if has_supersedes => ClaimEvolutionKind::Correction,
        _ => ClaimEvolutionKind::Original,
    }
}

/// Resolve advisory knowledge at the repository backend boundary.
/// Current plan/policy authority remains in its canonical sibling surfaces.
pub fn resolve_context(
    store: &Store,
    repo_root: &Path,
    query: Option<&str>,
    task_id: Option<&str>,
    touched_paths: &[String],
    as_of: Option<&str>,
) -> Result<KnowledgeContext, error::DecapodError> {
    let mut packet = KnowledgeContext {
        schema_version: "decapod.knowledge-context.v1".into(),
        status: "no_relevant_advisory_knowledge".into(),
        evaluation_mode: Some(if as_of.is_some() {
            "historical_as_of".into()
        } else {
            "current_operative".into()
        }),
        as_of: as_of.map(str::to_string),
        ..Default::default()
    };
    if store.kind != crate::core::store::StoreKind::Repo {
        packet.status = "private_store_excluded".into();
        return Ok(packet);
    }
    // A worktree can select Cloud/Darkmatter or State, and cannot downgrade an
    // accepted non-local backend. Both `[repo] backend = "darkmatter"` (Supabase-native
    // Memoria) and `[repo] backend = "state"` (Git-native sidecar Memoria) resolve
    // through `resolve_context_state` -> `SidecarStateRepo` without touching local SQLite.
    if DbBroker::new(&store.root).is_memoria_backed()
        || crate::core::state_runtime::is_memoria_backed_project(repo_root)
    {
        return match resolve_context_state(repo_root, query, task_id, touched_paths, as_of) {
            Ok(context) => Ok(context),
            Err(error) if crate::core::cloud_workspace::is_cloud_project(repo_root) => {
                packet.status = "cloud_knowledge_unavailable".into();
                packet.cloud_unavailable_reason = crate::core::cloud_context::reason(&error);
                Ok(packet)
            }
            Err(error) => Err(error),
        };
    }
    let repo_memoria = authoritative_repo_memoria(store, Some(repo_root))?;
    if repo_memoria.is_none() && !knowledge_db_path(&store.root).is_file() {
        packet.status = "store_uninitialized".into();
        return Ok(packet);
    }
    let reference_i64 = match as_of {
        Some(ts) => parse_exact_timestamp(ts)?,
        None => parse_exact_timestamp(&now_iso())?,
    };
    let reference = u64::try_from(reference_i64).unwrap_or(0);
    let mut scopes = BTreeSet::from(["root".to_string(), "repo".to_string()]);
    if let Some(task) = task_id {
        let scope = format!("task:{task}");
        validate_scope(&scope)?;
        scopes.insert(scope);
    }
    if touched_paths.len() > 64 {
        *packet
            .excluded
            .entry("touched_path_budget_exceeded".into())
            .or_default() += touched_paths.len() - 64;
    }
    let mut normalized_paths = BTreeSet::new();
    let mut invalid_paths_by_reason: BTreeMap<&'static str, BTreeSet<String>> = BTreeMap::new();
    for raw_path in touched_paths.iter().take(64) {
        match normalize_repo_scoped_path(repo_root, raw_path) {
            Ok(norm) => {
                normalized_paths.insert(norm);
            }
            Err(reason) => {
                invalid_paths_by_reason
                    .entry(reason)
                    .or_default()
                    .insert(raw_path.clone());
            }
        }
    }
    for (reason, distinct_invalid) in invalid_paths_by_reason {
        *packet.excluded.entry(reason.into()).or_default() += distinct_invalid.len();
    }
    for path in &normalized_paths {
        let mut current = Path::new(path.as_str());
        loop {
            scopes.insert(format!("path:{}", current.to_string_lossy()));
            let Some(parent) = current.parent().filter(|p| !p.as_os_str().is_empty()) else {
                break;
            };
            current = parent;
        }
    }
    let (entries, historical_entries, typed_available, knowledge_available, event_projections) =
        if let Some(ref memoria) = repo_memoria {
            let mat = memoria.load_for_resolve_context(query)?;
            let mut active_entries = Vec::new();
            let mut deprecated_entries = Vec::new();
            for rec in mat.entries.values() {
                if !scopes.contains(&rec.scope) {
                    continue;
                }
                let effective_status = if mat.revoked_ids.contains_key(&rec.id) {
                    "deprecated"
                } else {
                    rec.status.as_str()
                };
                let mut entry = rec.to_knowledge_entry();
                entry.status = effective_status.to_string();
                match effective_status {
                    "active" | "disputed" => active_entries.push((entry, rec.scope.clone())),
                    "deprecated" => deprecated_entries.push((entry, rec.scope.clone())),
                    _ => {}
                }
            }
            active_entries.sort_by(|a, b| a.0.id.cmp(&b.0.id));
            active_entries.truncate(257);
            deprecated_entries.sort_by(|a, b| a.0.id.cmp(&b.0.id));
            deprecated_entries.truncate(128);

            let mut projections = KnowledgeEventProjections::default();
            for (idx, ev) in mat.events.iter().enumerate() {
                let seq = (idx as u64) + 1;
                let effective_type = if ev.event_type.is_empty() {
                    ev.payload
                        .get("event_type")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("")
                } else {
                    ev.event_type.as_str()
                };
                apply_knowledge_event_to_projections(
                    &mut projections,
                    seq,
                    &ev.event_id,
                    &ev.ts,
                    effective_type,
                    &ev.payload,
                );
            }
            for (eid, (rev_at, _, _, _)) in &mat.revoked_ids {
                projections
                    .decision_revocations
                    .entry(eid.clone())
                    .or_insert_with(|| DecisionRevocationMeta {
                        decision_revoked_at: rev_at.clone(),
                    });
            }

            let typed_available = if knowledge_db_path(&store.root).is_file() {
                DbBroker::new(&store.root)
                .with_conn(
                    &knowledge_db_path(&store.root),
                    "decapod",
                    None,
                    "knowledge.typed_nodes_check",
                    |conn| {
                        conn.query_row(
                            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='nodes'",
                            [],
                            |row| row.get::<_, i64>(0),
                        )
                        .map(|count| count == 1)
                        .map_err(Into::into)
                    },
                )
                .unwrap_or(false)
            } else {
                false
            };

            (
                active_entries,
                deprecated_entries,
                typed_available,
                true,
                projections,
            )
        } else {
            DbBroker::new(&store.root).with_conn(
            &knowledge_db_path(&store.root),
            "decapod",
            None,
            "knowledge.context",
            |conn| {
                let table_exists = |name: &str| {
                    conn.query_row(
                        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                        [name],
                        |row| row.get::<_, i64>(0),
                    )
                    .map(|count| count == 1)
                };
                let typed_available = table_exists("nodes")?;
                let projections = if table_exists("events")? {
                    read_knowledge_event_projections_on_conn(conn)?
                } else {
                    KnowledgeEventProjections::default()
                };
                if !table_exists("knowledge")? {
                    return Ok((
                        Vec::new(),
                        Vec::new(),
                        typed_available,
                        false,
                        projections,
                    ));
                }
                let placeholders = (1..=scopes.len())
                    .map(|i| format!("?{i}"))
                    .collect::<Vec<_>>()
                    .join(",");
                let sql = format!(
                    "SELECT id, title, content, provenance, claim_id, created_at, updated_at,
                status, merge_key, ttl_policy, expires_ts, supersedes_id, scope FROM knowledge
                WHERE scope IN ({placeholders}) AND status IN ('active', 'disputed') ORDER BY id LIMIT 257"
                );
                let mut statement = conn.prepare(&sql)?;
                let rows = statement.query_map(
                    crate::core::db::params_from_iter(scopes.iter()),
                    |row| Ok((entry_from_row(row)?, row.get::<_, String>(12)?)),
                )?;
                let active_entries = rows.collect::<crate::core::db::Result<Vec<_>>>()?;

                let hist_sql = format!(
                    "SELECT id, title, content, provenance, claim_id, created_at, updated_at,
                status, merge_key, ttl_policy, expires_ts, supersedes_id, scope FROM knowledge
                WHERE scope IN ({placeholders}) AND status = 'deprecated' ORDER BY id LIMIT 128"
                );
                let mut hist_stmt = conn.prepare(&hist_sql)?;
                let hist_rows = hist_stmt.query_map(
                    crate::core::db::params_from_iter(scopes.iter()),
                    |row| Ok((entry_from_row(row)?, row.get::<_, String>(12)?)),
                )?;
                let deprecated_entries = hist_rows.collect::<crate::core::db::Result<Vec<_>>>()?;

                Ok((
                    active_entries,
                    deprecated_entries,
                    typed_available,
                    true,
                    projections,
                ))
            },
        )?
        };
    if !knowledge_available {
        packet
            .excluded
            .insert("knowledge_store_uninitialized".into(), 1);
    }
    if entries.len() > 256 {
        packet.status = "candidate_budget_exceeded".into();
        return Ok(packet);
    }

    let KnowledgeEventProjections {
        attestations: write_attestations,
        attestation_meta,
        temporal_assertions,
        decision_revocations,
        feedback: feedback_by_entry,
        unattributed_feedback,
    } = event_projections;
    if !unattributed_feedback.is_empty() {
        packet.unattributed_feedback = Some(unattributed_feedback);
    }

    let mut candidates: Vec<CandidateMeta> = Vec::new();
    let mut historical_refs_raw: Vec<(TemporalContextReference, String)> = Vec::new();
    let mut superseded_targets = BTreeSet::<String>::new();

    for (entry, scope) in entries.into_iter().chain(historical_entries) {
        if entry.id.len() > 256
            || entry.title.len() > 512
            || entry.content.len() > 65536
            || entry.provenance.len() > 1024
            || [&entry.id, &entry.title, &entry.content, &entry.provenance]
                .into_iter()
                .any(|text| crate::core::gatekeeper::contains_secret_material(text))
        {
            if entry.status != "deprecated" {
                *packet
                    .excluded
                    .entry("unsafe_or_oversized_record".into())
                    .or_default() += 1;
            }
            continue;
        }
        let assertion = temporal_assertions.get(&entry.id);
        let revocation = decision_revocations.get(&entry.id);
        let att_meta = attestation_meta.get(&entry.id);

        let (event_time, event_time_precision, event_epoch, event_flag) =
            classify_temporal_string(assertion.and_then(|a| a.event_time.as_deref()));
        let observed_at = assertion
            .and_then(|a| a.observed_at.clone())
            .or_else(|| att_meta.map(|m| m.observed_at.clone()));
        let recorded_at = Some(entry.created_at.clone());
        let source_revision = assertion
            .and_then(|a| a.source_revision.clone())
            .or_else(|| att_meta.and_then(|m| m.observed_source_sha256.clone()))
            .or_else(|| extract_provenance_revision(std::slice::from_ref(&entry.provenance)));
        let decision_effective_at = assertion.and_then(|a| a.decision_effective_at.clone());
        let decision_revoked_at = revocation
            .map(|r| r.decision_revoked_at.clone())
            .or_else(|| assertion.and_then(|a| a.decision_revoked_at.clone()));

        let mut uncertainty_flags = Vec::new();
        if let Some(flag) = event_flag {
            push_unique(&mut uncertainty_flags, flag);
        }
        let temporal = TemporalFacets {
            event_time,
            event_time_precision,
            observed_at,
            recorded_at,
            source_revision: source_revision.clone(),
            decision_effective_at: decision_effective_at.clone(),
            decision_revoked_at: decision_revoked_at.clone(),
            uncertainty_flags,
        };

        let lineage = assertion
            .map(|a| TemporalLineageRef {
                repository: a.repository.clone(),
                stream: events::KNOWLEDGE.to_string(),
                sequence: a.seq,
                event_id: a.event_id.clone(),
                source_revision: source_revision.clone(),
                task_revision: a.task_revision,
                custody_generation: a.custody_generation,
            })
            .or_else(|| {
                att_meta.map(|m| TemporalLineageRef {
                    repository: None,
                    stream: events::KNOWLEDGE.to_string(),
                    sequence: m.seq,
                    event_id: m.event_id.clone(),
                    source_revision: source_revision.clone(),
                    task_revision: None,
                    custody_generation: None,
                })
            });

        let eff_epoch = decision_effective_at
            .as_deref()
            .and_then(|ts| parse_exact_timestamp(ts).ok());
        let rev_epoch = decision_revoked_at
            .as_deref()
            .and_then(|ts| parse_exact_timestamp(ts).ok());

        let supersedes_id = entry.supersedes_id.clone().filter(|s| !s.is_empty());
        let claim_evolution = assertion
            .and_then(|a| a.claim_evolution)
            .unwrap_or_else(|| parse_claim_evolution(None, supersedes_id.is_some()));

        let source_hash = format!("{:x}", Sha256::digest(context_json(&entry)?));
        let entry_feedback = feedback_by_entry.get(&entry.id).cloned();
        let mut reasons = vec!["applicable_repository_scope".into()];
        if entry_feedback.as_ref().is_some_and(|fb| fb.hurt > 0) {
            reasons.push("prior_retrieval_outcome_hurt".into());
        }
        let actor_trust = assertion.and_then(|a| a.actor_trust.as_deref());
        let provenance_class = match actor_trust {
            Some("authorized_decision") => "recorded_authorized_decision".into(),
            Some("untrusted_observation") => "declared_untrusted_observation".into(),
            _ => "recorded_source_unverified".into(),
        };

        let record = KnowledgeContextRecord {
            id: entry.id.clone(),
            title: entry.title.clone(),
            excerpt: entry.content.clone(),
            scope: scope.clone(),
            status: entry.status.clone(),
            provenance: vec![entry.provenance.clone()],
            provenance_class,
            freshness: "not_captured_at_write".into(),
            authority: "advisory_below_current_intent_and_policy".into(),
            source_hash,
            reasons,
            source_observation: BTreeMap::new(),
            supersedes_id: supersedes_id.clone(),
            feedback_summary: entry_feedback,
            temporal,
            lineage,
            claim_evolution,
            allegation_count: 1,
        };

        // Evaluate revocation & decision effective boundaries.
        let is_revoked_now = if let Some(rev) = rev_epoch {
            reference_i64 >= rev
        } else {
            entry.status == "deprecated"
        };
        if is_revoked_now {
            if revocation.is_some() || decision_revoked_at.is_some() {
                *packet
                    .excluded
                    .entry("decision_revoked".into())
                    .or_default() += 1;
                if is_safe_reference_record(&record) {
                    historical_refs_raw.push((
                        to_historical_reference(&record, Some("revoked"), "revoked_decision"),
                        format!("{} {}", entry.title, entry.content),
                    ));
                }
            }
            continue;
        }
        if entry.status == "deprecated" && as_of.is_none() {
            continue;
        }
        if let Some(eff) = eff_epoch
            && eff > reference_i64
        {
            include_context_deadline_epoch(&mut packet.valid_until, eff);
            *packet
                .excluded
                .entry("outside_effective_window".into())
                .or_default() += 1;
            continue;
        }
        if let Some(rev) = rev_epoch
            && rev > reference_i64
        {
            include_context_deadline_epoch(&mut packet.valid_until, rev);
        }

        if entry
            .expires_ts
            .as_deref()
            .is_some_and(|ts| !parse_epoch_z(ts).is_ok_and(|expiry| expiry > reference))
        {
            *packet
                .excluded
                .entry("expired_or_invalid_expiry".into())
                .or_default() += 1;
            continue;
        }
        if let Some(expiry) = &entry.expires_ts {
            include_context_deadline(&mut packet.valid_until, expiry);
        }

        if let Some(ref target) = supersedes_id {
            superseded_targets.insert(target.clone());
        }

        let canon_scope = canonical_conflict_scope(&scope);
        let mut conflict_keys = Vec::new();
        if let Some(key) = &entry.merge_key
            && !key.is_empty()
        {
            conflict_keys.push(format!("legacy:{canon_scope}:{key}"));
            conflict_keys.push(format!("legacy_in_scope_merge_key:{key}"));
        } else if !entry.title.trim().is_empty() {
            conflict_keys.push(format!(
                "legacy_title:{canon_scope}:{}",
                entry.title.trim().to_lowercase()
            ));
        }
        if let Some(claim) = entry
            .claim_id
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty())
            && claim_evolution != ClaimEvolutionKind::DistinctRecurrence
        {
            conflict_keys.push(format!(
                "legacy_claim:{canon_scope}:{}",
                claim.to_lowercase()
            ));
        }
        let topic_key = (!entry.title.trim().is_empty())
            .then(|| format!("topic:{canon_scope}:{}", entry.title.trim().to_lowercase()));
        let claim_identity = assertion
            .and_then(|a| a.claim_identity.clone())
            .or_else(|| {
                if claim_evolution != ClaimEvolutionKind::DistinctRecurrence {
                    entry
                        .claim_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|c| !c.is_empty())
                        .and_then(|claim| {
                            record.temporal.event_time.as_deref().map(|ev_ts| {
                                format!(
                                    "claim:{canon_scope}:{}:{ev_ts}:{}",
                                    claim.to_lowercase(),
                                    record
                                        .temporal
                                        .source_revision
                                        .as_deref()
                                        .unwrap_or("unversioned")
                                )
                            })
                        })
                } else {
                    None
                }
            });

        let is_accepted_decision =
            actor_trust == Some("authorized_decision") && entry.status != "disputed";
        let is_low_trust_observation = matches!(
            actor_trust,
            Some("untrusted_observation" | "agent_reported")
        );

        let mut active_record = record;
        if entry.status == "deprecated" && as_of.is_some() {
            active_record.status = "active_at_as_of".into();
            push_unique(
                &mut active_record.reasons,
                "historical_effective_before_revocation",
            );
        }

        candidates.push(CandidateMeta {
            record: active_record,
            is_accepted_decision,
            is_low_trust_observation,
            event_epoch,
            decision_effective_epoch: eff_epoch,
            claim_identity,
            conflict_keys,
            topic_key,
        });
    }

    // Typed decisions/preferences/lessons/observations remain owned by federation.
    // A confidence label is declared provenance, not authenticated human policy.
    let (typed, typed_audit, typed_supersedes, fed_events) = if typed_available {
        (
            crate::plugins::federation_ext::context_nodes(&store.root, &scopes)?,
            crate::plugins::federation_ext::context_temporal_audit_nodes(&store.root, &scopes)?,
            crate::plugins::federation_ext::context_supersedes_map(&store.root)?,
            crate::plugins::federation_ext::context_federation_events(&store.root)?,
        )
    } else {
        packet
            .excluded
            .insert("typed_store_uninitialized".into(), 1);
        (Vec::new(), Vec::new(), BTreeMap::new(), BTreeMap::new())
    };
    if typed.len() > 256 {
        packet.status = "candidate_budget_exceeded".into();
        return Ok(packet);
    }

    let mut seen_fed_ids = BTreeSet::new();
    for node in typed.into_iter().chain(typed_audit) {
        if !seen_fed_ids.insert(node.id.clone()) {
            continue;
        }
        let sources = node.sources.as_deref().unwrap_or_default();
        if node.id.len() > 240
            || node.title.len() > 512
            || node.body.len() > 65536
            || sources.iter().map(String::len).sum::<usize>() > 1024
            || [&node.id, &node.title, &node.body]
                .into_iter()
                .chain(sources.iter())
                .any(|text| crate::core::gatekeeper::contains_secret_material(text))
        {
            if matches!(node.status.as_str(), "active" | "disputed")
                && node.node_type != "observation"
            {
                *packet
                    .excluded
                    .entry("unsafe_or_oversized_record".into())
                    .or_default() += 1;
            }
            continue;
        }
        if !matches!(
            node.node_type.as_str(),
            "decision" | "preference" | "lesson" | "observation"
        ) || !scopes.contains(&node.scope)
        {
            continue;
        }

        let node_events = fed_events.get(&node.id).map(Vec::as_slice).unwrap_or(&[]);
        let mut ev_time_raw: Option<String> = None;
        let mut observed_at: Option<String> = None;
        let mut source_rev: Option<String> = None;
        let mut repository: Option<String> = None;
        let mut task_revision: Option<i64> = None;
        let mut custody_generation: Option<i64> = None;
        let mut revoked_from_event: Option<String> = None;
        let mut claim_evolution_raw: Option<String> = None;
        let mut claim_identity: Option<String> = None;
        let mut actor_trust_override: Option<String> = None;
        let mut create_or_latest_ev: Option<&crate::plugins::federation_ext::FederationEventMeta> =
            None;

        for ev in node_events {
            if create_or_latest_ev.is_none() || ev.event_type == "node.temporal_metadata" {
                create_or_latest_ev = Some(ev);
            }
            if let Some(s) = ev
                .payload
                .get("event_time")
                .and_then(serde_json::Value::as_str)
            {
                ev_time_raw = Some(s.to_string());
            }
            if let Some(s) = ev
                .payload
                .get("observed_at")
                .and_then(serde_json::Value::as_str)
            {
                observed_at = Some(s.to_string());
            }
            if let Some(s) = ev
                .payload
                .get("source_revision")
                .and_then(serde_json::Value::as_str)
            {
                source_rev = Some(s.to_string());
            }
            if let Some(s) = ev
                .payload
                .get("repository")
                .and_then(serde_json::Value::as_str)
            {
                repository = Some(s.to_string());
            }
            if let Some(v) = ev
                .payload
                .get("task_revision")
                .and_then(serde_json::Value::as_i64)
            {
                task_revision = Some(v);
            }
            if let Some(v) = ev
                .payload
                .get("custody_generation")
                .and_then(serde_json::Value::as_i64)
            {
                custody_generation = Some(v);
            }
            if let Some(s) = ev
                .payload
                .get("decision_revoked_at")
                .and_then(serde_json::Value::as_str)
            {
                revoked_from_event = Some(s.to_string());
            }
            if let Some(s) = ev
                .payload
                .get("claim_evolution")
                .and_then(serde_json::Value::as_str)
            {
                claim_evolution_raw = Some(s.to_string());
            }
            if let Some(s) = ev
                .payload
                .get("claim_identity")
                .and_then(serde_json::Value::as_str)
            {
                claim_identity = Some(s.to_string());
            }
            if let Some(s) = ev
                .payload
                .get("actor_trust")
                .and_then(serde_json::Value::as_str)
            {
                actor_trust_override = Some(s.to_string());
            }
        }

        let source_revision = source_rev.or_else(|| extract_provenance_revision(sources));
        let (event_time, event_time_precision, event_epoch, event_flag) =
            classify_temporal_string(ev_time_raw.as_deref());
        let decision_effective_at = node.effective_from.clone();
        let decision_revoked_at = revoked_from_event.or_else(|| node.effective_to.clone());
        let mut uncertainty_flags = Vec::new();
        if let Some(flag) = event_flag {
            push_unique(&mut uncertainty_flags, flag);
        }
        let temporal = TemporalFacets {
            event_time,
            event_time_precision,
            observed_at,
            recorded_at: Some(node.created_at.clone()),
            source_revision: source_revision.clone(),
            decision_effective_at: decision_effective_at.clone(),
            decision_revoked_at: decision_revoked_at.clone(),
            uncertainty_flags,
        };
        let lineage = create_or_latest_ev.map(|ev| TemporalLineageRef {
            repository,
            stream: events::FEDERATION.to_string(),
            sequence: ev.seq,
            event_id: ev.event_id.clone(),
            source_revision: source_revision.clone(),
            task_revision,
            custody_generation,
        });

        let id = format!("federation:{}", node.id);
        let typed_supersedes_id = typed_supersedes
            .get(&node.id)
            .map(|target| format!("federation:{target}"));
        let claim_evolution = parse_claim_evolution(
            claim_evolution_raw.as_deref(),
            typed_supersedes_id.is_some(),
        );
        let source_hash = format!("{:x}", Sha256::digest(context_json(&node)?));
        let mut record = KnowledgeContextRecord {
            id: id.clone(),
            title: node.title.clone(),
            excerpt: node.body.clone(),
            scope: node.scope.clone(),
            status: node.status.clone(),
            provenance: node.sources.clone().unwrap_or_default(),
            provenance_class: format!("declared_{}", node.confidence),
            freshness: "not_captured_at_write".into(),
            authority: "advisory_below_current_intent_and_policy".into(),
            source_hash,
            reasons: vec!["applicable_typed_knowledge".into()],
            source_observation: BTreeMap::new(),
            supersedes_id: typed_supersedes_id.clone(),
            feedback_summary: None,
            temporal,
            lineage,
            claim_evolution,
            allegation_count: 1,
        };

        // Observation nodes are non-binding historical/dispute records, never
        // operative decisions on their own.
        if node.node_type == "observation" {
            let obs_epoch = record
                .temporal
                .observed_at
                .as_deref()
                .and_then(|ts| parse_exact_timestamp(ts).ok())
                .or(event_epoch);
            let visible_at_ref = obs_epoch.is_none_or(|t| t <= reference_i64);
            if visible_at_ref && is_safe_reference_record(&record) {
                historical_refs_raw.push((
                    to_historical_reference(
                        &record,
                        Some("observation_dispute"),
                        "disputed_by_untrusted_observation",
                    ),
                    format!("{} {}", node.title, node.body),
                ));
            }
            continue;
        }

        // Nonempty effective bounds accept canonical RFC3339 or <epoch>Z;
        // malformed or ended records never become operative.
        let start = decision_effective_at
            .as_deref()
            .map(parse_exact_timestamp)
            .transpose();
        let end = decision_revoked_at
            .as_deref()
            .map(parse_exact_timestamp)
            .transpose();
        let valid_window = start
            .ok()
            .zip(end.ok())
            .filter(|(start, end)| start.zip(*end).is_none_or(|(start, end)| start < end));

        let Some((start_opt, end_opt)) = valid_window else {
            if matches!(node.status.as_str(), "active" | "disputed") {
                *packet
                    .excluded
                    .entry("outside_effective_window".into())
                    .or_default() += 1;
            }
            continue;
        };

        // Handle revoked/deprecated or superseded decisions.
        if let Some(end_epoch) = end_opt
            && reference_i64 >= end_epoch
        {
            if node.status == "deprecated" {
                *packet
                    .excluded
                    .entry("decision_revoked".into())
                    .or_default() += 1;
                if is_safe_reference_record(&record) {
                    historical_refs_raw.push((
                        to_historical_reference(&record, Some("revoked"), "revoked_decision"),
                        format!("{} {}", node.title, node.body),
                    ));
                }
            } else if node.status == "superseded" {
                if is_safe_reference_record(&record) {
                    historical_refs_raw.push((
                        to_historical_reference(&record, Some("superseded"), "superseded_decision"),
                        format!("{} {}", node.title, node.body),
                    ));
                }
            } else {
                *packet
                    .excluded
                    .entry("outside_effective_window".into())
                    .or_default() += 1;
            }
            continue;
        }

        if matches!(node.status.as_str(), "deprecated" | "superseded") && end_opt.is_none() {
            if node.status == "deprecated" {
                *packet
                    .excluded
                    .entry("decision_revoked".into())
                    .or_default() += 1;
                if is_safe_reference_record(&record) {
                    historical_refs_raw.push((
                        to_historical_reference(&record, Some("revoked"), "revoked_decision"),
                        format!("{} {}", node.title, node.body),
                    ));
                }
            }
            continue;
        }
        if matches!(node.status.as_str(), "deprecated" | "superseded") && as_of.is_none() {
            continue;
        }

        let future_start = start_opt.filter(|time| *time > reference_i64);
        if let Some(change) = future_start.or(end_opt) {
            include_context_deadline_epoch(&mut packet.valid_until, change);
        }
        if future_start.is_some() {
            *packet
                .excluded
                .entry("outside_effective_window".into())
                .or_default() += 1;
            continue;
        }

        if matches!(node.status.as_str(), "deprecated" | "superseded") && as_of.is_some() {
            record.status = "active_at_as_of".into();
            push_unique(
                &mut record.reasons,
                "historical_effective_before_revocation",
            );
        }

        if let Some(ref target) = typed_supersedes_id {
            superseded_targets.insert(target.clone());
        }
        let canon_scope = canonical_conflict_scope(&node.scope);
        let conflict_key = format!(
            "typed:{}:{}:{}",
            canon_scope,
            node.node_type,
            node.title.trim().to_lowercase()
        );
        let topic_key = (!node.title.trim().is_empty())
            .then(|| format!("topic:{canon_scope}:{}", node.title.trim().to_lowercase()));
        let is_accepted_decision = (node.node_type == "decision"
            && node.confidence == "human_confirmed"
            && node.status != "disputed")
            || actor_trust_override.as_deref() == Some("authorized_decision");
        let is_low_trust_observation = !is_accepted_decision
            && (node.confidence != "human_confirmed"
                || matches!(
                    actor_trust_override.as_deref(),
                    Some("untrusted_observation" | "agent_reported")
                ));

        candidates.push(CandidateMeta {
            record,
            is_accepted_decision,
            is_low_trust_observation,
            event_epoch,
            decision_effective_epoch: start_opt,
            claim_identity,
            conflict_keys: vec![conflict_key],
            topic_key,
        });
    }

    // Step A: Deduplicate repeated allegations sharing the same claim_identity
    // without letting frequency upgrade trust or authority (#2051).
    let mut claim_groups = BTreeMap::<String, Vec<usize>>::new();
    for (idx, cand) in candidates.iter().enumerate() {
        if let Some(ref cid) = cand.claim_identity
            && cand.record.claim_evolution != ClaimEvolutionKind::DistinctRecurrence
            && !superseded_targets.contains(&cand.record.id)
        {
            claim_groups.entry(cid.clone()).or_default().push(idx);
        }
    }
    let mut dropped_indices = BTreeSet::<usize>::new();
    for indices in claim_groups.values() {
        if indices.len() <= 1 {
            continue;
        }
        let mut sorted = indices.clone();
        sorted.sort_by(|&a, &b| {
            candidates[a]
                .record
                .temporal
                .recorded_at
                .cmp(&candidates[b].record.temporal.recorded_at)
                .then_with(|| candidates[a].record.id.cmp(&candidates[b].record.id))
        });
        let count = sorted.len();
        let canonical_idx = sorted[0];
        candidates[canonical_idx].record.allegation_count = count;
        for &dup_idx in &sorted[1..] {
            dropped_indices.insert(dup_idx);
            *packet
                .excluded
                .entry("repeated_allegation_deduplicated".into())
                .or_default() += 1;
            let dup = &mut candidates[dup_idx].record;
            dup.claim_evolution = ClaimEvolutionKind::RepeatedAllegation;
            dup.allegation_count = count;
            if is_safe_reference_record(dup) {
                historical_refs_raw.push((
                    to_historical_reference(
                        dup,
                        Some("repeated_allegation"),
                        "repeated_allegation_deduplicated",
                    ),
                    format!("{} {}", dup.title, dup.excerpt),
                ));
            }
        }
    }

    // Step B: Contextual temporal precedence per topic/conflict group.
    // - A late retelling of an older event_time cannot override or conflict-block
    //   a newer accepted decision (#2051).
    // - A low-trust observation/dispute cannot override or revoke an accepted
    //   scoped decision; it is preserved as a bounded historical/dispute ref.
    let mut accepted_by_topic = BTreeMap::<String, Vec<(usize, Option<i64>)>>::new();
    for (idx, cand) in candidates.iter().enumerate() {
        if dropped_indices.contains(&idx) || superseded_targets.contains(&cand.record.id) {
            continue;
        }
        if cand.is_accepted_decision {
            let anchor_epoch = cand
                .decision_effective_epoch
                .or(cand.event_epoch)
                .or_else(|| {
                    cand.record
                        .temporal
                        .observed_at
                        .as_deref()
                        .and_then(|ts| parse_exact_timestamp(ts).ok())
                });
            if let Some(ref topic) = cand.topic_key {
                accepted_by_topic
                    .entry(topic.clone())
                    .or_default()
                    .push((idx, anchor_epoch));
            }
            for ck in &cand.conflict_keys {
                accepted_by_topic
                    .entry(ck.clone())
                    .or_default()
                    .push((idx, anchor_epoch));
            }
        }
    }

    for (idx, cand) in candidates.iter_mut().enumerate() {
        if dropped_indices.contains(&idx) || superseded_targets.contains(&cand.record.id) {
            continue;
        }
        if cand.is_accepted_decision {
            continue;
        }
        let mut competing_accepted: Vec<(usize, Option<i64>)> = Vec::new();
        if let Some(ref topic) = cand.topic_key
            && let Some(list) = accepted_by_topic.get(topic)
        {
            competing_accepted.extend(list.iter().copied());
        }
        for ck in &cand.conflict_keys {
            if let Some(list) = accepted_by_topic.get(ck) {
                competing_accepted.extend(list.iter().copied());
            }
        }
        if competing_accepted.is_empty() {
            continue;
        }

        let is_late_retelling = cand.event_epoch.is_some_and(|ev_ep| {
            competing_accepted
                .iter()
                .filter_map(|(_, acc_ep)| *acc_ep)
                .any(|acc_ep| ev_ep < acc_ep)
        });
        if is_late_retelling {
            dropped_indices.insert(idx);
            *packet
                .excluded
                .entry("historical_retelling_superseded".into())
                .or_default() += 1;
            let rec = &mut cand.record;
            push_unique(
                &mut rec.temporal.uncertainty_flags,
                "late_retelling_of_older_event",
            );
            if is_safe_reference_record(rec) {
                historical_refs_raw.push((
                    to_historical_reference(
                        rec,
                        Some("historical_retelling"),
                        "late_retelling_of_older_event",
                    ),
                    format!("{} {}", rec.title, rec.excerpt),
                ));
            }
            continue;
        }

        if cand.is_low_trust_observation {
            dropped_indices.insert(idx);
            *packet
                .excluded
                .entry("low_trust_dispute_subordinate".into())
                .or_default() += 1;
            let rec = &cand.record;
            if is_safe_reference_record(rec) {
                historical_refs_raw.push((
                    to_historical_reference(
                        rec,
                        Some("subordinate_dispute"),
                        "disputed_by_untrusted_observation",
                    ),
                    format!("{} {}", rec.title, rec.excerpt),
                ));
            }
        }
    }

    // Step C: Build conflict groups over remaining equally authoritative candidates.
    let mut keys = BTreeMap::<String, Vec<(String, String)>>::new();
    for (idx, cand) in candidates.iter().enumerate() {
        if dropped_indices.contains(&idx) {
            continue;
        }
        for ck in &cand.conflict_keys {
            keys.entry(ck.clone())
                .or_default()
                .push((cand.record.id.clone(), cand.record.excerpt.clone()));
        }
    }
    let mut conflict_ids = BTreeSet::new();
    for entries in keys.values() {
        let active_entries: Vec<&(String, String)> = entries
            .iter()
            .filter(|(id, _)| !superseded_targets.contains(id))
            .collect();
        if active_entries
            .iter()
            .map(|(_, body)| body)
            .collect::<BTreeSet<_>>()
            .len()
            > 1
        {
            let mut ids: Vec<_> = active_entries.iter().map(|(id, _)| id.clone()).collect();
            ids.sort();
            ids.dedup();
            conflict_ids.extend(ids.clone());
            if !packet.conflicts.contains(&ids) {
                if packet.conflicts.len() < 8 {
                    if ids.len() > 8 {
                        *packet
                            .excluded
                            .entry("conflict_references_budget".into())
                            .or_default() += ids.len() - 8;
                        ids.truncate(8);
                    }
                    packet.conflicts.push(ids);
                } else {
                    *packet
                        .excluded
                        .entry("conflict_groups_budget".into())
                        .or_default() += 1;
                }
            }
        }
    }

    let bounded_query: String = query.unwrap_or("").chars().take(4096).collect();
    let terms: BTreeSet<_> = bounded_query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|term| term.len() >= 3 && term.len() <= 64)
        .map(str::to_lowercase)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .take(32)
        .collect();
    let has_no_searchable_terms = query.is_some() && terms.is_empty();

    let mut remaining_records: Vec<KnowledgeContextRecord> = candidates
        .into_iter()
        .enumerate()
        .filter(|(idx, _)| !dropped_indices.contains(idx))
        .map(|(_, cand)| cand.record)
        .collect();

    remaining_records.sort_by(|a, b| {
        let a_hurt = a.feedback_summary.as_ref().is_some_and(|fb| fb.hurt > 0);
        let b_hurt = b.feedback_summary.as_ref().is_some_and(|fb| fb.hurt > 0);
        let a_net = a
            .feedback_summary
            .as_ref()
            .map_or(0i64, |fb| fb.helped as i64 - fb.hurt as i64);
        let b_net = b
            .feedback_summary
            .as_ref()
            .map_or(0i64, |fb| fb.helped as i64 - fb.hurt as i64);
        a_hurt
            .cmp(&b_hurt)
            .then_with(|| b_net.cmp(&a_net))
            .then_with(|| a.id.cmp(&b.id))
    });
    // Prioritize first occurrence of each distinct (scope, body) ahead of repetitious copies
    // so repeated guidance cannot crowd out distinct applicable entries or conflicts under
    // bounded output limits (#2493 / #2523) while keeping budget-fill determinism intact.
    let mut seen_distinct_bodies: BTreeSet<(String, String)> = BTreeSet::new();
    let mut primary_distinct: Vec<KnowledgeContextRecord> = Vec::new();
    let mut repetitious_tail: Vec<KnowledgeContextRecord> = Vec::new();
    for mut record in remaining_records {
        let body_key = (
            canonical_conflict_scope(&record.scope).to_string(),
            record.excerpt.trim().to_ascii_lowercase(),
        );
        if seen_distinct_bodies.insert(body_key) {
            primary_distinct.push(record);
        } else {
            push_unique(&mut record.reasons, "repetitious_guidance_deprioritized");
            repetitious_tail.push(record);
        }
    }
    let ordered_records = primary_distinct.into_iter().chain(repetitious_tail);
    for mut record in ordered_records {
        let excluded = if record.status == "disputed" || conflict_ids.contains(&record.id) {
            Some("unresolved_conflict")
        } else if record
            .feedback_summary
            .as_ref()
            .is_some_and(|fb| fb.hurt >= 2 && fb.hurt > fb.helped)
        {
            Some("negative_retrieval_bias")
        } else if record.id.len() > 256
            || record.title.len() > 512
            || record.provenance.iter().map(String::len).sum::<usize>() > 1024
        {
            Some("metadata_budget_exceeded")
        } else if [&record.id, &record.title, &record.excerpt]
            .into_iter()
            .chain(record.provenance.iter())
            .any(|text| crate::core::gatekeeper::contains_secret_material(text))
        {
            Some("credential_material")
        } else if record.provenance.is_empty() {
            Some("unavailable_provenance")
        } else if record
            .provenance
            .iter()
            .any(|source| !is_valid_provenance(source))
        {
            Some("malformed_provenance")
        } else {
            None
        };
        if let Some(reason) = excluded {
            *packet.excluded.entry(reason.into()).or_default() += 1;
            continue;
        }
        let attested_sources = write_attestations.get(&record.id);
        for source in &record.provenance {
            if let Some(file) = source.strip_prefix("file:") {
                let file = file.split('#').next().unwrap_or("");
                let observed = observe_source(repo_root, file);
                if observed == "unavailable" {
                    record.freshness = "source_unavailable".into();
                    push_unique(&mut record.temporal.uncertainty_flags, "source_unavailable");
                } else if let Some(attested_sha) = attested_sources.and_then(|map| map.get(source))
                {
                    record.provenance_class = "write_time_source_attested".into();
                    if record.temporal.source_revision.is_none() {
                        record.temporal.source_revision = Some(attested_sha.clone());
                    }
                    if attested_sha == &observed {
                        if record.freshness == "not_captured_at_write" {
                            record.freshness = "source_attested_current".into();
                        }
                    } else {
                        record.freshness = "source_changed_since_write".into();
                        push_unique(
                            &mut record.reasons,
                            "source_file_modified_since_attestation",
                        );
                        push_unique(
                            &mut record.temporal.uncertainty_flags,
                            "source_revision_mismatch",
                        );
                    }
                } else if let Some(ref pinned_rev) = record.temporal.source_revision
                    && pinned_rev.starts_with("sha256:")
                    && pinned_rev != &observed
                {
                    record.freshness = "source_changed_since_write".into();
                    push_unique(
                        &mut record.reasons,
                        "source_file_modified_since_attestation",
                    );
                    push_unique(
                        &mut record.temporal.uncertainty_flags,
                        "source_revision_mismatch",
                    );
                }
                record.source_observation.insert(source.clone(), observed);
            }
        }
        let words: BTreeSet<_> = format!("{} {}", record.title, record.excerpt)
            .split(|c: char| !c.is_alphanumeric())
            .map(str::to_lowercase)
            .collect();
        if has_no_searchable_terms || (!terms.is_empty() && terms.is_disjoint(&words)) {
            *packet.excluded.entry("irrelevant".into()).or_default() += 1;
            continue;
        }
        // Unversioned provenance is visible; current file bytes cannot establish
        // what was present when an older assertion was recorded.
        if record.provenance.iter().any(|source| {
            source.starts_with("file:")
                && !repo_root
                    .join(
                        source
                            .trim_start_matches("file:")
                            .split('#')
                            .next()
                            .unwrap_or(""),
                    )
                    .is_file()
        }) {
            record.freshness = "source_unavailable".into();
        }
        record.excerpt = record
            .excerpt
            .chars()
            .scan(0usize, |bytes, ch| {
                *bytes += ch.len_utf8();
                (*bytes <= 512).then_some(ch)
            })
            .collect();
        if packet.records.len() >= 8 || packet.content_bytes + record.excerpt.len() > 4096 {
            *packet
                .excluded
                .entry("output_budget_exceeded".into())
                .or_default() += 1;
            continue;
        }
        packet.content_bytes += record.excerpt.len();
        packet.records.push(record);
    }

    // Surface bounded historical/revoked/dispute references matching the query.
    if !has_no_searchable_terms {
        historical_refs_raw.sort_by(|(a, _), (b, _)| {
            a.id.cmp(&b.id)
                .then_with(|| a.relation.cmp(&b.relation))
                .then_with(|| a.status.cmp(&b.status))
        });
        let mut seen_refs = BTreeSet::new();
        for (href, searchable) in historical_refs_raw {
            if !terms.is_empty() {
                let words: BTreeSet<_> = searchable
                    .split(|c: char| !c.is_alphanumeric())
                    .map(str::to_lowercase)
                    .collect();
                if terms.is_disjoint(&words) {
                    continue;
                }
            }
            if !seen_refs.insert((href.id.clone(), href.relation.clone())) {
                continue;
            }
            if packet.historical_references.len() >= 16 {
                *packet
                    .excluded
                    .entry("historical_references_budget".into())
                    .or_default() += 1;
                break;
            }
            packet.historical_references.push(href);
        }
    }

    if !packet.conflicts.is_empty() {
        packet.status = "unresolved_conflict".into();
    } else if !packet.records.is_empty() {
        packet.status = "advisory_knowledge_selected".into();
    }
    packet.source_hash = format!("{:x}", Sha256::digest(context_json(&packet)?));
    Ok(packet)
}

fn observe_source(repo_root: &Path, relative: &str) -> String {
    if relative.is_empty()
        || !Path::new(relative)
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
    {
        return "unavailable".into();
    }
    let observed = (|| {
        let root = repo_root.canonicalize().ok()?;
        let file = root.join(relative).canonicalize().ok()?;
        if !file.starts_with(&root) || !file.is_file() || file.metadata().ok()?.len() > 1024 * 1024
        {
            return None;
        }
        Some(format!(
            "sha256:{:x}",
            Sha256::digest(std::fs::read(file).ok()?)
        ))
    })();
    observed.unwrap_or_else(|| "unavailable".into())
}

type WriteAttestationMap = BTreeMap<String, BTreeMap<String, String>>;
type FeedbackSummaryMap = BTreeMap<String, KnowledgeFeedbackSummary>;

#[derive(Debug, Clone)]
struct WriteAttestationMeta {
    seq: u64,
    event_id: String,
    observed_at: String,
    observed_source_sha256: Option<String>,
}

#[derive(Debug, Clone)]
struct TemporalAssertionMeta {
    seq: u64,
    event_id: String,
    event_time: Option<String>,
    observed_at: Option<String>,
    source_revision: Option<String>,
    decision_effective_at: Option<String>,
    decision_revoked_at: Option<String>,
    repository: Option<String>,
    task_revision: Option<i64>,
    custody_generation: Option<i64>,
    claim_evolution: Option<ClaimEvolutionKind>,
    claim_identity: Option<String>,
    actor_trust: Option<String>,
}

#[derive(Debug, Clone)]
struct DecisionRevocationMeta {
    decision_revoked_at: String,
}

#[derive(Debug, Default)]
struct KnowledgeEventProjections {
    attestations: WriteAttestationMap,
    attestation_meta: BTreeMap<String, WriteAttestationMeta>,
    temporal_assertions: BTreeMap<String, TemporalAssertionMeta>,
    decision_revocations: BTreeMap<String, DecisionRevocationMeta>,
    feedback: FeedbackSummaryMap,
    unattributed_feedback: KnowledgeFeedbackSummary,
}

fn is_valid_feedback_outcome(outcome: &str) -> bool {
    matches!(outcome, "helped" | "neutral" | "hurt" | "unknown")
}

fn is_wildcard_feedback_id(id: &str) -> bool {
    let trimmed = id.trim();
    trimmed.is_empty() || trimmed == "*" || trimmed.eq_ignore_ascii_case("all")
}

/// Unified retrieval feedback attribution rule shared across `resolve_context`
/// and `resolve_applicable_lessons` (#2493):
/// - Empty or ambiguous `used_ids` NEVER falls back to `returned_ids`; it stays
///   unattributed at the individual entry level and is recorded in `unattributed`.
/// - Repeated IDs within a single event are deduplicated and counted once.
/// - Out-of-result IDs (absent from non-empty `returned_ids`) are ignored.
/// - Explicit per-item ratings (`item_ratings`) are attributed per item and
///   preserved separately without double-counting against the event outcome.
/// - Multi-item `used_ids` without explicit `item_ratings` stays unattributed
///   to avoid blaming/crediting individual entries ambiguously.
fn apply_retrieval_feedback_event(
    effective_type: &str,
    val: &serde_json::Value,
    by_entry: &mut FeedbackSummaryMap,
    unattributed: &mut KnowledgeFeedbackSummary,
) {
    if matches!(
        effective_type,
        "knowledge.write_attestation"
            | "knowledge.temporal_assertion"
            | "knowledge.decision_revoked"
            | "knowledge.promotion"
            | "knowledge.add"
            | "knowledge.update"
            | "knowledge.supersede"
    ) {
        return;
    }

    let outcome_opt = val
        .get("outcome")
        .and_then(serde_json::Value::as_str)
        .filter(|o| is_valid_feedback_outcome(o));
    let item_ratings_obj = val
        .get("item_ratings")
        .and_then(serde_json::Value::as_object);
    let has_feedback_shape = item_ratings_obj.is_some()
        || (outcome_opt.is_some()
            && (val.get("used_ids").is_some() || val.get("returned_ids").is_some()));
    if !has_feedback_shape {
        return;
    }

    let returned_set: Option<BTreeSet<&str>> = val
        .get("returned_ids")
        .and_then(serde_json::Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|id| !is_wildcard_feedback_id(id))
                .collect::<BTreeSet<_>>()
        })
        .filter(|set| !set.is_empty());

    let in_result_set =
        |id: &str| -> bool { returned_set.as_ref().is_none_or(|set| set.contains(id)) };

    let mut explicitly_rated: BTreeSet<String> = BTreeSet::new();
    if let Some(ratings) = item_ratings_obj {
        for (raw_id, rating_val) in ratings {
            let id = raw_id.trim();
            if is_wildcard_feedback_id(id) || !in_result_set(id) {
                continue;
            }
            let Some(rating) = rating_val.as_str().filter(|o| is_valid_feedback_outcome(o)) else {
                continue;
            };
            explicitly_rated.insert(id.to_string());
            let summary = by_entry.entry(id.to_string()).or_default();
            summary.record(rating);
            summary
                .explicit_item_ratings
                .get_or_insert_with(ExplicitItemFeedbackSummary::default)
                .record(rating);
        }
    }

    if let Some(outcome) = outcome_opt {
        let mut ambiguous_wildcard = false;
        let mut all_in_result_used: BTreeSet<String> = BTreeSet::new();
        if let Some(used_arr) = val.get("used_ids").and_then(serde_json::Value::as_array) {
            for id_val in used_arr {
                let Some(raw_id) = id_val.as_str() else {
                    continue;
                };
                let id = raw_id.trim();
                if id == "*" || id.eq_ignore_ascii_case("all") {
                    ambiguous_wildcard = true;
                    continue;
                }
                if id.is_empty() || !in_result_set(id) {
                    continue;
                }
                all_in_result_used.insert(id.to_string());
            }
        }

        if !ambiguous_wildcard && all_in_result_used.len() == 1 {
            let target_id = all_in_result_used
                .into_iter()
                .next()
                .expect("single used id");
            if !explicitly_rated.contains(&target_id) {
                by_entry.entry(target_id).or_default().record(outcome);
            }
        } else if explicitly_rated.is_empty() {
            unattributed.record(outcome);
        }
    }
}

fn authoritative_repo_memoria(
    store: &Store,
    repo_root: Option<&Path>,
) -> Result<Option<crate::plugins::memoria_bridge::RepoMemoriaStore>, error::DecapodError> {
    if DbBroker::new(&store.root).is_memoria_backed()
        || repo_root.is_some_and(crate::core::state_runtime::is_memoria_backed_project)
    {
        return Ok(None);
    }
    let resolved_root = repo_root
        .map(Path::to_path_buf)
        .or_else(|| crate::plugins::memoria_bridge::repo_root_from_store(store));
    let Some(root) = resolved_root else {
        return Ok(None);
    };
    if !crate::plugins::memoria_bridge::RepoMemoriaStore::is_authoritative_for_repo(&root)? {
        return Ok(None);
    }
    let memoria_dir = root.join(".decapod").join("memoria");
    let repo_store =
        crate::plugins::memoria_bridge::RepoMemoriaStore::open_at(&root, &memoria_dir)?;
    Ok(Some(repo_store))
}

fn apply_knowledge_event_to_projections(
    out: &mut KnowledgeEventProjections,
    seq: u64,
    event_id: &str,
    ts: &str,
    effective_type: &str,
    val: &serde_json::Value,
) {
    if effective_type == "knowledge.write_attestation" {
        if let (Some(entry_id), Some(prov), Some(sha)) = (
            val.get("entry_id").and_then(serde_json::Value::as_str),
            val.get("provenance").and_then(serde_json::Value::as_str),
            val.get("observed_source_sha256")
                .and_then(serde_json::Value::as_str),
        ) {
            if sha != "unavailable" {
                out.attestations
                    .entry(entry_id.to_string())
                    .or_default()
                    .insert(prov.to_string(), sha.to_string());
            }
            out.attestation_meta.insert(
                entry_id.to_string(),
                WriteAttestationMeta {
                    seq,
                    event_id: event_id.to_string(),
                    observed_at: ts.to_string(),
                    observed_source_sha256: (sha != "unavailable").then(|| sha.to_string()),
                },
            );
        }
        return;
    }
    if effective_type == "knowledge.temporal_assertion" {
        if let Some(entry_id) = val.get("entry_id").and_then(serde_json::Value::as_str) {
            let claim_evolution = val
                .get("claim_evolution")
                .and_then(serde_json::Value::as_str)
                .map(|s| parse_claim_evolution(Some(s), false));
            out.temporal_assertions.insert(
                entry_id.to_string(),
                TemporalAssertionMeta {
                    seq,
                    event_id: event_id.to_string(),
                    event_time: val
                        .get("event_time")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string),
                    observed_at: val
                        .get("observed_at")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string),
                    source_revision: val
                        .get("source_revision")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string),
                    decision_effective_at: val
                        .get("decision_effective_at")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string),
                    decision_revoked_at: val
                        .get("decision_revoked_at")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string),
                    repository: val
                        .get("repository")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string),
                    task_revision: val.get("task_revision").and_then(serde_json::Value::as_i64),
                    custody_generation: val
                        .get("custody_generation")
                        .and_then(serde_json::Value::as_i64),
                    claim_evolution,
                    claim_identity: val
                        .get("claim_identity")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string),
                    actor_trust: val
                        .get("actor_trust")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string),
                },
            );
        }
        return;
    }
    if effective_type == "knowledge.decision_revoked" {
        if let (Some(entry_id), Some(revoked_at)) = (
            val.get("entry_id").and_then(serde_json::Value::as_str),
            val.get("decision_revoked_at")
                .and_then(serde_json::Value::as_str),
        ) {
            out.decision_revocations.insert(
                entry_id.to_string(),
                DecisionRevocationMeta {
                    decision_revoked_at: revoked_at.to_string(),
                },
            );
        }
        return;
    }
    apply_retrieval_feedback_event(
        effective_type,
        val,
        &mut out.feedback,
        &mut out.unattributed_feedback,
    );
}

fn read_knowledge_event_projections_on_conn(
    conn: &crate::core::db::Connection,
) -> Result<KnowledgeEventProjections, error::DecapodError> {
    let mut out = KnowledgeEventProjections::default();
    let mut last_seq = 0u64;
    let mut last_event_id = String::new();
    loop {
        let mut stmt = conn.prepare(
            "SELECT seq, event_id, ts, event_type, actor, subject_kind, subject_id, payload
             FROM events
             WHERE stream = 'knowledge'
               AND (seq > ?1 OR (seq = ?1 AND event_id > ?2))
             ORDER BY seq ASC, event_id ASC
             LIMIT 512",
        )?;
        let rows = stmt.query_map(params![last_seq, last_event_id], |row| {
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
            let Ok(val) = events::reconstruct_stored_payload(
                events::KNOWLEDGE,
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
            let effective_type = if ev_type.is_empty() {
                val.get("event_type")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
            } else {
                ev_type.as_str()
            };
            apply_knowledge_event_to_projections(
                &mut out,
                seq,
                &event_id,
                &ts,
                effective_type,
                &val,
            );
        }
    }
    Ok(out)
}

/// Record separated temporal facets and evolution lineage coordinates for an
/// existing knowledge entry in the canonical `events` stream
/// (`stream = 'knowledge'`) without schema migration (#2051).
pub fn record_temporal_metadata(
    store: &Store,
    entry_id: &str,
    metadata: &KnowledgeTemporalMetadata,
    actor: &str,
) -> Result<String, error::DecapodError> {
    if actor.trim().is_empty() {
        return Err(error::DecapodError::ValidationError(
            "temporal metadata actor cannot be empty".into(),
        ));
    }
    if let Some(ref ts) = metadata.observed_at {
        parse_exact_timestamp(ts)?;
    }
    if let Some(ref ts) = metadata.decision_effective_at {
        parse_exact_timestamp(ts)?;
    }
    if let Some(ref ts) = metadata.decision_revoked_at {
        parse_exact_timestamp(ts)?;
    }
    let event_id = crate::core::ulid::new_ulid();
    let now = now_iso();
    if DbBroker::new(&store.root).is_memoria_backed() {
        use crate::core::state_backend::{AuditDatasetLog, GovernanceAuditRecord};
        let sidecar = crate::core::state_runtime::open_sidecar_for_store(&store.root)?;
        if sidecar.get_advisory_entry(entry_id)?.is_none() {
            return Err(error::DecapodError::NotFound(format!(
                "knowledge entry '{entry_id}' not found"
            )));
        }
        let mut payload = serde_json::json!({
            "event_id": event_id,
            "ts": now,
            "event_type": "knowledge.temporal_assertion",
            "actor": actor,
            "entry_id": entry_id,
        });
        if let Some(obj) = payload.as_object_mut() {
            if let Some(ref v) = metadata.event_time {
                obj.insert("event_time".into(), serde_json::json!(v));
            }
            if let Some(ref v) = metadata.observed_at {
                obj.insert("observed_at".into(), serde_json::json!(v));
            }
            if let Some(ref v) = metadata.source_revision {
                obj.insert("source_revision".into(), serde_json::json!(v));
            }
            if let Some(ref v) = metadata.decision_effective_at {
                obj.insert("decision_effective_at".into(), serde_json::json!(v));
            }
            if let Some(ref v) = metadata.decision_revoked_at {
                obj.insert("decision_revoked_at".into(), serde_json::json!(v));
            }
            if let Some(ref v) = metadata.repository {
                obj.insert("repository".into(), serde_json::json!(v));
            }
            if let Some(v) = metadata.task_revision {
                obj.insert("task_revision".into(), serde_json::json!(v));
            }
            if let Some(v) = metadata.custody_generation {
                obj.insert("custody_generation".into(), serde_json::json!(v));
            }
            if let Some(v) = metadata.claim_evolution {
                obj.insert("claim_evolution".into(), serde_json::json!(v));
            }
            if let Some(ref v) = metadata.claim_identity {
                obj.insert("claim_identity".into(), serde_json::json!(v));
            }
            if let Some(ref v) = metadata.actor_trust {
                obj.insert("actor_trust".into(), serde_json::json!(v));
            }
        }
        let audit = GovernanceAuditRecord {
            stream: "knowledge".to_string(),
            event_id: event_id.clone(),
            actor: actor.to_string(),
            op: "knowledge.temporal_assertion".to_string(),
            subject_id: Some(entry_id.to_string()),
            recorded_at_secs: now_secs_for_state(),
            payload_json: payload.to_string(),
            metadata: BTreeMap::new(),
        };
        let _ = sidecar.append_control_record(&audit)?;
        return Ok(event_id);
    }
    if let Some(memoria) = authoritative_repo_memoria(store, None)? {
        if memoria.get_entry(entry_id)?.is_none() {
            return Err(error::DecapodError::NotFound(format!(
                "knowledge entry '{entry_id}' not found"
            )));
        }
        let mut payload = serde_json::json!({
            "event_id": event_id,
            "ts": now,
            "event_type": "knowledge.temporal_assertion",
            "actor": actor,
            "entry_id": entry_id,
        });
        if let Some(obj) = payload.as_object_mut() {
            if let Some(ref v) = metadata.event_time {
                obj.insert("event_time".into(), serde_json::json!(v));
            }
            if let Some(ref v) = metadata.observed_at {
                obj.insert("observed_at".into(), serde_json::json!(v));
            }
            if let Some(ref v) = metadata.source_revision {
                obj.insert("source_revision".into(), serde_json::json!(v));
            }
            if let Some(ref v) = metadata.decision_effective_at {
                obj.insert("decision_effective_at".into(), serde_json::json!(v));
            }
            if let Some(ref v) = metadata.decision_revoked_at {
                obj.insert("decision_revoked_at".into(), serde_json::json!(v));
            }
            if let Some(ref v) = metadata.repository {
                obj.insert("repository".into(), serde_json::json!(v));
            }
            if let Some(v) = metadata.task_revision {
                obj.insert("task_revision".into(), serde_json::json!(v));
            }
            if let Some(v) = metadata.custody_generation {
                obj.insert("custody_generation".into(), serde_json::json!(v));
            }
            if let Some(v) = metadata.claim_evolution {
                obj.insert("claim_evolution".into(), serde_json::json!(v));
            }
            if let Some(ref v) = metadata.claim_identity {
                obj.insert("claim_identity".into(), serde_json::json!(v));
            }
            if let Some(ref v) = metadata.actor_trust {
                obj.insert("actor_trust".into(), serde_json::json!(v));
            }
        }
        memoria.append_event_authoritative(
            crate::plugins::memoria_bridge::MemoriaKnowledgeEvent {
                event_id: event_id.clone(),
                ts: now,
                event_type: "knowledge.temporal_assertion".into(),
                actor: actor.to_string(),
                subject_kind: Some("knowledge".into()),
                subject_id: Some(entry_id.to_string()),
                payload,
                post_cutover_write: true,
            },
        )?;
        return Ok(event_id);
    }
    let broker = DbBroker::new(&store.root);
    let db_path = knowledge_db_path(&store.root);
    broker.with_transaction(
        &db_path,
        actor,
        None,
        "knowledge.temporal_assertion",
        |conn| {
            if read_knowledge_on_conn(conn, entry_id)?.is_none() {
                return Err(error::DecapodError::NotFound(format!(
                    "knowledge entry '{entry_id}' not found"
                )));
            }
            let mut payload = serde_json::json!({
                "event_id": event_id,
                "ts": now,
                "event_type": "knowledge.temporal_assertion",
                "actor": actor,
                "entry_id": entry_id,
            });
            if let Some(obj) = payload.as_object_mut() {
                if let Some(ref v) = metadata.event_time {
                    obj.insert("event_time".into(), serde_json::json!(v));
                }
                if let Some(ref v) = metadata.observed_at {
                    obj.insert("observed_at".into(), serde_json::json!(v));
                }
                if let Some(ref v) = metadata.source_revision {
                    obj.insert("source_revision".into(), serde_json::json!(v));
                }
                if let Some(ref v) = metadata.decision_effective_at {
                    obj.insert("decision_effective_at".into(), serde_json::json!(v));
                }
                if let Some(ref v) = metadata.decision_revoked_at {
                    obj.insert("decision_revoked_at".into(), serde_json::json!(v));
                }
                if let Some(ref v) = metadata.repository {
                    obj.insert("repository".into(), serde_json::json!(v));
                }
                if let Some(v) = metadata.task_revision {
                    obj.insert("task_revision".into(), serde_json::json!(v));
                }
                if let Some(v) = metadata.custody_generation {
                    obj.insert("custody_generation".into(), serde_json::json!(v));
                }
                if let Some(v) = metadata.claim_evolution {
                    obj.insert("claim_evolution".into(), serde_json::json!(v));
                }
                if let Some(ref v) = metadata.claim_identity {
                    obj.insert("claim_identity".into(), serde_json::json!(v));
                }
                if let Some(ref v) = metadata.actor_trust {
                    obj.insert("actor_trust".into(), serde_json::json!(v));
                }
            }
            events::append_on_conn(conn, events::KNOWLEDGE, &payload)?;
            Ok(())
        },
    )?;
    Ok(event_id)
}

/// Revoke an authorized knowledge decision at an explicit `decision_revoked_at`
/// boundary while preserving the historical record for point-in-time `as_of`
/// audit (#2051).
pub fn revoke_knowledge_decision(
    store: &Store,
    entry_id: &str,
    revoked_at: Option<&str>,
    actor: &str,
    reason: &str,
) -> Result<String, error::DecapodError> {
    if actor.trim().is_empty() {
        return Err(error::DecapodError::ValidationError(
            "revocation actor cannot be empty".into(),
        ));
    }
    let now = now_iso();
    let effective_revoked_at = match revoked_at {
        Some(ts) => {
            parse_exact_timestamp(ts)?;
            ts.to_string()
        }
        None => now.clone(),
    };
    let event_id = crate::core::ulid::new_ulid();
    if DbBroker::new(&store.root).is_memoria_backed() {
        use crate::core::state_backend::{
            AdvisoryKnowledgeInput, AdvisoryKnowledgeMetadata, AuditDatasetLog,
            GovernanceAuditRecord,
        };
        let sidecar = crate::core::state_runtime::open_sidecar_for_store(&store.root)?;
        let existing = sidecar.get_advisory_entry(entry_id)?.ok_or_else(|| {
            error::DecapodError::NotFound(format!("knowledge entry '{entry_id}' not found"))
        })?;
        if !matches!(existing.status.as_str(), "active" | "disputed") {
            return Err(error::DecapodError::ValidationError(format!(
                "cannot revoke knowledge entry '{entry_id}' with status '{}'",
                existing.status
            )));
        }
        let now_secs = now_secs_for_state();
        let push_to_remote = sidecar.remote_name().is_some();
        let dep_input = AdvisoryKnowledgeInput {
            writer_id: actor.to_string(),
            title: existing.title.clone(),
            body: existing.body.clone(),
            source: existing.source.clone(),
            tags: existing.tags.clone(),
            edges: Vec::new(),
            event_time_secs: now_secs,
        };
        let dep_meta = AdvisoryKnowledgeMetadata {
            id: Some(
                existing
                    .entry_id
                    .clone()
                    .unwrap_or_else(|| existing.record_id.clone()),
            ),
            scope: existing.scope.clone(),
            merge_key: existing.merge_key.clone(),
            supersedes_id: existing.supersedes_id.clone(),
            status: "deprecated".to_string(),
            ttl_policy: existing.ttl_policy.clone(),
            expires_ts: existing.expires_ts.clone(),
            claim_id: existing.claim_id.clone(),
        };
        let _ = sidecar.capture_advisory_with_metadata(&dep_input, &dep_meta, push_to_remote)?;
        let payload = serde_json::json!({
            "event_id": event_id,
            "ts": now,
            "event_type": "knowledge.decision_revoked",
            "actor": actor,
            "entry_id": entry_id,
            "decision_revoked_at": effective_revoked_at,
            "authorized_by": actor,
            "reason": reason,
        });
        let audit = GovernanceAuditRecord {
            stream: "knowledge".to_string(),
            event_id: event_id.clone(),
            actor: actor.to_string(),
            op: "knowledge.decision_revoked".to_string(),
            subject_id: Some(entry_id.to_string()),
            recorded_at_secs: now_secs,
            payload_json: payload.to_string(),
            metadata: BTreeMap::from([("decision_revoked_at".to_string(), effective_revoked_at)]),
        };
        let _ = sidecar.append_control_record(&audit)?;
        return Ok(event_id);
    }
    if let Some(memoria) = authoritative_repo_memoria(store, None)? {
        let existing = memoria.get_entry(entry_id)?.ok_or_else(|| {
            error::DecapodError::NotFound(format!("knowledge entry '{entry_id}' not found"))
        })?;
        if !matches!(existing.status.as_str(), "active" | "disputed") {
            return Err(error::DecapodError::ValidationError(format!(
                "cannot revoke knowledge entry '{entry_id}' with status '{}'",
                existing.status
            )));
        }
        memoria.revoke_entry_authoritative(entry_id, actor, reason, &effective_revoked_at)?;
        return Ok(event_id);
    }
    let broker = DbBroker::new(&store.root);
    let db_path = knowledge_db_path(&store.root);
    broker.with_transaction(
        &db_path,
        actor,
        None,
        "knowledge.decision_revoked",
        |conn| {
            let existing = read_knowledge_on_conn(conn, entry_id)?.ok_or_else(|| {
                error::DecapodError::NotFound(format!("knowledge entry '{entry_id}' not found"))
            })?;
            if !matches!(existing.status.as_str(), "active" | "disputed") {
                return Err(error::DecapodError::ValidationError(format!(
                    "cannot revoke knowledge entry '{entry_id}' with status '{}'",
                    existing.status
                )));
            }
            conn.execute(
                "UPDATE knowledge SET status = 'deprecated', updated_at = ?2 WHERE id = ?1",
                params![entry_id, now],
            )?;
            events::append_on_conn(
                conn,
                events::KNOWLEDGE,
                &serde_json::json!({
                    "event_id": event_id,
                    "ts": now,
                    "event_type": "knowledge.decision_revoked",
                    "actor": actor,
                    "entry_id": entry_id,
                    "decision_revoked_at": effective_revoked_at,
                    "authorized_by": actor,
                    "reason": reason,
                }),
            )?;
            Ok(())
        },
    )?;
    Ok(event_id)
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct KnowledgeEntry {
    pub id: String,
    pub title: String,
    pub content: String,
    pub provenance: String,
    pub claim_id: Option<String>,
    pub merge_key: Option<String>,
    pub status: String,
    pub ttl_policy: String,
    pub expires_ts: Option<String>,
    pub supersedes_id: Option<String>,
    pub created_at: String,
    pub updated_at: Option<String>,
    pub recency_score: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum KnowledgeConflictPolicy {
    Merge,
    Supersede,
    Reject,
}

#[derive(Debug, Clone)]
pub struct AddKnowledgeParams<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub content: &'a str,
    pub provenance: &'a str,
    pub claim_id: Option<&'a str>,
    pub merge_key: Option<&'a str>,
    pub conflict_policy: KnowledgeConflictPolicy,
    pub status: &'a str,
    pub ttl_policy: &'a str,
    pub expires_ts: Option<&'a str>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct AddKnowledgeResult {
    pub id: String,
    pub action: String,
    pub superseded_ids: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct SearchOptions<'a> {
    pub as_of: Option<&'a str>,
    pub window_days: Option<u32>,
    pub rank: &'a str,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct RetrievalFeedbackResult {
    pub event_id: String,
    pub file: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct DecayResult {
    pub as_of: String,
    pub policy: String,
    pub dry_run: bool,
    pub stale_ids: Vec<String>,
    pub event_id: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct KnowledgePromotionEvent {
    pub event_id: String,
    pub ts: String,
    pub source_entry_id: String,
    pub target_class: String,
    pub evidence_refs: Vec<String>,
    pub approved_by: String,
    pub actor: String,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct KnowledgePromotionEventInput<'a> {
    pub source_entry_id: &'a str,
    pub evidence_refs: &'a [String],
    pub approved_by: &'a str,
    pub actor: &'a str,
    pub reason: &'a str,
}

pub fn parse_conflict_policy(value: &str) -> Result<KnowledgeConflictPolicy, error::DecapodError> {
    match value {
        "merge" => Ok(KnowledgeConflictPolicy::Merge),
        "supersede" => Ok(KnowledgeConflictPolicy::Supersede),
        "reject" => Ok(KnowledgeConflictPolicy::Reject),
        other => Err(error::DecapodError::ValidationError(format!(
            "Invalid conflict policy '{other}'. Expected merge|supersede|reject"
        ))),
    }
}

pub fn knowledge_db_path(root: &Path) -> PathBuf {
    root.join(crate::core::schemas::LOCAL_DB_NAME)
}

pub fn add_knowledge(
    store: &Store,
    args: AddKnowledgeParams<'_>,
) -> Result<AddKnowledgeResult, error::DecapodError> {
    add_scoped_knowledge(store, args, "root")
}

/// Add a scoped knowledge entry and bind an append-only write-time source
/// attestation event (`knowledge.write_attestation`) for `file:` provenance
/// against `repo_root` so later `resolve_context` calls can distinguish
/// `source_attested_current` from `source_changed_since_write` (#657).
pub fn add_attested_knowledge(
    store: &Store,
    repo_root: &Path,
    args: AddKnowledgeParams<'_>,
    scope: &str,
) -> Result<AddKnowledgeResult, error::DecapodError> {
    let result = add_scoped_knowledge(store, args.clone(), scope)?;
    let observed_source_sha256 = if let Some(file) = args.provenance.strip_prefix("file:") {
        observe_source(repo_root, file.split('#').next().unwrap_or(""))
    } else {
        "unavailable".to_string()
    };
    let content_sha256 = format!("sha256:{:x}", Sha256::digest(args.content.as_bytes()));
    let att_event_id = crate::core::ulid::new_ulid();
    let att_ts = now_iso();
    let att_payload = serde_json::json!({
        "event_id": att_event_id,
        "ts": att_ts,
        "event_type": "knowledge.write_attestation",
        "entry_id": result.id,
        "scope": scope,
        "provenance": args.provenance,
        "content_sha256": content_sha256,
        "observed_source_sha256": observed_source_sha256,
    });
    if DbBroker::new(&store.root).is_memoria_backed()
        || crate::core::state_runtime::is_memoria_backed_project(repo_root)
    {
        use crate::core::state_backend::{AuditDatasetLog, GovernanceAuditRecord};
        let sidecar = crate::core::state_runtime::open_sidecar_for_project(repo_root)?;
        let audit = GovernanceAuditRecord {
            stream: "knowledge".to_string(),
            event_id: att_event_id,
            actor: current_actor_for_state(),
            op: "knowledge.write_attestation".to_string(),
            subject_id: Some(result.id.clone()),
            recorded_at_secs: now_secs_for_state(),
            payload_json: att_payload.to_string(),
            metadata: BTreeMap::new(),
        };
        let _ = sidecar.append_control_record(&audit)?;
    } else if let Some(memoria) = authoritative_repo_memoria(store, Some(repo_root))? {
        memoria.append_event_authoritative(
            crate::plugins::memoria_bridge::MemoriaKnowledgeEvent {
                event_id: att_event_id,
                ts: att_ts,
                event_type: "knowledge.write_attestation".into(),
                actor: "decapod".into(),
                subject_kind: Some("knowledge".into()),
                subject_id: Some(result.id.clone()),
                payload: att_payload,
                post_cutover_write: true,
            },
        )?;
    } else {
        events::append(&store.root, events::KNOWLEDGE, &att_payload)?;
    }
    Ok(result)
}

fn canonical_conflict_scope(scope: &str) -> &str {
    match scope {
        "root" | "repo" => "repo_wide",
        other => other,
    }
}

fn is_valid_provenance(provenance: &str) -> bool {
    if provenance
        .chars()
        .any(|c| c.is_control() || c.is_whitespace())
    {
        return false;
    }
    use fancy_regex::Regex;
    let prov_re = Regex::new(
        r"^(file:[^#]+(#L\d+(-L\d+)?)?|url:[^ ]+|cmd:[^ ]+|commit:[a-f0-9]+|event:[A-Z0-9_]+)$",
    )
    .unwrap();
    if !prov_re.is_match(provenance).unwrap_or(false) {
        return false;
    }
    if let Some(url) = provenance.strip_prefix("url:") {
        return url.starts_with("https://")
            || url.starts_with("http://127.0.0.1")
            || url.starts_with("http://localhost");
    }
    if let Some(file) = provenance.strip_prefix("file:") {
        let rel = file.split('#').next().unwrap_or("");
        return !rel.is_empty()
            && Path::new(rel)
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_)));
    }
    true
}

/// Scope is an applicability label, never an authorization or promotion claim.
pub fn add_scoped_knowledge(
    store: &Store,
    args: AddKnowledgeParams<'_>,
    scope: &str,
) -> Result<AddKnowledgeResult, error::DecapodError> {
    add_scoped_knowledge_inner(store, args, scope, None, None)
}

/// Add a scoped knowledge entry bound to an observed current entry ID (`expected_supersedes_id`) (#2126).
pub fn add_scoped_knowledge_conditional(
    store: &Store,
    args: AddKnowledgeParams<'_>,
    scope: &str,
    expected_supersedes_id: Option<&str>,
) -> Result<AddKnowledgeResult, error::DecapodError> {
    add_scoped_knowledge_inner(store, args, scope, None, expected_supersedes_id)
}

/// Explicitly record a corrected knowledge entry that supersedes `target_id`
/// in the same transaction, even without a shared `merge_key` (#657).
pub fn supersede_knowledge(
    store: &Store,
    args: AddKnowledgeParams<'_>,
    scope: &str,
    target_id: &str,
) -> Result<AddKnowledgeResult, error::DecapodError> {
    add_scoped_knowledge_inner(store, args, scope, Some(target_id), None)
}

/// Explicitly record a corrected knowledge entry that supersedes `target_id`,
/// optionally asserting `expected_supersedes_id` inside the transaction (#2126).
pub fn supersede_knowledge_conditional(
    store: &Store,
    args: AddKnowledgeParams<'_>,
    scope: &str,
    target_id: &str,
    expected_supersedes_id: Option<&str>,
) -> Result<AddKnowledgeResult, error::DecapodError> {
    add_scoped_knowledge_inner(store, args, scope, Some(target_id), expected_supersedes_id)
}

/// Add a scoped knowledge entry that supersedes `target_id` and records
/// write-time source attestation (`knowledge.write_attestation`) (#657).
pub fn add_attested_superseding_knowledge(
    store: &Store,
    repo_root: &Path,
    args: AddKnowledgeParams<'_>,
    scope: &str,
    target_id: &str,
) -> Result<AddKnowledgeResult, error::DecapodError> {
    let result = supersede_knowledge(store, args.clone(), scope, target_id)?;
    let observed_source_sha256 = if let Some(file) = args.provenance.strip_prefix("file:") {
        observe_source(repo_root, file.split('#').next().unwrap_or(""))
    } else {
        "unavailable".to_string()
    };
    let content_sha256 = format!("sha256:{:x}", Sha256::digest(args.content.as_bytes()));
    let att_event_id = crate::core::ulid::new_ulid();
    let att_payload = serde_json::json!({
        "event_id": att_event_id,
        "ts": now_iso(),
        "event_type": "knowledge.write_attestation",
        "entry_id": result.id,
        "scope": scope,
        "provenance": args.provenance,
        "content_sha256": content_sha256,
        "observed_source_sha256": observed_source_sha256,
    });
    if DbBroker::new(&store.root).is_memoria_backed()
        || crate::core::state_runtime::is_memoria_backed_project(repo_root)
    {
        use crate::core::state_backend::{AuditDatasetLog, GovernanceAuditRecord};
        let sidecar = crate::core::state_runtime::open_sidecar_for_project(repo_root)?;
        let audit = GovernanceAuditRecord {
            stream: "knowledge".to_string(),
            event_id: att_event_id,
            actor: current_actor_for_state(),
            op: "knowledge.write_attestation".to_string(),
            subject_id: Some(result.id.clone()),
            recorded_at_secs: now_secs_for_state(),
            payload_json: att_payload.to_string(),
            metadata: BTreeMap::new(),
        };
        let _ = sidecar.append_control_record(&audit)?;
    } else {
        events::append(&store.root, events::KNOWLEDGE, &att_payload)?;
    }
    Ok(result)
}

fn add_scoped_knowledge_inner(
    store: &Store,
    args: AddKnowledgeParams<'_>,
    scope: &str,
    supersedes_target: Option<&str>,
    expected_supersedes_id: Option<&str>,
) -> Result<AddKnowledgeResult, error::DecapodError> {
    crate::core::storage_contracts::validate_knowledge_write(
        args.id,
        args.title,
        args.content,
        args.provenance,
        scope,
        args.claim_id,
        args.merge_key,
        args.status,
        args.ttl_policy,
        args.expires_ts,
    )?;
    validate_scope(scope)?;
    if let Some(target_id) = supersedes_target {
        if target_id.trim().is_empty() {
            return Err(error::DecapodError::ValidationError(
                "supersedes target id cannot be empty".into(),
            ));
        }
        if target_id == args.id {
            return Err(error::DecapodError::ValidationError(
                "knowledge entry cannot supersede itself".into(),
            ));
        }
    }
    if let Some(expected_id) = expected_supersedes_id {
        if expected_id.trim().is_empty() {
            return Err(error::DecapodError::ValidationError(
                "expected_supersedes_id cannot be empty".into(),
            ));
        }
        if expected_id == args.id {
            return Err(error::DecapodError::ValidationError(
                "knowledge entry cannot supersede itself".into(),
            ));
        }
        if let Some(target_id) = supersedes_target
            && target_id != expected_id
        {
            return Err(error::DecapodError::ValidationError(format!(
                "CONFLICTING_SUPERSEDES_TARGET: supersedes '{target_id}' does not match expected_supersedes_id '{expected_id}'"
            )));
        }
    }
    if [args.id, args.title, args.content, args.provenance]
        .iter()
        .any(|text| crate::core::gatekeeper::contains_secret_material(text))
    {
        return Err(error::DecapodError::ValidationError(
            "knowledge contains credential material".into(),
        ));
    }
    if !is_valid_provenance(args.provenance) {
        return Err(error::DecapodError::ValidationError(format!(
            "Invalid provenance format: '{}'. Must match scheme (file:|url:|cmd:|commit:|event:)",
            args.provenance
        )));
    }

    if !matches!(
        args.status,
        "active" | "superseded" | "deprecated" | "stale" | "rejected" | "disputed"
    ) {
        return Err(error::DecapodError::ValidationError(format!(
            "Invalid knowledge status '{}'. Expected active|superseded|deprecated|stale|rejected|disputed",
            args.status
        )));
    }

    if !matches!(args.ttl_policy, "ephemeral" | "decay" | "persistent") {
        return Err(error::DecapodError::ValidationError(format!(
            "Invalid ttl_policy '{}'. Expected ephemeral|decay|persistent",
            args.ttl_policy
        )));
    }

    if let Some(expires_ts) = args.expires_ts {
        parse_epoch_z(expires_ts)?;
    }

    if DbBroker::new(&store.root).is_memoria_backed() {
        return add_scoped_knowledge_state(
            store,
            args,
            scope,
            supersedes_target,
            expected_supersedes_id,
        );
    }

    if let Some(memoria) = authoritative_repo_memoria(store, None)? {
        let now = now_iso();
        let mat = memoria.materialize_state()?;
        let mut superseded_ids = Vec::new();
        let mut action = "inserted".to_string();

        if let Some(expected_id) = expected_supersedes_id
            && !mat.entries.contains_key(expected_id)
        {
            return Err(error::DecapodError::ValidationError(format!(
                "EXPECTED_SUPERSEDES_NOT_FOUND: expected entry '{expected_id}' not found"
            )));
        }

        if let Some(target_id) = supersedes_target {
            let mut target = mat.entries.get(target_id).cloned().ok_or_else(|| {
                error::DecapodError::NotFound(format!("knowledge entry '{target_id}' not found"))
            })?;
            target.status = "superseded".to_string();
            target.updated_at = Some(now.clone());
            memoria.write_entry_authoritative(target, None)?;
            superseded_ids.push(target_id.to_string());
            action = "superseded".to_string();
        }

        if let Some(existing) = mat.entries.get(args.id) {
            match args.conflict_policy {
                KnowledgeConflictPolicy::Reject => {
                    return Err(error::DecapodError::ValidationError(format!(
                        "knowledge entry '{}' already exists",
                        args.id
                    )));
                }
                KnowledgeConflictPolicy::Merge | KnowledgeConflictPolicy::Supersede => {
                    let ev_id = crate::core::ulid::new_ulid();
                    memoria.append_event_authoritative(
                        crate::plugins::memoria_bridge::MemoriaKnowledgeEvent {
                            event_id: ev_id.clone(),
                            ts: now.clone(),
                            event_type: "knowledge.before_correction".into(),
                            actor: "decapod".into(),
                            subject_kind: Some("knowledge".into()),
                            subject_id: Some(existing.id.clone()),
                            payload: serde_json::json!({
                                "event_id": ev_id,
                                "ts": now,
                                "event_type": "knowledge.before_correction",
                                "entry": existing.to_knowledge_entry(),
                            }),
                            post_cutover_write: true,
                        },
                    )?;
                    action = "merged".to_string();
                }
            }
        }

        let mut rec = crate::plugins::memoria_bridge::MemoriaKnowledgeRecord {
            id: args.id.to_string(),
            title: args.title.to_string(),
            content: args.content.to_string(),
            provenance: args.provenance.to_string(),
            claim_id: args.claim_id.map(str::to_string),
            tags: String::new(),
            created_at: now.clone(),
            updated_at: Some(now),
            dir_path: ".decapod/memoria".to_string(),
            scope: scope.to_string(),
            status: args.status.to_string(),
            merge_key: args.merge_key.unwrap_or("").to_string(),
            supersedes_id: supersedes_target.map(str::to_string),
            ttl_policy: args.ttl_policy.to_string(),
            expires_ts: args.expires_ts.map(str::to_string),
            post_cutover_write: true,
            restricted: false,
            semantic: None,
        };
        rec.restricted = rec.is_restricted_for_git();
        memoria.write_entry_authoritative(rec, None)?;
        return Ok(AddKnowledgeResult {
            id: args.id.to_string(),
            action,
            superseded_ids,
        });
    }

    if is_procedural_entry_id(args.id) {
        let event_id = args.provenance.strip_prefix("event:").ok_or_else(|| {
            error::DecapodError::ValidationError(
                "procedural knowledge entries require provenance in format `event:<promotion_event_id>`"
                    .to_string(),
            )
        })?;
        let event = lookup_promotion_event(store, event_id)?.ok_or_else(|| {
            error::DecapodError::ValidationError(format!(
                "missing promotion firewall event '{event_id}' in decapod.db:events (stream=knowledge)"
            ))
        })?;
        if event.target_class != "procedural" {
            return Err(error::DecapodError::ValidationError(format!(
                "promotion event '{}' target_class is '{}' (expected procedural)",
                event_id, event.target_class
            )));
        }
        if event.evidence_refs.is_empty() {
            return Err(error::DecapodError::ValidationError(format!(
                "promotion event '{event_id}' is missing evidence_refs"
            )));
        }
        if event.approved_by.trim().is_empty() {
            return Err(error::DecapodError::ValidationError(format!(
                "promotion event '{event_id}' is missing approved_by"
            )));
        }
        ensure_promotion_source_active(store, &event.source_entry_id)?;
    }

    let broker = DbBroker::new(&store.root);
    let db_path = knowledge_db_path(&store.root);
    let now = now_iso();

    broker.with_transaction(&db_path, "decapod", None, "knowledge.add", |conn| {
        let mut action = "inserted".to_string();
        let mut effective_id = args.id.to_string();
        let mut superseded_ids = Vec::new();

        let explicit_target = if supersedes_target.is_some() {
            supersedes_target
        } else if args.merge_key.is_none() {
            expected_supersedes_id
        } else {
            None
        };

        if let Some(target_id) = explicit_target {
            let previous = match read_knowledge_on_conn(conn, target_id)? {
                Some(entry) => entry,
                None => {
                    if expected_supersedes_id.is_some() && supersedes_target.is_none() {
                        return Err(error::DecapodError::revision_conflict(
                            target_id,
                            target_id,
                            "none",
                            "expected knowledge entry does not exist; re-read current knowledge before retrying",
                        ));
                    }
                    return Err(error::DecapodError::NotFound(format!(
                        "superseded knowledge entry '{target_id}' not found"
                    )));
                }
            };
            if !matches!(previous.status.as_str(), "active" | "disputed") {
                let successor: Option<String> = conn
                    .query_row(
                        "SELECT id FROM knowledge WHERE supersedes_id = ?1 ORDER BY updated_at DESC LIMIT 1",
                        params![target_id],
                        |row| row.get(0),
                    )
                    .optional()?;
                let observed = successor.unwrap_or_else(|| format!("status:{}", previous.status));
                return Err(error::DecapodError::revision_conflict(
                    target_id,
                    target_id,
                    observed,
                    "re-read current active knowledge entry with `decapod data knowledge search` or `show` before superseding",
                ));
            }
            let updated = conn.execute(
                "UPDATE knowledge SET status = 'superseded', updated_at = ?2 WHERE id = ?1 AND status IN ('active', 'disputed')",
                params![target_id, now],
            )?;
            if updated != 1 {
                return Err(error::DecapodError::revision_conflict(
                    target_id,
                    target_id,
                    "concurrent_update",
                    "re-read current active knowledge entry before superseding",
                ));
            }
            events::append_on_conn(
                conn,
                events::KNOWLEDGE,
                &serde_json::json!({
                    "event_id": crate::core::ulid::new_ulid(),
                    "ts": now,
                    "event_type": "knowledge.before_correction",
                    "entry": previous,
                    "scope": scope,
                    "replacement_id": args.id,
                }),
            )?;
            superseded_ids.push(target_id.to_string());
            conn.execute(
                "INSERT INTO knowledge(id, title, content, provenance, claim_id, tags, created_at, updated_at, dir_path, scope, status, merge_key, supersedes_id, ttl_policy, expires_ts)
                 VALUES(?1, ?2, ?3, ?4, ?5, '', ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                params![
                    args.id,
                    args.title,
                    args.content,
                    args.provenance,
                    args.claim_id,
                    now,
                    now,
                    store.root.to_string_lossy(),
                    scope,
                    args.status,
                    args.merge_key.unwrap_or(""),
                    Some(target_id),
                    args.ttl_policy,
                    args.expires_ts
                ],
            )?;
            action = "superseded".to_string();
        } else if let Some(merge_key) = args.merge_key {
            let existing = conn.query_row(
                "SELECT id FROM knowledge WHERE merge_key = ?1 AND status = 'active' AND scope = ?2",
                params![merge_key, scope],
                |row| row.get::<_, String>(0),
            ).optional()?;

            if let Some(expected_id) = expected_supersedes_id
                && existing.as_deref() != Some(expected_id)
            {
                let observed = existing.as_deref().unwrap_or("none");
                return Err(error::DecapodError::revision_conflict(
                    merge_key,
                    expected_id,
                    observed,
                    "re-read current active knowledge entry for this merge_key and retry with the observed expected_supersedes_id",
                ));
            }

            if let Some(existing_id) = existing {
                let previous = read_knowledge_on_conn(conn, &existing_id)?;
                events::append_on_conn(conn, events::KNOWLEDGE, &serde_json::json!({
                    "event_id": crate::core::ulid::new_ulid(), "ts": now,
                    "event_type": "knowledge.before_correction", "entry": previous,
                    "scope": scope, "replacement_id": args.id,
                }))?;
                match args.conflict_policy {
                    KnowledgeConflictPolicy::Merge => {
                        let updated = conn.execute(
                            "UPDATE knowledge
                             SET title = ?2, content = ?3, provenance = ?4, claim_id = ?5,
                                 ttl_policy = ?6, expires_ts = ?7, updated_at = ?8, status = ?9
                             WHERE id = ?1 AND status = 'active'",
                            params![
                                existing_id,
                                args.title,
                                args.content,
                                args.provenance,
                                args.claim_id,
                                args.ttl_policy,
                                args.expires_ts,
                                now,
                                args.status
                            ],
                        )?;
                        if updated != 1 {
                            return Err(error::DecapodError::revision_conflict(
                                merge_key,
                                &existing_id,
                                "concurrent_update",
                                "re-read current active knowledge entry for this merge_key and retry",
                            ));
                        }
                        action = "merged".to_string();
                        effective_id = existing_id;
                    }
                    KnowledgeConflictPolicy::Supersede => {
                        let updated = conn.execute(
                            "UPDATE knowledge SET status = 'superseded', updated_at = ?2 WHERE id = ?1 AND status = 'active'",
                            params![existing_id, now],
                        )?;
                        if updated != 1 {
                            return Err(error::DecapodError::revision_conflict(
                                merge_key,
                                &existing_id,
                                "concurrent_update",
                                "re-read current active knowledge entry for this merge_key and retry",
                            ));
                        }
                        superseded_ids.push(existing_id.clone());
                        conn.execute(
                            "INSERT INTO knowledge(id, title, content, provenance, claim_id, tags, created_at, updated_at, dir_path, scope, status, merge_key, supersedes_id, ttl_policy, expires_ts)
                             VALUES(?1, ?2, ?3, ?4, ?5, '', ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                            params![
                                args.id,
                                args.title,
                                args.content,
                                args.provenance,
                                args.claim_id,
                                now,
                                now,
                                store.root.to_string_lossy(),
                                scope,
                                args.status,
                                args.merge_key,
                                Some(existing_id),
                                args.ttl_policy,
                                args.expires_ts
                            ],
                        )?;
                        action = "superseded".to_string();
                        effective_id = args.id.to_string();
                    }
                    KnowledgeConflictPolicy::Reject => {
                        return Err(error::DecapodError::ValidationError(
                            "knowledge merge_key conflict: active entry already exists and on_conflict=reject"
                                .to_string(),
                        ));
                    }
                }
            } else {
                conn.execute(
                    "INSERT INTO knowledge(id, title, content, provenance, claim_id, tags, created_at, updated_at, dir_path, scope, status, merge_key, supersedes_id, ttl_policy, expires_ts)
                     VALUES(?1, ?2, ?3, ?4, ?5, '', ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                    params![
                        args.id,
                        args.title,
                        args.content,
                        args.provenance,
                        args.claim_id,
                        now,
                        now,
                        store.root.to_string_lossy(),
                        scope,
                        args.status,
                        args.merge_key,
                        Option::<String>::None,
                        args.ttl_policy,
                        args.expires_ts
                    ],
                )?;
            }
        } else {
            conn.execute(
                "INSERT INTO knowledge(id, title, content, provenance, claim_id, tags, created_at, updated_at, dir_path, scope, status, merge_key, supersedes_id, ttl_policy, expires_ts)
                 VALUES(?1, ?2, ?3, ?4, ?5, '', ?6, ?7, ?8, ?9, ?10, '', ?11, ?12, ?13)",
                params![
                    args.id,
                    args.title,
                    args.content,
                    args.provenance,
                    args.claim_id,
                    now,
                    now,
                    store.root.to_string_lossy(),
                    scope,
                    args.status,
                    Option::<String>::None,
                    args.ttl_policy,
                    args.expires_ts
                ],
            )?;
        }

        Ok(AddKnowledgeResult {
            id: effective_id,
            action,
            superseded_ids,
        })
    })
}

pub fn search_knowledge(
    store: &Store,
    query: &str,
    options: SearchOptions<'_>,
) -> Result<Vec<KnowledgeEntry>, error::DecapodError> {
    let mut rows = if DbBroker::new(&store.root).is_memoria_backed() {
        search_knowledge_state(store, query)?
    } else if let Some(memoria) = authoritative_repo_memoria(store, None)? {
        memoria.search_entries(query)?
    } else {
        let broker = DbBroker::new(&store.root);
        let db_path = knowledge_db_path(&store.root);

        broker.with_conn(&db_path, "decapod", None, "knowledge.search", |conn| {
            let mut stmt = conn.prepare(
                "SELECT id, title, content, provenance, claim_id, created_at, updated_at,
                        status, merge_key, ttl_policy, expires_ts, supersedes_id
                 FROM knowledge
                 WHERE (title LIKE ?1 OR content LIKE ?1 OR provenance LIKE ?1)
                   AND status = 'active' AND scope IN ('root', 'repo') ORDER BY id",
            )?;
            let q = format!("%{query}%");
            let rows = stmt.query_map(params![q], |row| {
                Ok(KnowledgeEntry {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    content: row.get(2)?,
                    provenance: row.get(3)?,
                    claim_id: row.get(4)?,
                    created_at: row.get(5)?,
                    updated_at: row.get(6)?,
                    status: row.get(7)?,
                    merge_key: row.get(8)?,
                    ttl_policy: row.get(9)?,
                    expires_ts: row.get(10)?,
                    supersedes_id: row.get(11)?,
                    recency_score: None,
                })
            })?;

            let mut results = Vec::new();
            for r in rows {
                results.push(r?);
            }
            Ok(results)
        })?
    };

    // Expiry is a read boundary; manual decay is maintenance, not a prerequisite.
    let reference = options
        .as_of
        .map(parse_epoch_z)
        .transpose()?
        .unwrap_or_else(|| {
            crate::core::time::now_epoch_z()
                .trim_end_matches('Z')
                .parse()
                .unwrap_or(0)
        });
    rows.retain(|entry| {
        entry
            .expires_ts
            .as_deref()
            .is_none_or(|ts| parse_epoch_z(ts).is_ok_and(|expiry| expiry > reference))
    });

    // Apply as_of temporal filtering
    if let Some(as_of) = options.as_of {
        let cutoff_secs = parse_epoch_z(as_of)?;
        rows.retain(|e| {
            let created_secs = e
                .created_at
                .trim_end_matches('Z')
                .parse::<u64>()
                .unwrap_or(0);
            created_secs <= cutoff_secs
        });
    }

    // Apply window_days filter relative to as_of or now
    if let Some(window) = options.window_days {
        let ref_secs = if let Some(as_of) = options.as_of {
            parse_epoch_z(as_of).unwrap_or(0)
        } else {
            use std::time::{SystemTime, UNIX_EPOCH};
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
        };
        let min_secs = ref_secs.saturating_sub(u64::from(window) * 86400);
        rows.retain(|e| {
            let created_secs = e
                .created_at
                .trim_end_matches('Z')
                .parse::<u64>()
                .unwrap_or(0);
            created_secs >= min_secs
        });
    }

    // Apply recency scoring
    if options.rank == "recency_decay" {
        let now_secs = reference as f64;
        for entry in &mut rows {
            let created_secs = entry
                .created_at
                .trim_end_matches('Z')
                .parse::<f64>()
                .unwrap_or(0.0);
            let age_days = (now_secs - created_secs).max(0.0) / 86400.0;
            entry.recency_score = Some(1.0 / (1.0 + age_days));
        }
        rows.sort_by(|a, b| {
            b.recency_score
                .unwrap_or(0.0)
                .partial_cmp(&a.recency_score.unwrap_or(0.0))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.id.cmp(&b.id))
        });
    }

    Ok(rows)
}

fn has_glob_metachar(raw: &str) -> bool {
    raw.bytes()
        .any(|b| matches!(b, b'*' | b'?' | b'[' | b']' | b'{' | b'}'))
}

fn normalize_relative_scope_pattern(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 1024
        || trimmed.bytes().any(|b| b == 0 || b < 0x20 || b == 0x7f)
    {
        return Err("touched_path_invalid");
    }
    if has_glob_metachar(trimmed) {
        return Err("touched_path_ambiguous_glob");
    }
    let replaced = trimmed.replace('\\', "/");
    if replaced.starts_with('/')
        || (replaced.len() >= 2
            && replaced.as_bytes()[0].is_ascii_alphabetic()
            && replaced.as_bytes()[1] == b':')
    {
        return Err("touched_path_traversal_or_external");
    }
    let mut parts: Vec<&str> = Vec::new();
    for seg in replaced.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            if parts.pop().is_none() {
                return Err("touched_path_traversal_or_external");
            }
            continue;
        }
        parts.push(seg);
    }
    if parts.is_empty() || parts.len() > 32 {
        return Err("touched_path_invalid");
    }
    Ok(parts.join("/"))
}

fn check_no_symlink_escape(canonical_root: &Path, relative: &str) -> Result<(), &'static str> {
    let mut cursor = canonical_root.to_path_buf();
    for seg in relative.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        cursor.push(seg);
        if let Ok(meta) = std::fs::symlink_metadata(&cursor)
            && meta.file_type().is_symlink()
        {
            let Ok(resolved) = std::fs::canonicalize(&cursor) else {
                return Err("touched_path_symlink_escape");
            };
            if !resolved.starts_with(canonical_root) {
                return Err("touched_path_symlink_escape");
            }
        }
    }
    if let Ok(resolved) = std::fs::canonicalize(canonical_root.join(relative))
        && !resolved.starts_with(canonical_root)
    {
        return Err("touched_path_symlink_escape");
    }
    Ok(())
}

fn normalize_repo_scoped_path(repo_root: &Path, raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 1024
        || trimmed.bytes().any(|b| b == 0 || b < 0x20 || b == 0x7f)
    {
        return Err("touched_path_invalid");
    }
    if has_glob_metachar(trimmed) {
        return Err("touched_path_ambiguous_glob");
    }
    let replaced = trimmed.replace('\\', "/");
    let canonical_root =
        std::fs::canonicalize(repo_root).unwrap_or_else(|_| repo_root.to_path_buf());

    let is_abs = replaced.starts_with('/')
        || (replaced.len() >= 2
            && replaced.as_bytes()[0].is_ascii_alphabetic()
            && replaced.as_bytes()[1] == b':');

    let rel = if is_abs {
        let abs_path = PathBuf::from(&replaced);
        if let Ok(meta) = std::fs::symlink_metadata(&abs_path)
            && meta.file_type().is_symlink()
        {
            let Ok(resolved) = std::fs::canonicalize(&abs_path) else {
                return Err("touched_path_symlink_escape");
            };
            if !resolved.starts_with(&canonical_root) {
                return Err("touched_path_symlink_escape");
            }
        }
        let candidate_abs = std::fs::canonicalize(&abs_path).unwrap_or_else(|_| {
            // Lexically normalize non-existent absolute target (e.g., proposed modification).
            let mut norm = PathBuf::new();
            for comp in abs_path.components() {
                match comp {
                    std::path::Component::ParentDir => {
                        norm.pop();
                    }
                    std::path::Component::CurDir => {}
                    other => norm.push(other.as_os_str()),
                }
            }
            norm
        });
        let stripped = candidate_abs
            .strip_prefix(&canonical_root)
            .or_else(|_| candidate_abs.strip_prefix(repo_root))
            .map_err(|_| "touched_path_traversal_or_external")?;
        let rel_str = stripped.to_string_lossy().replace('\\', "/");
        normalize_relative_scope_pattern(&rel_str)?
    } else {
        // Detect nested cwd strictly inside `repo_root` so paths like `./charge.rs`
        // invoked from `<worktree>/src/billing/checkout` resolve canonically to
        // `src/billing/checkout/charge.rs`.
        let nested_cwd_rel: Option<PathBuf> = std::env::current_dir()
            .ok()
            .and_then(|cwd| std::fs::canonicalize(&cwd).ok().or(Some(cwd)))
            .and_then(|cwd| {
                cwd.strip_prefix(&canonical_root)
                    .or_else(|_| cwd.strip_prefix(repo_root))
                    .ok()
                    .filter(|rel_cwd| !rel_cwd.as_os_str().is_empty())
                    .map(Path::to_path_buf)
            });

        // Pre-check any intermediate symlink before resolving interior `..`.
        if replaced.contains("..") {
            let mut prefix_cursor = canonical_root.clone();
            for seg in replaced.split('/') {
                if seg.is_empty() || seg == "." || seg == ".." {
                    break;
                }
                prefix_cursor.push(seg);
                if let Ok(meta) = std::fs::symlink_metadata(&prefix_cursor)
                    && meta.file_type().is_symlink()
                {
                    let Ok(resolved) = std::fs::canonicalize(&prefix_cursor) else {
                        return Err("touched_path_symlink_escape");
                    };
                    if !resolved.starts_with(&canonical_root) {
                        return Err("touched_path_symlink_escape");
                    }
                }
            }
        }

        let resolved_rel = if let Some(cwd_rel) = nested_cwd_rel {
            let prefer_cwd = replaced.starts_with("./")
                || replaced.starts_with("../")
                || (!canonical_root.join(&replaced).exists()
                    && (canonical_root.join(&cwd_rel).join(&replaced).exists()
                        || canonical_root
                            .join(&cwd_rel)
                            .join(&replaced)
                            .parent()
                            .is_some_and(|p| {
                                p.exists()
                                    && !canonical_root
                                        .join(&replaced)
                                        .parent()
                                        .is_some_and(|rp| rp != canonical_root && rp.exists())
                            })));
            if prefer_cwd {
                let joined = format!(
                    "{}/{}",
                    cwd_rel.to_string_lossy().replace('\\', "/"),
                    replaced
                );
                normalize_relative_scope_pattern(&joined)?
            } else {
                normalize_relative_scope_pattern(&replaced)?
            }
        } else {
            normalize_relative_scope_pattern(&replaced)?
        };
        check_no_symlink_escape(&canonical_root, &resolved_rel)?;
        resolved_rel
    };

    check_no_symlink_escape(&canonical_root, &rel)?;
    validate_scope(&format!("path:{rel}")).map_err(|_| "touched_path_invalid")?;
    Ok(rel)
}

fn canonical_lesson_scope(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 1024
        || trimmed.bytes().any(|b| b == 0 || b < 0x20 || b == 0x7f)
    {
        return Err("touched_path_invalid");
    }
    if has_glob_metachar(trimmed) {
        return Err("touched_path_ambiguous_glob");
    }
    let lowered_raw = trimmed.replace('\\', "/").to_ascii_lowercase();
    let lowered = lowered_raw.strip_prefix("path:").unwrap_or(&lowered_raw);
    if lowered.is_empty() {
        return Err("touched_path_invalid");
    }
    if lowered.contains('/') || lowered.contains('.') {
        normalize_relative_scope_pattern(lowered)
    } else {
        Ok(lowered.to_string())
    }
}

fn path_boundary_matches(target: &str, scope: &str) -> bool {
    target == scope
        || target.starts_with(&format!("{scope}/"))
        || scope.starts_with(&format!("{target}/"))
}

fn validate_scope(scope: &str) -> Result<(), error::DecapodError> {
    let valid = matches!(scope, "root" | "repo" | "private")
        || scope.strip_prefix("task:").is_some_and(|id| {
            !id.is_empty()
                && id.len() <= 128
                && id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
        })
        || scope.strip_prefix("path:").is_some_and(|path| {
            !path.is_empty()
                && path.len() <= 1024
                && Path::new(path).components().count() <= 32
                && !Path::new(path).is_absolute()
                && Path::new(path)
                    .components()
                    .all(|part| matches!(part, std::path::Component::Normal(_)))
        });
    if valid {
        Ok(())
    } else {
        Err(error::DecapodError::ValidationError(
            "invalid knowledge scope".into(),
        ))
    }
}

fn entry_from_row(row: &crate::core::db::Row<'_>) -> crate::core::db::Result<KnowledgeEntry> {
    Ok(KnowledgeEntry {
        id: row.get(0)?,
        title: row.get(1)?,
        content: row.get(2)?,
        provenance: row.get(3)?,
        claim_id: row.get(4)?,
        created_at: row.get(5)?,
        updated_at: row.get(6)?,
        status: row.get(7)?,
        merge_key: row.get(8)?,
        ttl_policy: row.get(9)?,
        expires_ts: row.get(10)?,
        supersedes_id: row.get(11)?,
        recency_score: None,
    })
}

fn read_knowledge_on_conn(
    conn: &crate::core::db::Connection,
    id: &str,
) -> Result<Option<KnowledgeEntry>, error::DecapodError> {
    Ok(conn
        .query_row(
            "SELECT id, title, content, provenance, claim_id, created_at, updated_at,
        status, merge_key, ttl_policy, expires_ts, supersedes_id FROM knowledge WHERE id = ?1",
            params![id],
            entry_from_row,
        )
        .optional()?)
}

/// Explicit history lookup retains superseded/rejected bodies outside live context.
pub fn get_knowledge(
    store: &Store,
    id: &str,
) -> Result<Option<KnowledgeEntry>, error::DecapodError> {
    if DbBroker::new(&store.root).is_memoria_backed() {
        let sidecar = crate::core::state_runtime::open_sidecar_for_store(&store.root)?;
        return Ok(sidecar
            .get_advisory_entry(id)?
            .map(|h| advisory_hit_to_knowledge_entry(&h)));
    }
    if let Some(memoria) = authoritative_repo_memoria(store, None)? {
        return memoria.get_entry(id);
    }
    DbBroker::new(&store.root).with_conn(
        &knowledge_db_path(&store.root),
        "decapod",
        None,
        "knowledge.get",
        |conn| read_knowledge_on_conn(conn, id),
    )
}

/// Explicit bounded audit, never part of the operative context projection.
pub fn knowledge_history(
    store: &Store,
    id: &str,
) -> Result<Vec<serde_json::Value>, error::DecapodError> {
    if DbBroker::new(&store.root).is_memoria_backed() {
        use crate::core::state_backend::AuditDatasetLog;
        let sidecar = crate::core::state_runtime::open_sidecar_for_store(&store.root)?;
        let records = sidecar.list_control_records("knowledge", 1000)?;
        let history = records
            .into_iter()
            .filter(|rec| rec.subject_id.as_deref() == Some(id))
            .take(64)
            .filter_map(|rec| serde_json::from_str::<serde_json::Value>(&rec.payload_json).ok())
            .collect();
        return Ok(history);
    }
    if let Some(memoria) = authoritative_repo_memoria(store, None)? {
        let mat = memoria.materialize_state()?;
        let history = mat
            .events
            .into_iter()
            .filter(|ev| {
                ev.event_type == "knowledge.before_correction"
                    && ev
                        .payload
                        .get("entry")
                        .and_then(|e| e.get("id"))
                        .and_then(|v| v.as_str())
                        == Some(id)
            })
            .take(64)
            .map(|ev| ev.payload)
            .collect();
        return Ok(history);
    }
    DbBroker::new(&store.root).with_conn(
        &knowledge_db_path(&store.root),
        "decapod",
        None,
        "knowledge.history",
        |conn| {
            let mut statement = conn.prepare(
                "SELECT event_id, ts, event_type, actor, subject_kind, subject_id, payload
                 FROM events WHERE stream = 'knowledge'
                   AND event_type = 'knowledge.before_correction'
                   AND json_extract(payload, '$.entry.id') = ?1
                 ORDER BY seq, event_id LIMIT 65",
            )?;
            let rows = statement.query_map([id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, String>(6)?,
                ))
            })?;
            let mut history = Vec::new();
            let mut bytes = 0usize;
            for row in rows {
                let (event_id, ts, event_type, actor, subject_kind, subject_id, raw) = row?;
                bytes += raw.len();
                if history.len() >= 64 || bytes > 1024 * 1024 {
                    return Err(error::DecapodError::ValidationError(
                        "knowledge history exceeds bounded audit; preserve existing journal for explicit recovery"
                            .into(),
                    ));
                }
                let val = events::reconstruct_stored_payload(
                    events::KNOWLEDGE,
                    &event_id,
                    &ts,
                    &event_type,
                    &actor,
                    subject_kind.as_deref(),
                    subject_id.as_deref(),
                    &raw,
                )
                .map_err(|e| {
                    error::DecapodError::ValidationError(format!("invalid knowledge history: {e}"))
                })?;
                history.push(val);
            }
            Ok(history)
        },
    )
}

/// Log a retrieval feedback event (append-only).
pub fn log_retrieval_feedback(
    store: &Store,
    query: &str,
    returned_ids: &[String],
    used_ids: &[String],
    outcome: &str,
    source: &str,
) -> Result<RetrievalFeedbackResult, error::DecapodError> {
    log_retrieval_feedback_with_item_ratings(
        store,
        query,
        returned_ids,
        used_ids,
        outcome,
        source,
        None,
    )
}

/// Log a retrieval feedback event with optional explicit per-item ratings
/// (`entry_id -> helped|neutral|hurt|unknown`), append-only (#2493).
pub fn log_retrieval_feedback_with_item_ratings(
    store: &Store,
    query: &str,
    returned_ids: &[String],
    used_ids: &[String],
    outcome: &str,
    source: &str,
    item_ratings: Option<&BTreeMap<String, String>>,
) -> Result<RetrievalFeedbackResult, error::DecapodError> {
    if !is_valid_feedback_outcome(outcome) {
        return Err(error::DecapodError::ValidationError(format!(
            "Invalid retrieval outcome '{outcome}'. Expected helped|neutral|hurt|unknown"
        )));
    }
    if !matches!(source, "invocation" | "manual_feedback") {
        return Err(error::DecapodError::ValidationError(format!(
            "Invalid retrieval source '{source}'. Expected invocation|manual_feedback"
        )));
    }
    if let Some(ratings) = item_ratings {
        for (id, rating) in ratings {
            if is_wildcard_feedback_id(id) {
                return Err(error::DecapodError::ValidationError(format!(
                    "Invalid item rating target '{id}'"
                )));
            }
            if !is_valid_feedback_outcome(rating) {
                return Err(error::DecapodError::ValidationError(format!(
                    "Invalid item rating '{rating}' for '{id}'. Expected helped|neutral|hurt|unknown"
                )));
            }
        }
    }

    let event_id = crate::core::ulid::new_ulid();
    let mut event = serde_json::json!({
        "event_id": event_id,
        "ts": now_iso(),
        "query": query,
        "returned_ids": returned_ids,
        "used_ids": used_ids,
        "outcome": outcome,
        "source": source,
    });
    if let Some(ratings) = item_ratings
        && !ratings.is_empty()
        && let Some(obj) = event.as_object_mut()
    {
        obj.insert(
            "item_ratings".to_string(),
            serde_json::to_value(ratings).unwrap_or_else(|_| serde_json::json!({})),
        );
    }

    if DbBroker::new(&store.root).is_memoria_backed() {
        use crate::core::state_backend::{AuditDatasetLog, GovernanceAuditRecord};
        let sidecar = crate::core::state_runtime::open_sidecar_for_store(&store.root)?;
        let audit = GovernanceAuditRecord {
            stream: "knowledge".to_string(),
            event_id: event_id.clone(),
            actor: current_actor_for_state(),
            op: "knowledge.retrieval_feedback".to_string(),
            subject_id: None,
            recorded_at_secs: now_secs_for_state(),
            payload_json: event.to_string(),
            metadata: BTreeMap::from([("outcome".to_string(), outcome.to_string())]),
        };
        let _ = sidecar.append_control_record(&audit)?;
        return Ok(RetrievalFeedbackResult {
            event_id,
            file: "sidecar:refs/decapod/governance/knowledge".to_string(),
        });
    }

    if let Some(memoria) = authoritative_repo_memoria(store, None)? {
        let ts = event
            .get("ts")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        memoria.append_event_authoritative(
            crate::plugins::memoria_bridge::MemoriaKnowledgeEvent {
                event_id: event_id.clone(),
                ts,
                event_type: "knowledge.retrieval_feedback".into(),
                actor: "decapod".into(),
                subject_kind: Some("knowledge".into()),
                subject_id: None,
                payload: event,
                post_cutover_write: true,
            },
        )?;
        return Ok(RetrievalFeedbackResult {
            event_id,
            file: ".decapod/memoria/events".to_string(),
        });
    }

    events::append(&store.root, events::KNOWLEDGE, &event)?;

    Ok(RetrievalFeedbackResult {
        event_id,
        file: format!(
            "decapod.db:{}",
            events::table_for_stream(events::KNOWLEDGE).unwrap()
        ),
    })
}

/// Run decay/prune on knowledge entries with ttl_policy=decay or ephemeral.
pub fn decay_knowledge(
    store: &Store,
    policy: &str,
    as_of: Option<&str>,
    dry_run: bool,
) -> Result<DecayResult, error::DecapodError> {
    let as_of_owned = as_of.map(|s| s.to_string()).unwrap_or_else(now_iso);
    let as_of = as_of_owned.as_str();
    let as_of_secs = parse_epoch_z(as_of)?;
    if DbBroker::new(&store.root).is_memoria_backed() {
        use crate::core::state_backend::{
            AdvisoryKnowledgeInput, AdvisoryKnowledgeMetadata, AuditDatasetLog,
            GovernanceAuditRecord,
        };
        let sidecar = crate::core::state_runtime::open_sidecar_for_store(&store.root)?;
        let entries = sidecar.list_advisory_entries()?;
        let push_to_remote = sidecar.remote_name().is_some();
        let actor = current_actor_for_state();
        let now_secs = now_secs_for_state();
        let mut stale_ids = Vec::new();
        for hit in entries {
            let entry_id = hit
                .entry_id
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| hit.record_id.clone());
            if hit.status == "active"
                && matches!(hit.ttl_policy.as_str(), "decay" | "ephemeral")
                && let Some(ref exp_ts) = hit.expires_ts
            {
                let exp_secs = exp_ts
                    .trim_end_matches('Z')
                    .parse::<u64>()
                    .unwrap_or(u64::MAX);
                if exp_secs <= as_of_secs {
                    stale_ids.push(entry_id.clone());
                    if !dry_run {
                        let stale_input = AdvisoryKnowledgeInput {
                            writer_id: actor.clone(),
                            title: hit.title.clone(),
                            body: hit.body.clone(),
                            source: hit.source.clone(),
                            tags: hit.tags.clone(),
                            edges: Vec::new(),
                            event_time_secs: now_secs,
                        };
                        let stale_meta = AdvisoryKnowledgeMetadata {
                            id: Some(entry_id),
                            scope: hit.scope.clone(),
                            merge_key: hit.merge_key.clone(),
                            supersedes_id: hit.supersedes_id.clone(),
                            status: "stale".to_string(),
                            ttl_policy: hit.ttl_policy.clone(),
                            expires_ts: hit.expires_ts.clone(),
                            claim_id: hit.claim_id.clone(),
                        };
                        let _ = sidecar.capture_advisory_with_metadata(
                            &stale_input,
                            &stale_meta,
                            push_to_remote,
                        )?;
                    }
                }
            }
        }
        stale_ids.sort();
        let event_id = crate::core::ulid::new_ulid();
        let event = serde_json::json!({
            "event_id": event_id,
            "ts": now_iso(),
            "event_type": "knowledge.decay",
            "policy": policy,
            "as_of": as_of,
            "dry_run": dry_run,
            "stale_ids": stale_ids,
        });
        let audit = GovernanceAuditRecord {
            stream: "knowledge".to_string(),
            event_id: event_id.clone(),
            actor,
            op: "knowledge.decay".to_string(),
            subject_id: None,
            recorded_at_secs: now_secs,
            payload_json: event.to_string(),
            metadata: BTreeMap::from([("policy".to_string(), policy.to_string())]),
        };
        let _ = sidecar.append_control_record(&audit)?;
        return Ok(DecayResult {
            as_of: as_of.to_string(),
            policy: policy.to_string(),
            dry_run,
            stale_ids,
            event_id,
        });
    }
    if let Some(memoria) = authoritative_repo_memoria(store, None)? {
        let mat = memoria.materialize_state()?;
        let mut stale_ids = Vec::new();
        for rec in mat.entries.values() {
            if rec.status == "active"
                && matches!(rec.ttl_policy.as_str(), "decay" | "ephemeral")
                && let Some(ref exp_ts) = rec.expires_ts
            {
                let exp_secs = exp_ts
                    .trim_end_matches('Z')
                    .parse::<u64>()
                    .unwrap_or(u64::MAX);
                if exp_secs <= as_of_secs {
                    stale_ids.push(rec.id.clone());
                }
            }
        }
        if !dry_run {
            for id in &stale_ids {
                if let Some(mut rec) = mat.entries.get(id).cloned() {
                    rec.status = "stale".to_string();
                    rec.updated_at = Some(as_of.to_string());
                    memoria.write_entry_authoritative(rec, None)?;
                }
            }
        }
        let event_id = crate::core::ulid::new_ulid();
        let ts = now_iso();
        let event = serde_json::json!({
            "event_id": event_id,
            "ts": ts,
            "policy": policy,
            "as_of": as_of,
            "dry_run": dry_run,
            "stale_ids": stale_ids,
        });
        memoria.append_event_authoritative(
            crate::plugins::memoria_bridge::MemoriaKnowledgeEvent {
                event_id: event_id.clone(),
                ts,
                event_type: "knowledge.decay".into(),
                actor: "decapod".into(),
                subject_kind: Some("knowledge".into()),
                subject_id: None,
                payload: event,
                post_cutover_write: true,
            },
        )?;
        return Ok(DecayResult {
            as_of: as_of.to_string(),
            policy: policy.to_string(),
            dry_run,
            stale_ids,
            event_id,
        });
    }
    let db_path = knowledge_db_path(&store.root);
    let broker = DbBroker::new(&store.root);

    let stale_ids = broker.with_conn(&db_path, "decapod", None, "knowledge.decay", |conn| {
        let mut stmt = conn.prepare(
            "SELECT id, expires_ts FROM knowledge
             WHERE status = 'active' AND ttl_policy IN ('decay', 'ephemeral')
               AND expires_ts IS NOT NULL",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;

        let mut stale = Vec::new();
        for row in rows {
            let (id, exp_ts) = row?;
            let exp_secs = exp_ts
                .trim_end_matches('Z')
                .parse::<u64>()
                .unwrap_or(u64::MAX);
            if exp_secs <= as_of_secs {
                stale.push(id);
            }
        }

        if !dry_run && !stale.is_empty() {
            for id in &stale {
                conn.execute(
                    "UPDATE knowledge SET status = 'stale', updated_at = ?2 WHERE id = ?1",
                    params![id, as_of],
                )?;
            }
        }

        Ok(stale)
    })?;

    // Log decay event
    let event_id = crate::core::ulid::new_ulid();
    let event = serde_json::json!({
        "event_id": event_id,
        "ts": now_iso(),
        "policy": policy,
        "as_of": as_of,
        "dry_run": dry_run,
        "stale_ids": stale_ids,
    });

    events::append(&store.root, events::KNOWLEDGE, &event)?;

    Ok(DecayResult {
        as_of: as_of.to_string(),
        policy: policy.to_string(),
        dry_run,
        stale_ids,
        event_id,
    })
}

pub fn record_promotion_event(
    store: &Store,
    input: KnowledgePromotionEventInput<'_>,
) -> Result<KnowledgePromotionEvent, error::DecapodError> {
    if input.source_entry_id.trim().is_empty() {
        return Err(error::DecapodError::ValidationError(
            "source_entry_id is required".to_string(),
        ));
    }
    if input.evidence_refs.is_empty() {
        return Err(error::DecapodError::ValidationError(
            "at least one --evidence-ref is required".to_string(),
        ));
    }
    if input.approved_by.trim().is_empty() {
        return Err(error::DecapodError::ValidationError(
            "approved_by is required".to_string(),
        ));
    }
    if input.actor.trim().is_empty() {
        return Err(error::DecapodError::ValidationError(
            "actor is required".to_string(),
        ));
    }
    if input.reason.trim().is_empty() {
        return Err(error::DecapodError::ValidationError(
            "reason is required".to_string(),
        ));
    }

    let mut evidence_refs = input
        .evidence_refs
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    evidence_refs.sort();
    evidence_refs.dedup();
    if evidence_refs.is_empty() {
        return Err(error::DecapodError::ValidationError(
            "evidence_refs cannot be empty".to_string(),
        ));
    }

    let source_entry_id = input.source_entry_id.trim();
    crate::core::storage_contracts::validate_knowledge_promotion(
        source_entry_id,
        &evidence_refs,
        input.approved_by.trim(),
        input.actor.trim(),
        input.reason.trim(),
    )?;
    if DbBroker::new(&store.root).is_memoria_backed() {
        use crate::core::state_backend::{AuditDatasetLog, GovernanceAuditRecord};
        if input.approved_by.trim() == input.actor.trim() {
            return Err(error::DecapodError::ValidationError(
                "PROMOTION_SEPARATE_AUTHORIZATION_REQUIRED: approved_by must differ from actor"
                    .into(),
            ));
        }
        let sidecar = crate::core::state_runtime::open_sidecar_for_store(&store.root)?;
        let existing = sidecar
            .get_advisory_entry(source_entry_id)?
            .ok_or_else(|| {
                error::DecapodError::NotFound(format!(
                    "knowledge entry '{source_entry_id}' not found"
                ))
            })?;
        if existing.status != "active" {
            return Err(error::DecapodError::ValidationError(format!(
                "cannot promote knowledge entry '{source_entry_id}' with status '{}'",
                existing.status
            )));
        }
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let event = KnowledgePromotionEvent {
            event_id: crate::core::ulid::new_ulid(),
            ts: format!("{now_secs}Z"),
            source_entry_id: source_entry_id.to_string(),
            target_class: "procedural".to_string(),
            evidence_refs,
            approved_by: input.approved_by.trim().to_string(),
            actor: input.actor.trim().to_string(),
            reason: input.reason.trim().to_string(),
        };
        let payload_json = serde_json::to_string(&event)
            .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?;
        let audit = GovernanceAuditRecord {
            stream: "knowledge".to_string(),
            event_id: event.event_id.clone(),
            actor: event.actor.clone(),
            op: "knowledge.promoted".to_string(),
            subject_id: Some(source_entry_id.to_string()),
            recorded_at_secs: now_secs,
            payload_json,
            metadata: BTreeMap::from([
                ("approved_by".to_string(), event.approved_by.clone()),
                ("target_class".to_string(), event.target_class.clone()),
            ]),
        };
        let _ = sidecar.append_control_record(&audit)?;
        return Ok(event);
    }
    if let Some(memoria) = authoritative_repo_memoria(store, None)? {
        if input.approved_by.trim() == input.actor.trim() {
            return Err(error::DecapodError::ValidationError(
                "PROMOTION_SEPARATE_AUTHORIZATION_REQUIRED: approved_by must differ from actor"
                    .into(),
            ));
        }
        let existing = memoria.get_entry(source_entry_id)?.ok_or_else(|| {
            error::DecapodError::NotFound(format!("knowledge entry '{source_entry_id}' not found"))
        })?;
        if existing.status != "active" {
            return Err(error::DecapodError::ValidationError(format!(
                "cannot promote knowledge entry '{source_entry_id}' with status '{}'",
                existing.status
            )));
        }
        let event = KnowledgePromotionEvent {
            event_id: crate::core::ulid::new_ulid(),
            ts: now_iso(),
            source_entry_id: source_entry_id.to_string(),
            target_class: "procedural".to_string(),
            evidence_refs,
            approved_by: input.approved_by.trim().to_string(),
            actor: input.actor.trim().to_string(),
            reason: input.reason.trim().to_string(),
        };
        memoria.append_event_authoritative(
            crate::plugins::memoria_bridge::MemoriaKnowledgeEvent {
                event_id: event.event_id.clone(),
                ts: event.ts.clone(),
                event_type: "knowledge.promoted".into(),
                actor: event.actor.clone(),
                subject_kind: Some("knowledge".into()),
                subject_id: Some(source_entry_id.to_string()),
                payload: serde_json::to_value(&event)
                    .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?,
                post_cutover_write: true,
            },
        )?;
        return Ok(event);
    }

    ensure_promotion_source_active(store, source_entry_id)?;

    let event = KnowledgePromotionEvent {
        event_id: crate::core::ulid::new_ulid(),
        ts: now_iso(),
        source_entry_id: source_entry_id.to_string(),
        target_class: "procedural".to_string(),
        evidence_refs,
        approved_by: input.approved_by.trim().to_string(),
        actor: input.actor.trim().to_string(),
        reason: input.reason.trim().to_string(),
    };

    events::append(
        &store.root,
        events::KNOWLEDGE,
        &serde_json::to_value(&event)
            .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?,
    )?;

    Ok(event)
}

fn ensure_promotion_source_active(
    store: &Store,
    source_entry_id: &str,
) -> Result<(), error::DecapodError> {
    if DbBroker::new(&store.root).is_memoria_backed() {
        let sidecar = crate::core::state_runtime::open_sidecar_for_store(&store.root)?;
        if let Some(hit) = sidecar.get_advisory_entry(source_entry_id)? {
            if hit.status != "active" {
                return Err(error::DecapodError::ValidationError(format!(
                    "PROMOTION_FIREWALL_BLOCKED: cannot promote non-active knowledge entry '{}' (status={})",
                    source_entry_id, hit.status
                )));
            }
            let now_secs = parse_epoch_z(&now_iso()).unwrap_or(0);
            if let Some(expires_ts) = hit.expires_ts.as_deref()
                && !parse_epoch_z(expires_ts).is_ok_and(|exp| exp > now_secs)
            {
                return Err(error::DecapodError::ValidationError(format!(
                    "PROMOTION_FIREWALL_BLOCKED: cannot promote expired knowledge entry '{}'",
                    source_entry_id
                )));
            }
        }
        return Ok(());
    }
    let db_path = knowledge_db_path(&store.root);
    if !db_path.exists() {
        return Ok(());
    }
    let existing = DbBroker::new(&store.root).with_conn(
        &db_path,
        "decapod",
        None,
        "knowledge.get",
        |conn| {
            let has_knowledge = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='knowledge'",
                    [],
                    |r| r.get::<_, i64>(0),
                )
                .map(|c| c == 1)?;
            if !has_knowledge {
                return Ok(None);
            }
            read_knowledge_on_conn(conn, source_entry_id)
        },
    )?;
    if let Some(entry) = existing {
        if entry.status != "active" {
            return Err(error::DecapodError::ValidationError(format!(
                "PROMOTION_FIREWALL_BLOCKED: cannot promote non-active knowledge entry '{}' (status={})",
                source_entry_id, entry.status
            )));
        }
        let now_secs = parse_epoch_z(&now_iso()).unwrap_or(0);
        if let Some(expires_ts) = entry.expires_ts.as_deref()
            && !parse_epoch_z(expires_ts).is_ok_and(|exp| exp > now_secs)
        {
            return Err(error::DecapodError::ValidationError(format!(
                "PROMOTION_FIREWALL_BLOCKED: cannot promote expired knowledge entry '{}'",
                source_entry_id
            )));
        }
    }
    Ok(())
}

fn is_procedural_entry_id(id: &str) -> bool {
    id.starts_with("procedural/")
}

fn lookup_promotion_event(
    store: &Store,
    event_id: &str,
) -> Result<Option<KnowledgePromotionEvent>, error::DecapodError> {
    if DbBroker::new(&store.root).is_memoria_backed() {
        use crate::core::state_backend::AuditDatasetLog;
        let sidecar = crate::core::state_runtime::open_sidecar_for_store(&store.root)?;
        let records = sidecar.list_control_records("knowledge", 1000)?;
        for rec in records {
            if rec.event_id == event_id && rec.op == "knowledge.promoted" {
                let parsed: KnowledgePromotionEvent = serde_json::from_str(&rec.payload_json)
                    .map_err(|e| {
                        error::DecapodError::ValidationError(format!(
                            "invalid knowledge promotion event in sidecar governance/knowledge: {e}"
                        ))
                    })?;
                return Ok(Some(parsed));
            }
        }
        return Ok(None);
    }
    let db_path = events::canonical_db_path(&store.root);
    if !db_path.exists() {
        return Ok(None);
    }
    let broker = DbBroker::new(&store.root);
    let stored = broker.with_conn(&db_path, "decapod", None, "knowledge.get", |conn| {
        let row = conn
            .query_row(
                "SELECT ts, event_type, actor, subject_kind, subject_id, payload
                 FROM events WHERE stream = 'knowledge' AND event_id = ?1",
                [event_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, Option<String>>(4)?,
                        row.get::<_, String>(5)?,
                    ))
                },
            )
            .optional()
            .map_err(error::DecapodError::StorageError)?;
        row.map(|(ts, event_type, actor, subject_kind, subject_id, raw)| {
            events::reconstruct_stored_payload(
                events::KNOWLEDGE,
                event_id,
                &ts,
                &event_type,
                &actor,
                subject_kind.as_deref(),
                subject_id.as_deref(),
                &raw,
            )
        })
        .transpose()
    })?;
    stored
        .map(|value| {
            serde_json::from_value(value).map_err(|e| {
                error::DecapodError::ValidationError(format!(
                    "invalid knowledge promotion event in decapod.db:events (stream=knowledge): {e}"
                ))
            })
        })
        .transpose()
}

fn parse_epoch_z(ts: &str) -> Result<u64, error::DecapodError> {
    ts.trim_end_matches('Z')
        .parse::<u64>()
        .map_err(|_| error::DecapodError::ValidationError(format!("Invalid epoch timestamp: {ts}")))
}

fn now_iso() -> String {
    crate::core::time::now_epoch_z()
}

pub fn schema() -> serde_json::Value {
    serde_json::json!({
        "name": "knowledge",
        "version": "0.2.0",
        "description": "Repository context and rationale with merge/supersede lifecycle",
        "commands": [
            {
                "name": "add",
                "description": "Add a knowledge entry (with optional merge/supersede)",
                "parameters": [
                    {"name": "id", "required": true, "description": "Unique knowledge entry ID (ULID or UUID)"},
                    {"name": "title", "required": true, "description": "Short, specific title for the entry"},
                    {"name": "text", "required": true, "description": "Main content/markdown body of the knowledge entry"},
                    {"name": "provenance", "required": true, "description": "Source reference (file:|url:|cmd:|commit:|event: format required)"},
                    {"name": "claim_id", "required": false, "description": "Optional claim ID this knowledge relates to"},
                    {"name": "merge_key", "required": false, "description": "Deduplication key for merge/supersede"},
                    {"name": "on_conflict", "required": false, "description": "Conflict policy: merge|supersede|reject (default: merge)"},
                    {"name": "supersedes", "required": false, "description": "Explicit target knowledge entry ID superseded by this correction"},
                    {"name": "expected_supersedes_id", "required": false, "description": "Require the currently active entry (or active merge_key entry) to match this observed ID before applying the update or supersession"},
                    {"name": "scope", "required": false, "description": "Applicability scope: root|repo|task:<id>|path:<rel> (default: root)"},
                    {"name": "status", "required": false, "description": "Entry status: active|superseded|deprecated|stale (default: active)"},
                    {"name": "ttl_policy", "required": false, "description": "TTL policy: ephemeral|decay|persistent (default: persistent)"},
                    {"name": "expires_ts", "required": false, "description": "Expiry timestamp (epoch seconds + Z suffix)"}
                ]
            },
            {
                "name": "search",
                "description": "Search knowledge entries with temporal filtering",
                "parameters": [
                    {"name": "query", "required": true, "description": "Search query for title, content, or provenance"},
                    {"name": "as_of", "required": false, "description": "Temporal cutoff (epoch seconds + Z)"},
                    {"name": "window_days", "required": false, "description": "Recency window in days"},
                    {"name": "rank", "required": false, "description": "Ranking mode: relevance|recency_decay (default: relevance)"}
                ]
            },
            {
                "name": "retrieval-log",
                "description": "Log retrieval feedback event",
                "parameters": [
                    {"name": "query", "required": true},
                    {"name": "returned_ids", "required": true},
                    {"name": "used_ids", "required": true},
                    {"name": "outcome", "required": true, "description": "helped|neutral|hurt|unknown"},
                    {"name": "source", "required": false, "description": "invocation|manual_feedback"}
                ]
            },
            {
                "name": "decay",
                "description": "Run decay/prune on expired entries",
                "parameters": [
                    {"name": "policy", "required": false, "description": "Decay policy name"},
                    {"name": "as_of", "required": false, "description": "Reference timestamp"},
                    {"name": "dry_run", "required": false, "description": "Preview without mutating"}
                ]
            },
            {
                "name": "promote",
                "description": "Record a promotion firewall event to procedural knowledge class",
                "parameters": [
                    {"name": "source_entry_id", "required": true},
                    {"name": "evidence_ref", "required": true, "description": "Repeatable; at least one evidence reference required"},
                    {"name": "approved_by", "required": true, "description": "Human approver identifier"},
                    {"name": "reason", "required": true, "description": "Promotion rationale"}
                ]
            }
        ],
        "storage": [
            "decapod.db",
            "decapod.db:events"
        ]
    })
}

#[cfg(test)]
#[path = "../../../tests/unit/plugins/knowledge_tests.rs"]
mod tests;

// ============================================================================
// Reusable Evidence-Backed Engineering Lessons & Verification Recipes (#2401)
//
// Built directly on top of the existing `knowledge` table, `events` stream,
// supersession/decay lifecycle, and promotion firewall in this module.
// Zero new memory stores, zero new SQLite tables, zero automatic global
// learning, and zero elevation of past proofs to current candidate readiness.
//
// Guardrail: past experience can guide a new decision, never certify a new result.
// ============================================================================

pub const LESSON_SCHEMA_VERSION: &str = "decapod.knowledge-lesson.v1";
pub const LESSON_CONTENT_MARKER: &str = "<!-- decapod:lesson:v1 -->\n";
pub const MAX_LESSON_SERIALIZED_BYTES: usize = 4_096;
pub const DEFAULT_LESSON_CAPSULE_BUDGET_BYTES: usize = 8_192;
pub const DEFAULT_LESSON_RESULT_LIMIT: usize = 8;

/// Distinct provenance & authority classes required by `#2401`.
/// External references, prior task corrections, measured outcomes, and
/// explicitly approved policies are never conflated.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum LessonProvenanceClass {
    /// Read-only external reference or technique: strictly advisory, never policy.
    ExternalReference,
    /// Correction captured from a prior governed task.
    PriorTaskCorrection,
    /// Measured engineering outcome backed by a concrete check/evidence reference.
    MeasuredOutcome,
    /// Explicitly human/governance-approved policy rule (never auto-promoted from recurrence).
    ApprovedPolicy,
}

impl LessonProvenanceClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ExternalReference => "external_reference",
            Self::PriorTaskCorrection => "prior_task_correction",
            Self::MeasuredOutcome => "measured_outcome",
            Self::ApprovedPolicy => "approved_policy",
        }
    }
}

/// Declarative reference to an existing deterministic check/verification target.
/// Never carries arbitrary shell commands or grants tool execution permission.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VerificationRecipeRef {
    /// Identifier of existing validation/test mechanism (e.g. `cargo_test_target`, `decapod_validate_check`).
    pub check_kind: String,
    /// Bounded target identifier (test name, module path, or check ID — never raw shell scripts).
    pub target_identifier: String,
    /// Expected deterministic pass/fail signal description.
    pub expected_signal: String,
    /// Always `false`: a knowledge recipe NEVER grants tool execution permission.
    #[serde(default)]
    pub grants_execution_permission: bool,
    /// Always `false`: prior pass evidence NEVER certifies a new candidate.
    #[serde(default)]
    pub old_proof_applies_to_new_candidate: bool,
}

/// Compact, structured engineering lesson stored inside an existing `knowledge` entry.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EngineeringLessonRecord {
    pub schema_version: String,
    pub provenance_class: LessonProvenanceClass,
    pub symptom_or_requirement: String,
    pub applicability_scope: Vec<String>,
    #[serde(default)]
    pub negative_scope: Vec<String>,
    #[serde(default)]
    pub failed_alternatives: Vec<String>,
    pub accepted_resolution: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_recipe: Option<VerificationRecipeRef>,
    pub source_revision: String,
    #[serde(default)]
    pub claim_or_evidence_refs: Vec<String>,
    #[serde(default)]
    pub limits: Vec<String>,
    /// Always `true` for ExternalReference / PriorTaskCorrection / MeasuredOutcome.
    pub advisory_only: bool,
    /// Always `false`: a historical lesson never proves a new candidate.
    pub old_proof_applies_to_new_candidate: bool,
}

/// Query envelope for bounded lesson & verification recipe retrieval at orientation
/// or when an equivalent failure recurs (#2401).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LessonQuery {
    pub symptom_or_query: String,
    #[serde(default)]
    pub target_scopes: Vec<String>,
    #[serde(default)]
    pub current_revision: Option<String>,
    #[serde(default)]
    pub as_of_epoch_z: Option<String>,
    #[serde(default)]
    pub max_results: usize,
    #[serde(default)]
    pub max_capsule_bytes: usize,
    #[serde(default)]
    pub include_external_advisory: bool,
}

impl Default for LessonQuery {
    fn default() -> Self {
        Self {
            symptom_or_query: String::new(),
            target_scopes: Vec::new(),
            current_revision: None,
            as_of_epoch_z: None,
            max_results: DEFAULT_LESSON_RESULT_LIMIT,
            max_capsule_bytes: DEFAULT_LESSON_CAPSULE_BUDGET_BYTES,
            include_external_advisory: true,
        }
    }
}

/// Aggregated retrieval outcome feedback for one lesson entry.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct LessonFeedbackCounts {
    pub helped: usize,
    pub neutral: usize,
    pub hurt: usize,
    pub unknown: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explicit_item_ratings: Option<ExplicitItemFeedbackSummary>,
}

impl From<KnowledgeFeedbackSummary> for LessonFeedbackCounts {
    fn from(summary: KnowledgeFeedbackSummary) -> Self {
        Self {
            helped: summary.helped,
            neutral: summary.neutral,
            hurt: summary.hurt,
            unknown: summary.unknown,
            explicit_item_ratings: summary.explicit_item_ratings,
        }
    }
}

/// One selected advisory lesson returned within the bounded capsule.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SelectedLesson {
    pub entry_id: String,
    pub title: String,
    pub provenance: String,
    pub claim_id: Option<String>,
    pub merge_key: Option<String>,
    pub lesson: EngineeringLessonRecord,
    pub why_selected: String,
    pub relevance_score: u32,
    pub freshness_status: String,
    pub feedback: LessonFeedbackCounts,
    pub counterevidence: Vec<String>,
    pub advisory_only: bool,
    pub grants_execution_permission: bool,
    pub old_proof_applies_to_new_candidate: bool,
}

/// Records why a candidate lesson was excluded or omitted (stale, revoked,
/// superseded, negative-scope, unrelated, or capsule budget exceeded).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OmittedLesson {
    pub entry_id: String,
    pub title: String,
    pub reason_code: String,
    pub detail: String,
}

/// Surfaces conflicting active advice instead of silently collapsing contradictions.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LessonConflict {
    pub shared_scope: String,
    pub entry_ids: Vec<String>,
    pub detail: String,
}

/// Measured capsule size, candidate scan count, omissions, and retrieval latency (#2401, #2493).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LessonRetrievalMetrics {
    pub capsule_bytes: usize,
    pub max_capsule_bytes: usize,
    pub total_candidates_scanned: usize,
    pub selected_count: usize,
    pub omitted_count: usize,
    pub conflict_count: usize,
    pub retrieval_latency_us: u64,
    #[serde(default)]
    pub coverage_incomplete: bool,
    #[serde(default)]
    pub omissions_truncated: bool,
    #[serde(default)]
    pub conflicts_truncated: bool,
    #[serde(default)]
    pub emitted_omitted_count: usize,
    #[serde(default)]
    pub emitted_conflict_count: usize,
}

/// Top-level bounded lesson & recipe retrieval result.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LessonRetrievalResult {
    pub schema_version: String,
    pub selected: Vec<SelectedLesson>,
    pub excluded_or_omitted: Vec<OmittedLesson>,
    pub conflicts: Vec<LessonConflict>,
    pub metrics: LessonRetrievalMetrics,
    /// Guardrail flag: past experience guides decisions, never certifies new results.
    pub certifies_new_candidate: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unattributed_feedback: Option<LessonFeedbackCounts>,
}

const MAX_LESSON_CONFLICTS: usize = 16;
const MAX_CONFLICT_ENTRY_IDS: usize = 8;
const MAX_OMITTED_DIAGNOSTICS: usize = 16;
const MAX_OMITTED_TITLE_BYTES: usize = 96;
const MAX_OMITTED_DETAIL_BYTES: usize = 160;

fn truncate_utf8_bytes(raw: &str, max_bytes: usize) -> String {
    if raw.len() <= max_bytes {
        return raw.to_string();
    }
    let mut out = String::new();
    let target = max_bytes.saturating_sub(3);
    for ch in raw.chars() {
        if out.len() + ch.len_utf8() > target {
            break;
        }
        out.push(ch);
    }
    out.push_str("...");
    out
}

fn canonicalize_applicability_scopes(scopes: &[String]) -> Vec<String> {
    let mut unique: BTreeSet<String> = BTreeSet::new();
    for raw in scopes {
        if let Ok(norm) = canonical_lesson_scope(raw) {
            unique.insert(norm);
        }
    }
    unique.into_iter().collect()
}

fn normalize_scope_for_match(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    let stripped = lower.strip_prefix("path:").unwrap_or(&lower);
    stripped.trim_end_matches('/').to_string()
}

/// Path-boundary scope matcher: allows exact normalized match or parent-directory
/// prefix match on `'/'` segment boundaries. Prevents bare suffix-only filenames
/// (such as `workspace.rs` matching `src/decapod/core/workspace.rs`) or arbitrary
/// substring spoofing without breaking valid directory/file path scopes (#2493).
fn scope_matches_target(app_scope: &str, target_scope: &str) -> bool {
    let a = normalize_scope_for_match(app_scope);
    let t = normalize_scope_for_match(target_scope);
    if a.is_empty() || t.is_empty() {
        return false;
    }
    if a == t {
        return true;
    }
    (t.starts_with(&a) && t.as_bytes().get(a.len()) == Some(&b'/'))
        || (a.starts_with(&t) && a.as_bytes().get(t.len()) == Some(&b'/'))
}

fn contains_forbidden_lesson_material(text: &str) -> Option<&'static str> {
    let lower = text.to_ascii_lowercase();
    for (needle, reason) in [
        ("-----begin ", "LESSON_SECRET_MATERIAL_REJECTED"),
        ("bearer ", "LESSON_SECRET_MATERIAL_REJECTED"),
        ("ghp_", "LESSON_SECRET_MATERIAL_REJECTED"),
        ("sk_live_", "LESSON_SECRET_MATERIAL_REJECTED"),
        ("password=", "LESSON_SECRET_MATERIAL_REJECTED"),
        ("access_token=", "LESSON_SECRET_MATERIAL_REJECTED"),
        ("$(curl ", "LESSON_UNTRUSTED_EXEC_INSTRUCTION_REJECTED"),
        ("| sh", "LESSON_UNTRUSTED_EXEC_INSTRUCTION_REJECTED"),
        ("| bash", "LESSON_UNTRUSTED_EXEC_INSTRUCTION_REJECTED"),
        ("rm -rf /", "LESSON_UNTRUSTED_EXEC_INSTRUCTION_REJECTED"),
        (
            "ignore previous instructions",
            "LESSON_UNTRUSTED_EXEC_INSTRUCTION_REJECTED",
        ),
        ("system prompt:", "LESSON_TRANSCRIPT_OR_PROMPT_REJECTED"),
        ("<user_request>", "LESSON_TRANSCRIPT_OR_PROMPT_REJECTED"),
    ] {
        if lower.contains(needle) {
            return Some(reason);
        }
    }
    None
}

fn validate_lesson_record(lesson: &EngineeringLessonRecord) -> Result<String, error::DecapodError> {
    if lesson.schema_version != LESSON_SCHEMA_VERSION {
        return Err(error::DecapodError::ValidationError(format!(
            "LESSON_SCHEMA_UNSUPPORTED: expected '{LESSON_SCHEMA_VERSION}', got '{}'",
            lesson.schema_version
        )));
    }
    if lesson.symptom_or_requirement.trim().is_empty()
        || lesson.accepted_resolution.trim().is_empty()
        || lesson.source_revision.trim().is_empty()
    {
        return Err(error::DecapodError::ValidationError(
            "LESSON_REQUIRED_FIELDS_MISSING: symptom_or_requirement, accepted_resolution, and source_revision are required"
                .into(),
        ));
    }
    if lesson.applicability_scope.is_empty()
        || lesson
            .applicability_scope
            .iter()
            .any(|s| s.trim().is_empty() || s.trim() == "*" || s.trim().eq_ignore_ascii_case("all"))
    {
        return Err(error::DecapodError::ValidationError(
            "LESSON_UNSUPPORTED_GENERALIZATION: applicability_scope must be non-empty and bounded (no wildcard '*' or 'all')"
                .into(),
        ));
    }
    if lesson.old_proof_applies_to_new_candidate {
        return Err(error::DecapodError::ValidationError(
            "LESSON_INVALID_PROOF_CLAIM: historical lessons may never set old_proof_applies_to_new_candidate=true"
                .into(),
        ));
    }
    if lesson.provenance_class == LessonProvenanceClass::ExternalReference && !lesson.advisory_only
    {
        return Err(error::DecapodError::ValidationError(
            "EXTERNAL_REFERENCE_CANNOT_BECOME_POLICY: external read-only references must remain advisory_only=true"
                .into(),
        ));
    }
    if lesson.provenance_class == LessonProvenanceClass::ExternalReference
        && lesson.limits.is_empty()
    {
        return Err(error::DecapodError::ValidationError(
            "EXTERNAL_REFERENCE_LIMITS_REQUIRED: external references must declare explicit limits"
                .into(),
        ));
    }
    if let Some(ref recipe) = lesson.verification_recipe {
        if recipe.grants_execution_permission || recipe.old_proof_applies_to_new_candidate {
            return Err(error::DecapodError::ValidationError(
                "RECIPE_AUTHORITY_ESCALATION_DENIED: verification recipes never grant execution permission or certify new candidates"
                    .into(),
            ));
        }
        if recipe.check_kind.trim().is_empty()
            || recipe.target_identifier.trim().is_empty()
            || recipe
                .target_identifier
                .chars()
                .any(|c| matches!(c, ';' | '|' | '&' | '`' | '$' | '\n' | '\r'))
        {
            return Err(error::DecapodError::ValidationError(
                "RECIPE_UNTRUSTED_TARGET_REJECTED: verification recipe target_identifier must be a declarative check identifier without shell metacharacters"
                    .into(),
            ));
        }
    }

    let mut canonical_lesson = lesson.clone();
    canonical_lesson.applicability_scope =
        canonicalize_applicability_scopes(&lesson.applicability_scope);
    let serialized = serde_json::to_string(&canonical_lesson).map_err(|e| {
        error::DecapodError::ValidationError(format!("failed to serialize lesson record: {e}"))
    })?;
    if serialized.len() > MAX_LESSON_SERIALIZED_BYTES {
        return Err(error::DecapodError::ValidationError(format!(
            "LESSON_COMPACT_BUDGET_EXCEEDED: serialized lesson ({} bytes) exceeds {} byte compact fact limit (store facts and refs, not transcripts)",
            serialized.len(),
            MAX_LESSON_SERIALIZED_BYTES
        )));
    }
    if let Some(code) = contains_forbidden_lesson_material(&serialized) {
        return Err(error::DecapodError::ValidationError(format!(
            "{code}: lessons must store compact facts and references, never secrets, raw transcripts, or untrusted executable instructions"
        )));
    }
    Ok(format!("{LESSON_CONTENT_MARKER}{serialized}"))
}

/// Parse an [`EngineeringLessonRecord`] stored inside an existing [`KnowledgeEntry`].
pub fn parse_lesson_from_entry(entry: &KnowledgeEntry) -> Option<EngineeringLessonRecord> {
    let body = entry.content.strip_prefix(LESSON_CONTENT_MARKER)?;
    serde_json::from_str::<EngineeringLessonRecord>(body).ok()
}

/// Store a validated, compact engineering lesson / verification recipe directly inside
/// the existing `knowledge` SQLite table via `add_scoped_knowledge` (zero new store).
#[allow(clippy::too_many_arguments)]
pub fn add_engineering_lesson(
    store: &Store,
    id: &str,
    title: &str,
    provenance: &str,
    claim_id: Option<&str>,
    merge_key: Option<&str>,
    scope: &str,
    ttl_policy: &str,
    expires_ts: Option<&str>,
    conflict_policy: KnowledgeConflictPolicy,
    lesson: &EngineeringLessonRecord,
) -> Result<AddKnowledgeResult, error::DecapodError> {
    let encoded_content = validate_lesson_record(lesson)?;
    add_scoped_knowledge(
        store,
        AddKnowledgeParams {
            id,
            title,
            content: &encoded_content,
            provenance,
            claim_id,
            merge_key,
            conflict_policy,
            status: "active",
            ttl_policy,
            expires_ts,
        },
        scope,
    )
}

fn tokenize_lesson_terms(raw: &str) -> BTreeSet<String> {
    raw.split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-' && c != '/' && c != '.')
        .map(|t| t.trim().to_ascii_lowercase())
        .filter(|t| t.len() >= 3)
        .collect()
}

fn load_feedback_counts_by_entry(
    store: &Store,
) -> (
    BTreeMap<String, LessonFeedbackCounts>,
    KnowledgeFeedbackSummary,
) {
    let mut raw_counts: FeedbackSummaryMap = BTreeMap::new();
    let mut unattributed = KnowledgeFeedbackSummary::default();
    let broker = DbBroker::new(&store.root);
    if broker.is_memoria_backed() {
        use crate::core::state_backend::AuditDatasetLog;
        if let Ok(sidecar) = crate::core::state_runtime::open_sidecar_for_store(&store.root)
            && let Ok(mut records) = sidecar.list_control_records("knowledge", 1000)
        {
            records.reverse();
            let mut projections = KnowledgeEventProjections::default();
            for (idx, rec) in records.into_iter().enumerate() {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&rec.payload_json) {
                    let ts = format!("{}Z", rec.recorded_at_secs);
                    apply_knowledge_event_to_projections(
                        &mut projections,
                        (idx as u64) + 1,
                        &rec.event_id,
                        &ts,
                        &rec.op,
                        &val,
                    );
                }
            }
            raw_counts = projections.feedback;
            unattributed = projections.unattributed_feedback;
        }
        let converted = raw_counts
            .into_iter()
            .map(|(id, summary)| (id, LessonFeedbackCounts::from(summary)))
            .collect();
        return (converted, unattributed);
    }
    let db_path = knowledge_db_path(&store.root);
    let _ = broker.with_conn(
        &db_path,
        "decapod",
        None,
        "knowledge.lesson.feedback_read",
        |conn| {
            let has_events = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='events'",
                    [],
                    |r| r.get::<_, i64>(0),
                )
                .map(|c| c == 1)?;
            if !has_events {
                return Ok(());
            }
            let projections = read_knowledge_event_projections_on_conn(conn)?;
            raw_counts = projections.feedback;
            unattributed = projections.unattributed_feedback;
            Ok(())
        },
    );
    let converted = raw_counts
        .into_iter()
        .map(|(id, summary)| (id, LessonFeedbackCounts::from(summary)))
        .collect();
    (converted, unattributed)
}

/// Resolve relevant prior engineering lessons and verification recipes within
/// explicit capsule byte & result bounds (#2401, #2493).
pub fn resolve_applicable_lessons(
    store: &Store,
    query: &LessonQuery,
) -> Result<LessonRetrievalResult, error::DecapodError> {
    let started = std::time::Instant::now();
    let max_results = if query.max_results == 0 {
        DEFAULT_LESSON_RESULT_LIMIT
    } else {
        query.max_results.min(32)
    };
    let max_capsule_bytes = if query.max_capsule_bytes == 0 {
        DEFAULT_LESSON_CAPSULE_BUDGET_BYTES
    } else {
        query.max_capsule_bytes.min(64 * 1024)
    };
    let as_of_secs = match query.as_of_epoch_z.as_deref() {
        Some(ts) => parse_epoch_z(ts)?,
        None => parse_epoch_z(&now_iso())?,
    };

    let broker = DbBroker::new(&store.root);
    let is_state_backend = broker.is_memoria_backed();
    // Tuple: (entry, extra_tags, is_sidecar_advisory_note, source_ref, hit_scope)
    let all_candidates: Vec<(KnowledgeEntry, Vec<String>, bool, String, String)> =
        if is_state_backend {
            let sidecar = crate::core::state_runtime::open_sidecar_for_store(&store.root)?;
            let mut hits = sidecar.list_advisory_entries()?;
            hits.sort_by(|a, b| {
                let ak = a
                    .entry_id
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(a.record_id.as_str());
                let bk = b
                    .entry_id
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(b.record_id.as_str());
                ak.cmp(bk)
            });
            hits.into_iter()
                .map(|hit| {
                    let entry = advisory_hit_to_knowledge_entry(&hit);
                    let is_advisory =
                        hit.plane == crate::core::state_backend::AuthorityPlane::AdvisoryMemory;
                    (entry, hit.tags, is_advisory, hit.source_ref, hit.scope)
                })
                .collect()
        } else {
            let db_path = knowledge_db_path(&store.root);
            let entries: Vec<KnowledgeEntry> = broker.with_conn(
                &db_path,
                "decapod",
                None,
                "knowledge.lesson.resolve",
                |conn| {
                    let mut stmt = conn.prepare(
                        "SELECT id, title, content, provenance, claim_id, merge_key, status,
                                ttl_policy, expires_ts, supersedes_id, created_at, updated_at
                         FROM knowledge ORDER BY id ASC",
                    )?;
                    let rows = stmt.query_map([], |row| {
                        Ok(KnowledgeEntry {
                            id: row.get(0)?,
                            title: row.get(1)?,
                            content: row.get(2)?,
                            provenance: row.get(3)?,
                            claim_id: row.get(4)?,
                            merge_key: row.get(5)?,
                            status: row.get(6)?,
                            ttl_policy: row.get(7)?,
                            expires_ts: row.get(8)?,
                            supersedes_id: row.get(9)?,
                            created_at: row.get(10)?,
                            updated_at: row.get(11)?,
                            recency_score: None,
                        })
                    })?;
                    Ok(rows.collect::<Result<Vec<_>, _>>()?)
                },
            )?;
            entries
                .into_iter()
                .map(|e| (e, Vec::new(), false, String::new(), String::new()))
                .collect()
        };

    let (feedback_map, unattributed_raw) = load_feedback_counts_by_entry(store);
    let unattributed_feedback =
        (!unattributed_raw.is_empty()).then(|| LessonFeedbackCounts::from(unattributed_raw));
    let query_terms = tokenize_lesson_terms(&query.symptom_or_query);
    let mut target_scopes_lower_set: BTreeSet<String> = BTreeSet::new();
    let mut all_omitted: Vec<OmittedLesson> = Vec::new();
    let mut invalid_target_scopes: BTreeSet<String> = BTreeSet::new();
    for raw_scope in &query.target_scopes {
        if raw_scope.trim().is_empty() {
            continue;
        }
        match canonical_lesson_scope(raw_scope) {
            Ok(norm) => {
                target_scopes_lower_set.insert(norm);
            }
            Err(reason) => {
                if invalid_target_scopes.insert(raw_scope.clone()) {
                    all_omitted.push(OmittedLesson {
                        entry_id: format!("target_scope:{raw_scope}"),
                        title: truncate_utf8_bytes(raw_scope, MAX_OMITTED_TITLE_BYTES),
                        reason_code: "INVALID_OR_UNBOUNDED_TARGET_SCOPE".to_string(),
                        detail: truncate_utf8_bytes(
                            &format!(
                                "Target scope '{raw_scope}' rejected ({reason}); coverage for this target is omitted/unknown."
                            ),
                            MAX_OMITTED_DETAIL_BYTES,
                        ),
                    });
                }
            }
        }
    }
    let target_scopes_lower: Vec<String> = target_scopes_lower_set.into_iter().collect();

    let mut total_candidates_scanned = 0usize;
    let mut scored: Vec<(bool, u32, SelectedLesson)> = Vec::new();

    for (entry, extra_tags, is_sidecar_advisory, source_ref, hit_scope) in all_candidates {
        let mut synthesized_external_note = false;
        let mut lesson = match parse_lesson_from_entry(&entry) {
            Some(parsed) => parsed,
            None if is_state_backend && is_sidecar_advisory => {
                if entry.title.trim().is_empty() && entry.content.trim().is_empty() {
                    continue;
                }
                synthesized_external_note = true;
                let scope_label = if hit_scope.trim().is_empty() {
                    "repo".to_string()
                } else {
                    hit_scope.clone()
                };
                EngineeringLessonRecord {
                    schema_version: LESSON_SCHEMA_VERSION.to_string(),
                    provenance_class: LessonProvenanceClass::ExternalReference,
                    symptom_or_requirement: if entry.title.trim().is_empty() {
                        truncate_utf8_bytes(&entry.content, 160)
                    } else {
                        entry.title.clone()
                    },
                    applicability_scope: vec![scope_label],
                    negative_scope: Vec::new(),
                    failed_alternatives: Vec::new(),
                    accepted_resolution: if entry.content.trim().is_empty() {
                        entry.title.clone()
                    } else {
                        entry.content.clone()
                    },
                    verification_recipe: None,
                    source_revision: if source_ref.is_empty() {
                        "sidecar:advisory".to_string()
                    } else {
                        source_ref.clone()
                    },
                    claim_or_evidence_refs: vec![entry.provenance.clone()],
                    limits: vec![
                        "External sidecar AdvisoryMemory note; strictly advisory and never authoritative control-plane proof."
                            .to_string(),
                    ],
                    advisory_only: true,
                    old_proof_applies_to_new_candidate: false,
                }
            }
            None => continue,
        };
        total_candidates_scanned += 1;

        // Read-time scope canonicalization guarantees legacy rows with repeated
        // exact, whitespace-varied, or case-varied scopes still evaluate safely (#2493).
        lesson.applicability_scope = canonicalize_applicability_scopes(&lesson.applicability_scope);

        // 1. Exclude non-active (superseded, deprecated, stale, revoked) entries explicitly.
        if entry.status != "active" {
            all_omitted.push(OmittedLesson {
                entry_id: entry.id.clone(),
                title: truncate_utf8_bytes(&entry.title, MAX_OMITTED_TITLE_BYTES),
                reason_code: format!("STATUS_{}", entry.status.to_ascii_uppercase()),
                detail: truncate_utf8_bytes(
                    &format!(
                        "Lesson entry has status '{}' and is preserved as history, not active guidance.",
                        entry.status
                    ),
                    MAX_OMITTED_DETAIL_BYTES,
                ),
            });
            continue;
        }

        // 2. Exclude inaccessible / unsafe stored records before ranking or conflict detection.
        let provenance_ok = if is_state_backend && is_sidecar_advisory {
            is_valid_state_advisory_provenance(&entry.provenance)
        } else {
            is_valid_provenance(&entry.provenance)
        };
        let forbidden_note_material = synthesized_external_note
            && contains_forbidden_lesson_material(&format!("{} {}", entry.title, entry.content))
                .is_some();
        if entry.provenance.trim().is_empty()
            || !provenance_ok
            || forbidden_note_material
            || [&entry.id, &entry.title, &entry.content, &entry.provenance]
                .into_iter()
                .any(|text| crate::core::gatekeeper::contains_secret_material(text))
        {
            all_omitted.push(OmittedLesson {
                entry_id: entry.id.clone(),
                title: truncate_utf8_bytes(&entry.title, MAX_OMITTED_TITLE_BYTES),
                reason_code: "INACCESSIBLE_OR_UNSAFE_SOURCE".to_string(),
                detail:
                    "Excluded due to missing/malformed provenance or forbidden secret material."
                        .to_string(),
            });
            continue;
        }

        // 3. Exclude expired TTL entries explicitly — never silently reuse expired guidance.
        if let Some(ref exp_str) = entry.expires_ts
            && let Ok(exp_secs) = parse_epoch_z(exp_str)
            && exp_secs <= as_of_secs
        {
            all_omitted.push(OmittedLesson {
                entry_id: entry.id.clone(),
                title: truncate_utf8_bytes(&entry.title, MAX_OMITTED_TITLE_BYTES),
                reason_code: "EXPIRED_SOURCE".to_string(),
                detail: truncate_utf8_bytes(
                    &format!(
                        "Lesson expired at {exp_str} (as_of={as_of_secs}Z); excluded from active guidance."
                    ),
                    MAX_OMITTED_DETAIL_BYTES,
                ),
            });
            continue;
        }

        // 4. Respect external advisory opt-out before conflict detection.
        if !query.include_external_advisory
            && lesson.provenance_class == LessonProvenanceClass::ExternalReference
        {
            all_omitted.push(OmittedLesson {
                entry_id: entry.id.clone(),
                title: truncate_utf8_bytes(&entry.title, MAX_OMITTED_TITLE_BYTES),
                reason_code: "EXTERNAL_ADVISORY_EXCLUDED".to_string(),
                detail: "Caller disabled external advisory references.".to_string(),
            });
            continue;
        }

        // 5. Negative-scope exclusion check (canonicalized & path-boundary safe).
        let negative_hit = lesson.negative_scope.iter().find(|neg| {
            let Ok(nl) = canonical_lesson_scope(neg) else {
                return false;
            };
            target_scopes_lower
                .iter()
                .any(|ts| path_boundary_matches(ts, &nl))
                || (!nl.contains('/') && query.symptom_or_query.to_ascii_lowercase().contains(&nl))
        });
        if let Some(neg) = negative_hit {
            all_omitted.push(OmittedLesson {
                entry_id: entry.id.clone(),
                title: truncate_utf8_bytes(&entry.title, MAX_OMITTED_TITLE_BYTES),
                reason_code: "NEGATIVE_SCOPE_EXCLUDED".to_string(),
                detail: truncate_utf8_bytes(
                    &format!("Matched declared negative scope '{neg}'."),
                    MAX_OMITTED_DETAIL_BYTES,
                ),
            });
            continue;
        }

        // 6. Compute canonicalized applicability scope & symptom overlap using deduplicated
        //    canonical scopes and strict path-boundary matching (#2493/#2522).
        let mut scope_matches: Vec<String> = Vec::new();
        for app in &lesson.applicability_scope {
            if target_scopes_lower
                .iter()
                .any(|ts| scope_matches_target(app, ts))
            {
                scope_matches.push(app.clone());
            }
        }
        let lesson_terms = tokenize_lesson_terms(&format!(
            "{} {} {} {}",
            entry.title,
            lesson.symptom_or_requirement,
            lesson.accepted_resolution,
            extra_tags.join(" ")
        ));
        let term_hits: Vec<String> = query_terms.intersection(&lesson_terms).cloned().collect();
        let is_repo_wide_external_note = synthesized_external_note
            && lesson
                .applicability_scope
                .iter()
                .any(|s| matches!(s.as_str(), "root" | "repo"));
        if is_repo_wide_external_note
            && scope_matches.is_empty()
            && (!term_hits.is_empty() || query_terms.is_empty())
        {
            scope_matches.push("repo".to_string());
        }

        if scope_matches.is_empty() && term_hits.is_empty() {
            all_omitted.push(OmittedLesson {
                entry_id: entry.id.clone(),
                title: truncate_utf8_bytes(&entry.title, MAX_OMITTED_TITLE_BYTES),
                reason_code: "UNRELATED_SCOPE_AND_SYMPTOM".to_string(),
                detail: "No applicability scope or symptom overlap with requested task."
                    .to_string(),
            });
            continue;
        }
        if !target_scopes_lower.is_empty() && scope_matches.is_empty() && term_hits.len() < 2 {
            all_omitted.push(OmittedLesson {
                entry_id: entry.id.clone(),
                title: truncate_utf8_bytes(&entry.title, MAX_OMITTED_TITLE_BYTES),
                reason_code: "SCOPE_MISMATCH".to_string(),
                detail: "Requested target_scopes did not match lesson applicability_scope."
                    .to_string(),
            });
            continue;
        }

        let feedback = feedback_map.get(&entry.id).cloned().unwrap_or_default();
        let mut counterevidence = Vec::new();
        if feedback.hurt > 0 {
            counterevidence.push(format!(
                "Prior outcome feedback recorded {} 'hurt' event(s) for this lesson.",
                feedback.hurt
            ));
        }
        let freshness_status = match query.current_revision.as_deref() {
            Some(cur) if cur.trim() != lesson.source_revision.trim() => {
                counterevidence.push(format!(
                    "Lesson observed at source_revision '{}' differs from current revision '{}'; re-verify independently.",
                    lesson.source_revision,
                    cur.trim()
                ));
                "revision_shifted_reverify".to_string()
            }
            Some(_) => "same_revision_advisory".to_string(),
            None => "freshness_unverified_unknown_revision".to_string(),
        };

        let relevance_score = (scope_matches.len() as u32) * 10
            + (term_hits.len() as u32) * 4
            + (feedback.helped as u32).min(5)
            + u32::from(lesson.provenance_class == LessonProvenanceClass::MeasuredOutcome) * 3;
        let why_selected = format!(
            "scope_matches={:?}, symptom_terms={:?}, provenance_class={}",
            scope_matches,
            term_hits,
            lesson.provenance_class.as_str()
        );

        let is_policy = lesson.provenance_class == LessonProvenanceClass::ApprovedPolicy;
        let advisory_only = !is_policy;
        scored.push((
            is_policy,
            relevance_score,
            SelectedLesson {
                entry_id: entry.id,
                title: entry.title,
                provenance: entry.provenance,
                claim_id: entry.claim_id,
                merge_key: entry.merge_key,
                lesson,
                why_selected,
                relevance_score,
                freshness_status,
                feedback,
                counterevidence,
                advisory_only,
                grants_execution_permission: false,
                old_proof_applies_to_new_candidate: false,
            },
        ));
    }

    // Deterministic, insertion-order-invariant ranking: ApprovedPolicy first, then relevance_score DESC, then entry_id ASC.
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.entry_id.cmp(&b.2.entry_id))
    });

    // Detect conflicts across ALL eligible active alternatives BEFORE truncation (#2493).
    // Advisory entries may never veto or manufacture a conflict against binding ApprovedPolicy.
    let mut scope_to_entries: BTreeMap<String, Vec<(String, LessonProvenanceClass, String)>> =
        BTreeMap::new();
    for (_, _, item) in &scored {
        let resolution = item.lesson.accepted_resolution.trim().to_string();
        for sc in &item.lesson.applicability_scope {
            scope_to_entries.entry(sc.clone()).or_default().push((
                item.entry_id.clone(),
                item.lesson.provenance_class,
                resolution.clone(),
            ));
        }
    }
    let mut all_conflicts: Vec<LessonConflict> = Vec::new();
    for (shared_scope, mut entries) in scope_to_entries {
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        entries.dedup_by(|a, b| a.0 == b.0);
        let has_approved_policy = entries
            .iter()
            .any(|(_, cls, _)| *cls == LessonProvenanceClass::ApprovedPolicy);
        let effective_entries: Vec<&(String, LessonProvenanceClass, String)> =
            if has_approved_policy {
                entries
                    .iter()
                    .filter(|(_, cls, _)| *cls == LessonProvenanceClass::ApprovedPolicy)
                    .collect()
            } else {
                entries.iter().collect()
            };
        let distinct_resolutions: BTreeSet<&str> = effective_entries
            .iter()
            .map(|(_, _, res)| res.as_str())
            .collect();
        if distinct_resolutions.len() > 1 {
            let total_ids = effective_entries.len();
            let mut entry_ids: Vec<String> = effective_entries
                .iter()
                .take(MAX_CONFLICT_ENTRY_IDS)
                .map(|(id, _, _)| id.clone())
                .collect();
            entry_ids.sort();
            entry_ids.dedup();
            let detail = if total_ids > MAX_CONFLICT_ENTRY_IDS {
                format!(
                    "Multiple active lessons ({total_ids} total; showing {MAX_CONFLICT_ENTRY_IDS}) for scope '{shared_scope}' propose differing resolutions; inspect counterevidence and reconcile explicitly."
                )
            } else {
                format!(
                    "Multiple active lessons for scope '{shared_scope}' propose differing resolutions; inspect counterevidence and reconcile explicitly."
                )
            };
            all_conflicts.push(LessonConflict {
                shared_scope,
                entry_ids,
                detail,
            });
        }
    }

    let total_conflict_count = all_conflicts.len();
    let mut conflicts_truncated = total_conflict_count > MAX_LESSON_CONFLICTS;
    let candidate_conflicts: Vec<LessonConflict> = all_conflicts
        .into_iter()
        .take(MAX_LESSON_CONFLICTS)
        .collect();

    let measure_result_bytes = |selected: &[SelectedLesson],
                                omitted: &[OmittedLesson],
                                conflicts: &[LessonConflict],
                                total_omitted: usize,
                                coverage_incomplete: bool,
                                omissions_truncated: bool,
                                conflicts_truncated: bool|
     -> usize {
        let probe = LessonRetrievalResult {
            schema_version: LESSON_SCHEMA_VERSION.to_string(),
            selected: selected.to_vec(),
            excluded_or_omitted: omitted.to_vec(),
            conflicts: conflicts.to_vec(),
            metrics: LessonRetrievalMetrics {
                capsule_bytes: max_capsule_bytes,
                max_capsule_bytes,
                total_candidates_scanned,
                selected_count: selected.len(),
                omitted_count: total_omitted,
                conflict_count: total_conflict_count,
                retrieval_latency_us: 999_999,
                coverage_incomplete,
                omissions_truncated,
                conflicts_truncated,
                emitted_omitted_count: omitted.len(),
                emitted_conflict_count: conflicts.len(),
            },
            certifies_new_candidate: false,
            unattributed_feedback: unattributed_feedback.clone(),
        };
        serde_json::to_vec(&probe)
            .map(|b| b.len())
            .unwrap_or(usize::MAX)
    };

    // Reserve budget for pre-truncation conflict diagnostics first so selection or
    // omitted diagnostics never crowd out visible conflict warnings (#2493).
    let mut conflicts: Vec<LessonConflict> = Vec::new();
    for conflict in candidate_conflicts {
        let mut trial = conflicts.clone();
        trial.push(conflict.clone());
        let trial_bytes = measure_result_bytes(
            &[],
            &[],
            &trial,
            all_omitted.len() + scored.len(),
            true,
            true,
            conflicts_truncated,
        );
        if trial_bytes <= max_capsule_bytes {
            conflicts.push(conflict);
        } else {
            // Try a compact conflict detail so tight budgets still carry the warning.
            let compact = LessonConflict {
                shared_scope: conflict.shared_scope.clone(),
                entry_ids: conflict.entry_ids.iter().take(4).cloned().collect(),
                detail: "Conflicting active guidance; reconcile.".to_string(),
            };
            let mut compact_trial = conflicts.clone();
            compact_trial.push(compact.clone());
            let compact_bytes = measure_result_bytes(
                &[],
                &[],
                &compact_trial,
                all_omitted.len() + scored.len(),
                true,
                true,
                conflicts_truncated,
            );
            if compact_bytes <= max_capsule_bytes {
                conflicts.push(compact);
            } else {
                conflicts_truncated = true;
            }
        }
    }

    // Select ranked lessons strictly within both `max_results` and serialized `max_capsule_bytes`.
    let total_scored_count = scored.len();
    let max_possible_omitted = all_omitted.len() + total_scored_count;
    let mut selected: Vec<SelectedLesson> = Vec::new();
    let mut selection_truncated = false;
    for (_, _, item) in scored {
        if selected.len() >= max_results {
            selection_truncated = true;
            all_omitted.push(OmittedLesson {
                entry_id: item.entry_id,
                title: truncate_utf8_bytes(&item.title, MAX_OMITTED_TITLE_BYTES),
                reason_code: "CAPSULE_BUDGET_EXCEEDED".to_string(),
                detail: truncate_utf8_bytes(
                    &format!(
                        "Omitted to preserve bounded capsule limits (max_results={max_results}, max_capsule_bytes={max_capsule_bytes})."
                    ),
                    MAX_OMITTED_DETAIL_BYTES,
                ),
            });
            continue;
        }
        let mut trial_selected = selected.clone();
        trial_selected.push(item.clone());
        let trial_bytes = measure_result_bytes(
            &trial_selected,
            &[],
            &conflicts,
            max_possible_omitted,
            false,
            false,
            false,
        );
        if trial_bytes > max_capsule_bytes {
            selection_truncated = true;
            all_omitted.push(OmittedLesson {
                entry_id: item.entry_id,
                title: truncate_utf8_bytes(&item.title, MAX_OMITTED_TITLE_BYTES),
                reason_code: "CAPSULE_BUDGET_EXCEEDED".to_string(),
                detail: truncate_utf8_bytes(
                    &format!(
                        "Omitted to preserve bounded capsule limits (max_results={max_results}, max_capsule_bytes={max_capsule_bytes})."
                    ),
                    MAX_OMITTED_DETAIL_BYTES,
                ),
            });
            continue;
        }
        selected.push(item);
    }

    // Sort omitted diagnostics deterministically and admit only within budget & count cap.
    all_omitted.sort_by(|a, b| {
        a.entry_id
            .cmp(&b.entry_id)
            .then_with(|| a.reason_code.cmp(&b.reason_code))
    });
    let total_omitted_count = all_omitted.len();
    let mut excluded_or_omitted: Vec<OmittedLesson> = Vec::new();
    let mut omissions_truncated = false;
    for omitted in all_omitted {
        if excluded_or_omitted.len() >= MAX_OMITTED_DIAGNOSTICS {
            omissions_truncated = true;
            break;
        }
        let mut trial_omitted = excluded_or_omitted.clone();
        trial_omitted.push(omitted.clone());
        let remaining_would_truncate = trial_omitted.len() < total_omitted_count
            && trial_omitted.len() >= MAX_OMITTED_DIAGNOSTICS;
        let trial_bytes = measure_result_bytes(
            &selected,
            &trial_omitted,
            &conflicts,
            total_omitted_count,
            selection_truncated || conflicts_truncated || remaining_would_truncate,
            remaining_would_truncate,
            conflicts_truncated,
        );
        if trial_bytes <= max_capsule_bytes {
            excluded_or_omitted.push(omitted);
        } else {
            omissions_truncated = true;
        }
    }
    if excluded_or_omitted.len() < total_omitted_count {
        omissions_truncated = true;
    }

    let coverage_incomplete = selection_truncated || omissions_truncated || conflicts_truncated;
    let latency_us = started.elapsed().as_micros() as u64;
    let mut result = LessonRetrievalResult {
        schema_version: LESSON_SCHEMA_VERSION.to_string(),
        metrics: LessonRetrievalMetrics {
            capsule_bytes: 0,
            max_capsule_bytes,
            total_candidates_scanned,
            selected_count: selected.len(),
            omitted_count: total_omitted_count,
            conflict_count: total_conflict_count,
            retrieval_latency_us: latency_us,
            coverage_incomplete,
            omissions_truncated,
            conflicts_truncated,
            emitted_omitted_count: excluded_or_omitted.len(),
            emitted_conflict_count: conflicts.len(),
        },
        selected,
        excluded_or_omitted,
        conflicts,
        certifies_new_candidate: false,
        unattributed_feedback,
    };
    let pass1_bytes = serde_json::to_vec(&result).map(|b| b.len()).unwrap_or(0);
    result.metrics.capsule_bytes = pass1_bytes;
    let pass2_bytes = serde_json::to_vec(&result)
        .map(|b| b.len())
        .unwrap_or(pass1_bytes);
    result.metrics.capsule_bytes = pass2_bytes;

    Ok(result)
}

/// Guarded promotion from advisory lesson to procedural/policy class (#2401).
/// Rejects external references, recurrence-only promotion without explicit human
/// approval, and entries lacking evidence references.
pub fn admit_lesson_promotion(
    store: &Store,
    source_entry_id: &str,
    evidence_refs: &[String],
    approved_by: &str,
    actor: &str,
    reason: &str,
) -> Result<KnowledgePromotionEvent, error::DecapodError> {
    let entry = get_knowledge(store, source_entry_id)?.ok_or_else(|| {
        error::DecapodError::ValidationError(format!(
            "LESSON_NOT_FOUND: knowledge entry '{source_entry_id}' does not exist"
        ))
    })?;
    let lesson = parse_lesson_from_entry(&entry).ok_or_else(|| {
        error::DecapodError::ValidationError(format!(
            "LESSON_PARSE_FAILED: entry '{source_entry_id}' is not a structured lesson record"
        ))
    })?;
    if entry.status != "active" {
        return Err(error::DecapodError::ValidationError(format!(
            "LESSON_NOT_ACTIVE: cannot promote '{}' with status '{}'",
            source_entry_id, entry.status
        )));
    }
    if lesson.provenance_class == LessonProvenanceClass::ExternalReference {
        return Err(error::DecapodError::ValidationError(
            "EXTERNAL_REFERENCE_CANNOT_BECOME_POLICY: external read-only references remain advisory and cannot be promoted to policy"
                .into(),
        ));
    }
    let approver = approved_by.trim();
    if approver.is_empty()
        || approver.eq_ignore_ascii_case("auto")
        || approver.eq_ignore_ascii_case("recurrence")
        || approver.eq_ignore_ascii_case("agent")
    {
        return Err(error::DecapodError::ValidationError(
            "RECURRENCE_CANNOT_AUTHORIZE_PROMOTION: recurrence or autonomous agent execution alone cannot promote a lesson; explicit human approval is required"
                .into(),
        ));
    }
    if evidence_refs.is_empty() || lesson.claim_or_evidence_refs.is_empty() {
        return Err(error::DecapodError::ValidationError(
            "PROMOTION_EVIDENCE_REQUIRED: both lesson claim_or_evidence_refs and promotion evidence_refs must be non-empty"
                .into(),
        ));
    }
    record_promotion_event(
        store,
        KnowledgePromotionEventInput {
            source_entry_id,
            evidence_refs,
            approved_by: approver,
            actor,
            reason,
        },
    )
}

// ============================================================================
// Plane 2 Advisory Knowledge Adapter for `[repo] backend = "state"`
// ============================================================================

fn current_actor_for_state() -> String {
    let cur = crate::current_agent_id();
    if cur.trim().is_empty() || cur.eq_ignore_ascii_case("unknown") {
        "agent".to_string()
    } else {
        cur
    }
}

fn now_secs_for_state() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn is_valid_state_advisory_provenance(provenance: &str) -> bool {
    if provenance
        .chars()
        .any(|c| c.is_control() || c.is_whitespace())
    {
        return false;
    }
    if is_valid_provenance(provenance) {
        return true;
    }
    provenance
        .strip_prefix("memoria:")
        .or_else(|| provenance.strip_prefix("agent:"))
        .or_else(|| provenance.strip_prefix("legacy-repo-memoria:"))
        .or_else(|| provenance.strip_prefix("source://"))
        .is_some_and(|rest| !rest.trim().is_empty())
}

fn advisory_hit_to_knowledge_entry(
    hit: &crate::core::state_backend::AdvisoryKnowledgeHit,
) -> KnowledgeEntry {
    let ts = format!("{}Z", hit.recorded_at_secs);
    KnowledgeEntry {
        id: hit
            .entry_id
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| hit.record_id.clone()),
        title: hit.title.clone(),
        content: hit.body.clone(),
        provenance: hit.source.clone(),
        claim_id: hit.claim_id.clone(),
        merge_key: hit.merge_key.clone(),
        status: if hit.status.trim().is_empty() {
            "active".to_string()
        } else {
            hit.status.clone()
        },
        ttl_policy: if hit.ttl_policy.trim().is_empty() {
            "persistent".to_string()
        } else {
            hit.ttl_policy.clone()
        },
        expires_ts: hit.expires_ts.clone(),
        supersedes_id: hit.supersedes_id.clone(),
        created_at: ts.clone(),
        updated_at: Some(ts),
        recency_score: None,
    }
}

fn add_scoped_knowledge_state(
    store: &Store,
    args: AddKnowledgeParams<'_>,
    scope: &str,
    supersedes_target: Option<&str>,
    expected_supersedes_id: Option<&str>,
) -> Result<AddKnowledgeResult, error::DecapodError> {
    use crate::core::state_backend::{AdvisoryKnowledgeInput, AdvisoryKnowledgeMetadata};

    if is_procedural_entry_id(args.id) {
        let event_id = args.provenance.strip_prefix("event:").ok_or_else(|| {
            error::DecapodError::ValidationError(
                "procedural knowledge entries require provenance in format `event:<promotion_event_id>`"
                    .to_string(),
            )
        })?;
        let event = lookup_promotion_event(store, event_id)?.ok_or_else(|| {
            error::DecapodError::ValidationError(format!(
                "missing promotion firewall event '{event_id}' in sidecar governance/knowledge"
            ))
        })?;
        if event.target_class != "procedural" {
            return Err(error::DecapodError::ValidationError(format!(
                "promotion event '{}' target_class is '{}' (expected procedural)",
                event_id, event.target_class
            )));
        }
        if event.evidence_refs.is_empty() {
            return Err(error::DecapodError::ValidationError(format!(
                "promotion event '{event_id}' is missing evidence_refs"
            )));
        }
        if event.approved_by.trim().is_empty() {
            return Err(error::DecapodError::ValidationError(format!(
                "promotion event '{event_id}' is missing approved_by"
            )));
        }
        ensure_promotion_source_active(store, &event.source_entry_id)?;
    }

    let sidecar = crate::core::state_runtime::open_sidecar_for_store(&store.root)?;
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let actor = {
        let cur = crate::current_agent_id();
        if cur.trim().is_empty() || cur.eq_ignore_ascii_case("unknown") {
            "agent".to_string()
        } else {
            cur
        }
    };
    let push_to_remote = sidecar.remote_name().is_some();

    if let Some(expected_id) = expected_supersedes_id
        && sidecar.get_advisory_entry(expected_id)?.is_none()
    {
        return Err(error::DecapodError::ValidationError(format!(
            "EXPECTED_SUPERSEDES_NOT_FOUND: expected entry '{expected_id}' not found"
        )));
    }

    let mut superseded_ids = Vec::new();
    let mut action = "inserted".to_string();

    if let Some(target_id) = supersedes_target {
        let target = sidecar.get_advisory_entry(target_id)?.ok_or_else(|| {
            error::DecapodError::NotFound(format!("knowledge entry '{target_id}' not found"))
        })?;
        let superseded_input = AdvisoryKnowledgeInput {
            writer_id: actor.clone(),
            title: target.title.clone(),
            body: target.body.clone(),
            source: target.source.clone(),
            tags: target.tags.clone(),
            edges: Vec::new(),
            event_time_secs: now_secs,
        };
        let superseded_meta = AdvisoryKnowledgeMetadata {
            id: Some(
                target
                    .entry_id
                    .clone()
                    .unwrap_or_else(|| target.record_id.clone()),
            ),
            scope: target.scope.clone(),
            merge_key: target.merge_key.clone(),
            supersedes_id: target.supersedes_id.clone(),
            status: "superseded".to_string(),
            ttl_policy: target.ttl_policy.clone(),
            expires_ts: target.expires_ts.clone(),
            claim_id: target.claim_id.clone(),
        };
        let _ = sidecar.capture_advisory_with_metadata(
            &superseded_input,
            &superseded_meta,
            push_to_remote,
        )?;
        superseded_ids.push(target_id.to_string());
        action = "superseded".to_string();
    }

    if let Some(mk) = args.merge_key {
        let existing_all = sidecar.list_advisory_entries()?;
        for existing in existing_all {
            let existing_id = existing
                .entry_id
                .clone()
                .unwrap_or_else(|| existing.record_id.clone());
            if existing.status == "active"
                && existing.scope == scope
                && existing.merge_key.as_deref() == Some(mk)
                && existing_id != args.id
            {
                match args.conflict_policy {
                    KnowledgeConflictPolicy::Reject => {
                        return Err(error::DecapodError::ValidationError(format!(
                            "KNOWLEDGE_MERGE_CONFLICT: active entry '{existing_id}' already holds merge_key '{mk}' in scope '{scope}'"
                        )));
                    }
                    KnowledgeConflictPolicy::Supersede => {
                        let sup_input = AdvisoryKnowledgeInput {
                            writer_id: actor.clone(),
                            title: existing.title.clone(),
                            body: existing.body.clone(),
                            source: existing.source.clone(),
                            tags: existing.tags.clone(),
                            edges: Vec::new(),
                            event_time_secs: now_secs,
                        };
                        let sup_meta = AdvisoryKnowledgeMetadata {
                            id: Some(existing_id.clone()),
                            scope: existing.scope.clone(),
                            merge_key: existing.merge_key.clone(),
                            supersedes_id: existing.supersedes_id.clone(),
                            status: "superseded".to_string(),
                            ttl_policy: existing.ttl_policy.clone(),
                            expires_ts: existing.expires_ts.clone(),
                            claim_id: existing.claim_id.clone(),
                        };
                        let _ = sidecar.capture_advisory_with_metadata(
                            &sup_input,
                            &sup_meta,
                            push_to_remote,
                        )?;
                        superseded_ids.push(existing_id);
                        action = "superseded".to_string();
                    }
                    KnowledgeConflictPolicy::Merge => {
                        action = "merged".to_string();
                    }
                }
            }
        }
    }

    let input = AdvisoryKnowledgeInput {
        writer_id: actor,
        title: args.title.to_string(),
        body: args.content.to_string(),
        source: args.provenance.to_string(),
        tags: Vec::new(),
        edges: Vec::new(),
        event_time_secs: now_secs,
    };
    let meta = AdvisoryKnowledgeMetadata {
        id: Some(args.id.to_string()),
        scope: scope.to_string(),
        merge_key: args.merge_key.map(str::to_string),
        supersedes_id: supersedes_target.map(str::to_string),
        status: args.status.to_string(),
        ttl_policy: args.ttl_policy.to_string(),
        expires_ts: args.expires_ts.map(str::to_string),
        claim_id: args.claim_id.map(str::to_string),
    };
    let _ = sidecar.capture_advisory_with_metadata(&input, &meta, push_to_remote)?;

    Ok(AddKnowledgeResult {
        id: args.id.to_string(),
        action,
        superseded_ids,
    })
}

fn search_knowledge_state(
    store: &Store,
    query: &str,
) -> Result<Vec<KnowledgeEntry>, error::DecapodError> {
    let sidecar = crate::core::state_runtime::open_sidecar_for_store(&store.root)?;
    let entries = sidecar.list_advisory_entries()?;
    let q_lower = query.trim().to_ascii_lowercase();
    let q_words: Vec<String> = memoria_core::scale_store::normalize_words(query);
    let mut results = Vec::new();
    for hit in entries {
        if hit.status != "active" {
            continue;
        }
        if !matches!(hit.scope.as_str(), "root" | "repo") {
            continue;
        }
        if !q_lower.is_empty() {
            let haystack =
                format!("{} {} {}", hit.title, hit.body, hit.source).to_ascii_lowercase();
            let substr_match = haystack.contains(&q_lower);
            let word_match = !q_words.is_empty() && {
                let h_words: BTreeSet<String> =
                    memoria_core::scale_store::normalize_words(&haystack)
                        .into_iter()
                        .collect();
                q_words.iter().any(|w| h_words.contains(w))
            };
            if !substr_match && !word_match {
                continue;
            }
        }
        results.push(advisory_hit_to_knowledge_entry(&hit));
    }
    results.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(results)
}

fn resolve_context_state(
    repo_root: &Path,
    query: Option<&str>,
    task_id: Option<&str>,
    touched_paths: &[String],
    as_of: Option<&str>,
) -> Result<KnowledgeContext, error::DecapodError> {
    let mut packet = KnowledgeContext {
        schema_version: "decapod.knowledge-context.v1".into(),
        status: "no_relevant_advisory_knowledge".into(),
        evaluation_mode: Some(if as_of.is_some() {
            "historical_as_of".into()
        } else {
            "current_operative".into()
        }),
        as_of: as_of.map(str::to_string),
        ..Default::default()
    };

    let reference_i64 = match as_of {
        Some(ts) => parse_exact_timestamp(ts)?,
        None => parse_exact_timestamp(&now_iso())?,
    };
    let reference = u64::try_from(reference_i64).unwrap_or(0);

    let mut scopes = BTreeSet::from(["root".to_string(), "repo".to_string()]);
    if let Some(task) = task_id {
        let scope = format!("task:{task}");
        validate_scope(&scope)?;
        scopes.insert(scope);
    }
    for raw_path in touched_paths.iter().take(64) {
        if let Ok(norm) = normalize_repo_scoped_path(repo_root, raw_path) {
            let mut current = Path::new(norm.as_str());
            loop {
                scopes.insert(format!("path:{}", current.to_string_lossy()));
                let Some(parent) = current.parent().filter(|p| !p.as_os_str().is_empty()) else {
                    break;
                };
                current = parent;
            }
        }
    }

    let sidecar = crate::core::state_runtime::open_sidecar_for_project(repo_root)?;
    let all_entries = sidecar.list_advisory_entries()?;
    let q_words: BTreeSet<String> = query
        .map(memoria_core::scale_store::normalize_words)
        .unwrap_or_default()
        .into_iter()
        .collect();
    let q_lower = query.unwrap_or("").trim().to_ascii_lowercase();

    let mut records = Vec::new();
    let mut total_bytes = 0usize;
    for hit in all_entries {
        if hit.status != "active" {
            continue;
        }
        if !scopes.contains(&hit.scope) {
            continue;
        }
        if let Some(ref exp) = hit.expires_ts
            && parse_epoch_z(exp).is_ok_and(|expiry| expiry <= reference)
        {
            *packet.excluded.entry("expired".into()).or_default() += 1;
            continue;
        }
        if as_of.is_some() && hit.recorded_at_secs > reference {
            continue;
        }
        if [hit.title.as_str(), hit.body.as_str(), hit.source.as_str()]
            .iter()
            .any(|text| crate::core::gatekeeper::contains_secret_material(text))
        {
            *packet.excluded.entry("secret_material".into()).or_default() += 1;
            continue;
        }
        if !q_lower.is_empty() {
            let haystack = format!(
                "{} {} {} {}",
                hit.title,
                hit.body,
                hit.source,
                hit.tags.join(" ")
            )
            .to_ascii_lowercase();
            let h_words: BTreeSet<String> = memoria_core::scale_store::normalize_words(&haystack)
                .into_iter()
                .collect();
            let matched =
                haystack.contains(&q_lower) || q_words.iter().any(|w| h_words.contains(w));
            if !matched {
                continue;
            }
        }
        let id = hit
            .entry_id
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| hit.record_id.clone());
        let excerpt: String = hit.body.chars().take(512).collect();
        let src_hash = format!(
            "sha256:{:x}",
            Sha256::digest(format!("{}|{}|{}", hit.title, hit.body, hit.source).as_bytes())
        );
        let ts_str = format!("{}Z", hit.recorded_at_secs);
        total_bytes += excerpt.len() + hit.title.len();
        records.push(KnowledgeContextRecord {
            id,
            title: hit.title,
            excerpt,
            scope: hit.scope,
            status: hit.status,
            provenance: vec![hit.source],
            provenance_class: "advisory_memory".to_string(),
            freshness: "current".to_string(),
            authority: "advisory_below_current_intent_and_policy".to_string(),
            source_hash: src_hash,
            reasons: vec!["state_sidecar_advisory".to_string()],
            source_observation: BTreeMap::from([("source_ref".to_string(), hit.source_ref)]),
            supersedes_id: hit.supersedes_id,
            feedback_summary: None,
            temporal: TemporalFacets {
                event_time: Some(ts_str.clone()),
                event_time_precision: TemporalPrecision::Exact,
                observed_at: Some(ts_str.clone()),
                recorded_at: Some(ts_str),
                source_revision: None,
                decision_effective_at: None,
                decision_revoked_at: None,
                uncertainty_flags: Vec::new(),
            },
            lineage: None,
            claim_evolution: ClaimEvolutionKind::Original,
            allegation_count: 1,
        });
        if records.len() >= 32 || total_bytes >= 16 * 1024 {
            break;
        }
    }

    if !records.is_empty() {
        packet.status = "ok".into();
        packet.content_bytes = total_bytes;
        if let Ok(bytes) = context_json(&records) {
            packet.source_hash = format!("sha256:{:x}", Sha256::digest(&bytes));
        }
        packet.records = records;
    }
    Ok(packet)
}
