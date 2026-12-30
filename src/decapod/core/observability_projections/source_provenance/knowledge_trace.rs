//! Reverse attribution over exact, already visible advisory references (#2737).
//!
//! Strictly read-only: never creates or migrates a datastore, never acquires a session,
//! never falls back across configured backends, never treats retrieved text or a rendering
//! change as evidence of use, and rechecks visibility on every page.

use crate::core::decide_compat::{self as decide, AdoptedDecisionAccount, AdoptedDecisionStatus};
use crate::core::error::DecapodError;
use crate::core::observability_projections::snapshot::{
    compute_repo_id, open_sqlite_readonly, run_git_stdout_trimmed, sha256_hex,
};
use crate::core::sidecar_state::SidecarStateRepo;
use crate::core::state_backend::{AuditDatasetLog, FrontierTodoStore, StateBackendKind};
use crate::core::{
    db::{Connection, ReadonlySnapshotConnection},
    events, state_migrate, state_runtime,
    store::Store,
};
use crate::plugins::memoria_bridge::{self, MemoriaKnowledgeEvent, RepoMemoriaStore, TraceSource};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path};

pub const OUTCOME_ATTRIBUTION_SCHEMA_VERSION: &str = "decapod.knowledge-outcome.v2";

/// Distinct per-item lifecycle stages (#2627, #2737).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum KnowledgeStage {
    Discovered,
    Retrieved,
    Considered,
    Applied,
    Verified,
    Evaluated,
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ItemFeedbackPolarity {
    Positive,
    Neutral,
    Negative,
    Unknown,
}

/// Per-item observation bound strictly to `(item_id, item_revision, task_id, eligible_scope)`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ItemStageObservation {
    pub schema_version: String,
    pub idempotency_key: String,
    pub item_id: String,
    pub item_revision: String,
    pub task_id: String,
    pub eligible_scope: String,
    pub stage: KnowledgeStage,
    pub polarity: ItemFeedbackPolarity,
    pub evidence_refs: Vec<String>,
    pub note: Option<String>,
    pub ts: String,
    /// Optional rendering/presentation identifier kept strictly separate from `item_revision`
    /// (#2737, #2788).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presentation_id: Option<String>,
}

pub(crate) fn observation_id(obs: &ItemStageObservation) -> String {
    format!(
        "obs_{}",
        &crate::plugins::memoria_bridge::sha256_hex(obs.idempotency_key.as_bytes())[..24]
    )
}

/// Record a per-item stage observation into `.decapod/memoria/events/`, local sidecar
/// (`<repo>.decapod`), or legacy SQLite `events` stream with `idempotency_key` deduplication
/// and secret rejection.
pub fn record_item_stage_observation(
    repo_root: &Path,
    store: &Store,
    obs: &ItemStageObservation,
) -> Result<bool, DecapodError> {
    append_observation(repo_root, store, obs, None)
}

/// Report application of an exact advice revision to one recorded adoption on a pinned Git
/// candidate (#2737). The receipt is a reporter attribution and asserts no independent verdict.
pub fn record_item_application(
    repo_root: &Path,
    store: &Store,
    obs: &ItemStageObservation,
    decision_record_id: &str,
    candidate: &str,
) -> Result<bool, DecapodError> {
    let binding = bind(repo_root, store, obs, decision_record_id, candidate).ok_or_else(|| {
        DecapodError::ValidationError(
            "KNOWLEDGE_APPLICATION_UNBOUND: expected a visible, exact source, task, decision and candidate"
                .into(),
        )
    })?;
    append_observation(repo_root, store, obs, Some(binding))
}

fn append_observation(
    repo_root: &Path,
    store: &Store,
    obs: &ItemStageObservation,
    application: Option<Value>,
) -> Result<bool, DecapodError> {
    if obs.item_id.trim().is_empty()
        || obs.item_revision.trim().is_empty()
        || obs.task_id.trim().is_empty()
        || obs.eligible_scope.trim().is_empty()
        || obs.idempotency_key.trim().is_empty()
    {
        return Err(DecapodError::ValidationError(
            "OUTCOME_BINDING_INCOMPLETE: item_id, item_revision, task_id, eligible_scope, and idempotency_key are required"
                .into(),
        ));
    }
    if obs
        .note
        .as_deref()
        .is_some_and(crate::core::gatekeeper::contains_secret_material)
    {
        return Err(DecapodError::ValidationError(
            "OUTCOME_SECRET_REJECTED: observation note contains credential material".into(),
        ));
    }

    let event_id = observation_id(obs);
    let mut payload = serde_json::to_value(obs).map_err(|e| {
        DecapodError::ValidationError(format!("failed to serialize observation: {e}"))
    })?;
    if let Some(binding) = application {
        payload["application"] = binding;
    }

    if RepoMemoriaStore::is_authoritative_for_repo(repo_root)? {
        let memoria = RepoMemoriaStore::open_project(repo_root)?;
        let mat = memoria.materialize_state()?;
        if let Some(existing) = mat.events.iter().find(|e| e.event_id == event_id) {
            if existing.payload.get("application") != payload.get("application") {
                return Err(DecapodError::ValidationError(
                    "EVENT_ID_CONFLICT: different application for observation ID".into(),
                ));
            }
            return Ok(false);
        }
        memoria.append_event_authoritative(MemoriaKnowledgeEvent {
            event_id,
            ts: obs.ts.clone(),
            event_type: "knowledge.stage_observation".to_string(),
            actor: "decapod".to_string(),
            subject_kind: Some("knowledge".to_string()),
            subject_id: Some(obs.item_id.clone()),
            payload,
            post_cutover_write: true,
        })?;
        return Ok(true);
    }

    if crate::core::state_runtime::is_state_project(repo_root) {
        use crate::core::state_backend::GovernanceAuditRecord;
        let sidecar = crate::core::state_runtime::open_sidecar_for_project(repo_root)?;
        let existing_records =
            sidecar.list_control_records("knowledge_stage_observations", 2048)?;
        if let Some(existing) = existing_records.iter().find(|r| r.event_id == event_id) {
            let existing_val =
                serde_json::from_str::<Value>(&existing.payload_json).unwrap_or(Value::Null);
            if existing_val.get("application") != payload.get("application") {
                return Err(DecapodError::ValidationError(
                    "EVENT_ID_CONFLICT: different application for observation ID".into(),
                ));
            }
            return Ok(false);
        }
        let audit = GovernanceAuditRecord {
            stream: "knowledge_stage_observations".to_string(),
            event_id,
            actor: "decapod".to_string(),
            op: "knowledge.stage_observation".to_string(),
            subject_id: Some(obs.item_id.clone()),
            recorded_at_secs: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
            payload_json: payload.to_string(),
            metadata: BTreeMap::new(),
        };
        let _ = sidecar.append_control_record(&audit)?;
        return Ok(true);
    }

    let db_path = store.root.join(crate::core::schemas::LOCAL_DB_NAME);
    if db_path.is_file()
        && let Ok(conn) = Connection::open(&db_path)
        && let Ok(existing_events) = events::query_by_event_types_on_conn(
            &conn,
            events::KNOWLEDGE,
            &["knowledge.stage_observation"],
        )
        && let Some(existing) = existing_events.iter().find(|e| e.event_id == event_id)
    {
        let existing_app = existing
            .payload
            .get("observation")
            .and_then(|o| o.get("application"));
        if existing_app != payload.get("application") {
            return Err(DecapodError::ValidationError(
                "EVENT_ID_CONFLICT: different application for observation ID".into(),
            ));
        }
        return Ok(false);
    }

    events::append(
        &store.root,
        events::KNOWLEDGE,
        &json!({
            "event_id": event_id,
            "ts": obs.ts,
            "event_type": "knowledge.stage_observation",
            "observation": payload,
        }),
    )?;
    Ok(true)
}

#[derive(Debug, Serialize)]
pub struct TraceQuery {
    pub item_id: Option<String>,
    pub item_revision: Option<String>,
    pub decision_record_id: Option<String>,
    pub scope: String,
    pub repo_id: Option<String>,
    pub cursor: Option<String>,
    pub limit: usize,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Application {
    decision_record_id: String,
    decision_id: String,
    decision_version: String,
    decision_digest: String,
    task_revision: i64,
    candidate: String,
    candidate_tree: String,
    receipt_id: String,
    task_id: String,
}

fn identifier(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b))
        && !crate::core::gatekeeper::contains_secret_material(id)
}

fn oid(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn snapshot(root: &Path) -> Option<ReadonlySnapshotConnection> {
    let data = root.join(".decapod/data");
    if !state_runtime::is_sqlite_project(root) || data.canonicalize().ok()? != data {
        return None;
    }
    let mut bytes = 0;
    for suffix in ["", "-wal", "-journal", ".lock"] {
        let path = data.join(format!("decapod.db{suffix}"));
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.is_file() => bytes += meta.len(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !suffix.is_empty() => (),
            _ => return None,
        }
    }
    if bytes > 512 * 1024 * 1024 {
        return None;
    }
    open_sqlite_readonly(&data).ok()?
}

/// Strictly non-initializing open of an already-existing `<parent>/<project>.decapod` sidecar.
/// Never creates directories, never initializes Git repos, and never touches `decapod.db`.
fn open_existing_sidecar_readonly(root: &Path) -> Option<SidecarStateRepo> {
    let cfg = crate::cli::DecapodProjectConfig::load(root).ok()?;
    let target = state_migrate::resolve_project_state_target(root, &cfg.state).ok()?;
    if !memoria_core::git_transport::is_git_repository(&target.local_state_dir) {
        return None;
    }
    SidecarStateRepo::open(&target.local_state_dir)
        .ok()
        .map(SidecarStateRepo::local_only)
}

fn validate_decision_for_trace(
    acc: &AdoptedDecisionAccount,
    repo: &str,
    scope: &str,
) -> Option<()> {
    decide::validate_adopted_decision_account(acc).ok()?;
    let src = acc.advisory_source.as_ref()?;
    if acc.repo_id != repo
        || acc.scope != scope
        || src.scope != scope
        || acc.status == AdoptedDecisionStatus::Revoked
        || src.source_namespace != "knowledge"
        || !identifier(&src.stable_id)
        || !identifier(&acc.decision_id)
        || !identifier(&acc.decision_version)
    {
        return None;
    }
    Some(())
}

fn decision_sqlite(
    conn: &Connection,
    repo: &str,
    scope: &str,
    record: &str,
) -> Option<AdoptedDecisionAccount> {
    if !identifier(record) {
        return None;
    }
    let raw: String = conn
        .query_row(
            "SELECT rationale FROM decisions WHERE id=?1 AND length(CAST(rationale AS BLOB))<=8300",
            [record],
            |r| r.get(0),
        )
        .ok()?;
    let acc: AdoptedDecisionAccount =
        serde_json::from_str(raw.strip_prefix(decide::ADOPTED_DECISION_MARKER)?).ok()?;
    validate_decision_for_trace(&acc, repo, scope)?;
    Some(acc)
}

fn decision_sidecar(
    sidecar: &SidecarStateRepo,
    repo: &str,
    scope: &str,
    record: &str,
) -> Option<AdoptedDecisionAccount> {
    if !identifier(record) {
        return None;
    }
    let all = decide::read_adopted_decisions_sidecar(sidecar, Some(scope)).ok()?;
    let found = all.into_iter().find(|r| r.record_id == record)?;
    validate_decision_for_trace(&found.account, repo, scope)?;
    Some(found.account)
}

fn events_for(conn: &Connection, stream: &str, kind: &str) -> Option<Vec<events::StoredEvent>> {
    let (count, bytes): (i64, i64) = conn
        .query_row(
            "SELECT count(*), COALESCE(sum(length(CAST(payload AS BLOB))),0)
         FROM (SELECT payload FROM events WHERE stream=?1 AND event_type=?2 LIMIT 2049)",
            [stream, kind],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok()?;
    if count > 2048 || bytes > 4 * 1024 * 1024 {
        return None;
    }
    events::query_by_event_types_on_conn(conn, stream, &[kind]).ok()
}

struct Observations {
    source_digest: String,
    support_state: String,
    visible_corrections: Vec<Value>,
    derived_dependents: Vec<Value>,
    withheld_intermediate_detected: bool,
    events: Vec<(String, Value)>,
}

fn is_restricted_tags_csv(tags: &str) -> bool {
    tags.split(',').any(|tag| {
        matches!(
            tag.trim().to_ascii_lowercase().as_str(),
            "private" | "restricted" | "local-only"
        )
    })
}

fn is_restricted_tags_slice(tags: &[String]) -> bool {
    tags.iter().any(|tag| {
        matches!(
            tag.trim().to_ascii_lowercase().as_str(),
            "private" | "restricted" | "local-only"
        )
    })
}

fn visible_events_sqlite(
    root: &Path,
    conn: &Connection,
    id: &str,
    scope: &str,
) -> Option<Observations> {
    if !matches!(scope, "repo" | "root") || !identifier(id) {
        return None;
    }
    let loc = memoria_bridge::resolve_project_memoria_root(root).ok()?;
    match RepoMemoriaStore::trace_source(loc, id, scope)? {
        TraceSource::Project(data) => Some(Observations {
            source_digest: data.source_digest,
            support_state: data.support_state,
            visible_corrections: data.visible_corrections,
            derived_dependents: data.derived_dependents,
            withheld_intermediate_detected: data.withheld_intermediate_detected,
            events: data.events,
        }),
        TraceSource::Legacy => {
            let (tags, content, status, supersedes_id): (String, String, String, Option<String>) =
                conn.query_row(
                    "SELECT COALESCE(tags,''), content, status, supersedes_id FROM knowledge
                     WHERE id=?1 AND scope=?2 AND status IN ('active','superseded','archived','suppressed')
                     AND expires_ts IS NULL AND length(COALESCE(tags,''))<=4096
                     AND length(CAST(content AS BLOB))<=262144",
                    [id, scope],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .ok()?;
            if is_restricted_tags_csv(&tags) {
                return None;
            }
            let mut visible_corrections = Vec::new();
            if let Some(prev_id) = supersedes_id {
                visible_corrections.push(json!({
                    "direction": "supersedes",
                    "target_item_id": prev_id,
                }));
            }
            if let Ok(mut stmt) = conn.prepare(
                "SELECT id, status, COALESCE(tags,'') FROM knowledge WHERE supersedes_id=?1 AND scope=?2 AND expires_ts IS NULL LIMIT 32",
            ) && let Ok(rows) = stmt.query_map([id, scope], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            }) {
                for (succ_id, succ_status, succ_tags) in rows.flatten() {
                    if !is_restricted_tags_csv(&succ_tags)
                        && matches!(
                            succ_status.as_str(),
                            "active" | "superseded" | "archived" | "suppressed"
                        )
                    {
                        visible_corrections.push(json!({
                            "direction": "superseded_by",
                            "target_item_id": succ_id,
                            "status": succ_status,
                        }));
                    }
                }
            }
            Some(Observations {
                source_digest: sha256_hex(content.as_bytes()),
                support_state: status,
                visible_corrections,
                derived_dependents: Vec::new(),
                withheld_intermediate_detected: false,
                events: events_for(conn, events::KNOWLEDGE, "knowledge.stage_observation")?
                    .into_iter()
                    .filter_map(|e| Some((e.event_id, e.payload.get("observation")?.clone())))
                    .collect(),
            })
        }
    }
}

fn visible_events_sidecar(
    sidecar: &SidecarStateRepo,
    id: &str,
    scope: &str,
) -> Option<Observations> {
    if !matches!(scope, "repo" | "root") || !identifier(id) {
        return None;
    }
    let entries = sidecar.list_advisory_entries().ok()?;
    let target = entries.iter().find(|e| {
        let eid = e.entry_id.as_deref().unwrap_or(e.record_id.as_str());
        eid == id && e.scope == scope
    })?;
    if is_restricted_tags_slice(&target.tags)
        || target.expires_ts.is_some()
        || !matches!(
            target.status.as_str(),
            "active" | "superseded" | "archived" | "suppressed"
        )
    {
        return None;
    }
    let mut visible_corrections = Vec::new();
    if let Some(ref prev_id) = target.supersedes_id {
        visible_corrections.push(json!({
            "direction": "supersedes",
            "target_item_id": prev_id,
        }));
    }
    for other in &entries {
        if other.scope == scope
            && other.supersedes_id.as_deref() == Some(id)
            && !is_restricted_tags_slice(&other.tags)
            && other.expires_ts.is_none()
            && matches!(
                other.status.as_str(),
                "active" | "superseded" | "archived" | "suppressed"
            )
        {
            visible_corrections.push(json!({
                "direction": "superseded_by",
                "target_item_id": other.entry_id.as_deref().unwrap_or(other.record_id.as_str()),
                "status": other.status,
            }));
        }
    }
    let raw_obs = sidecar
        .list_control_records("knowledge_stage_observations", 2048)
        .ok()?;
    let events: Vec<(String, Value)> = raw_obs
        .into_iter()
        .filter_map(|rec| {
            let v = serde_json::from_str::<Value>(&rec.payload_json).ok()?;
            Some((rec.event_id, v))
        })
        .collect();
    Some(Observations {
        source_digest: sha256_hex(target.body.as_bytes()),
        support_state: target.status.clone(),
        visible_corrections,
        derived_dependents: Vec::new(),
        withheld_intermediate_detected: false,
        events,
    })
}

fn exact_source(decision: &AdoptedDecisionAccount, id: &str, rev: &str) -> bool {
    decision.advisory_source.as_ref().is_some_and(|src| {
        !src.partial_observation
            && !src.version_missing
            && src.stable_id == id
            && src.observed_version_or_digest.as_deref() == Some(rev)
    })
}

/// Resolve all coordinates from authoritative records at the time of reporting.
/// Historical reads never fill absent revisions using this lookup.
pub(crate) fn bind(
    root: &Path,
    store: &Store,
    obs: &ItemStageObservation,
    record: &str,
    candidate: &str,
) -> Option<Value> {
    let root = root.canonicalize().ok()?;
    if obs.stage != KnowledgeStage::Applied
        || obs.schema_version != OUTCOME_ATTRIBUTION_SCHEMA_VERSION
        || !identifier(&obs.task_id)
        || !identifier(&obs.item_revision)
        || !oid(candidate)
    {
        return None;
    }
    crate::load_project_config_if_present(&root).ok()?;
    let candidate_tree =
        run_git_stdout_trimmed(&root, &["show", "--no-patch", "--format=%T", candidate])?;
    if !oid(&candidate_tree) {
        return None;
    }
    let repo_id = compute_repo_id(&root);

    // Local sidecar route (no legacy decapod.db required!).
    if state_runtime::is_state_project(&root) {
        let sidecar = open_existing_sidecar_readonly(&root)?;
        let acc = decision_sidecar(&sidecar, &repo_id, &obs.eligible_scope, record)?;
        if !exact_source(&acc, &obs.item_id, &obs.item_revision) {
            return None;
        }
        visible_events_sidecar(&sidecar, &obs.item_id, &obs.eligible_scope)?;
        let task_revision = if let Some(active) = sidecar.get_task(&obs.task_id).ok().flatten() {
            active.revision as i64
        } else {
            let done = sidecar.get_completed_task(&obs.task_id).ok().flatten()?;
            done.final_revision as i64
        };
        return serde_json::to_value(Application {
            decision_record_id: record.into(),
            decision_id: acc.decision_id,
            decision_version: acc.decision_version,
            decision_digest: acc.decision_digest,
            task_revision,
            candidate: candidate.into(),
            candidate_tree,
            receipt_id: observation_id(obs),
            task_id: obs.task_id.clone(),
        })
        .ok();
    }

    if store.root.canonicalize().ok()? != root.join(".decapod/data") {
        return None;
    }
    let conn = snapshot(&root)?;
    let acc = decision_sqlite(&conn, &repo_id, &obs.eligible_scope, record)?;
    if !exact_source(&acc, &obs.item_id, &obs.item_revision) {
        return None;
    }
    visible_events_sqlite(&root, &conn, &obs.item_id, &obs.eligible_scope)?;
    let task_revision: i64 = conn
        .query_row(
            "SELECT revision FROM tasks WHERE id=?1",
            [&obs.task_id],
            |r| r.get(0),
        )
        .ok()?;
    serde_json::to_value(Application {
        decision_record_id: record.into(),
        decision_id: acc.decision_id,
        decision_version: acc.decision_version,
        decision_digest: acc.decision_digest,
        task_revision,
        candidate: candidate.into(),
        candidate_tree,
        receipt_id: observation_id(obs),
        task_id: obs.task_id.clone(),
    })
    .ok()
}

fn checked_application_with<F>(
    obs: &ItemStageObservation,
    record: &str,
    raw: Value,
    lookup_decision: F,
) -> Option<Application>
where
    F: FnOnce(&str) -> Option<AdoptedDecisionAccount>,
{
    let app: Application = serde_json::from_value(raw).ok()?;
    if obs.stage != KnowledgeStage::Applied
        || app.task_id != obs.task_id
        || app.receipt_id != record
        || app.task_revision < 0
        || !oid(&app.candidate)
        || !oid(&app.candidate_tree)
    {
        return None;
    }
    let acc = lookup_decision(&app.decision_record_id)?;
    (exact_source(&acc, &obs.item_id, &obs.item_revision)
        && acc.decision_id == app.decision_id
        && acc.decision_version == app.decision_version
        && acc.decision_digest == app.decision_digest)
        .then_some(app)
}

fn check_refs_sqlite(checks: &[events::StoredEvent], app: &Application, scope: &str) -> Vec<Value> {
    checks
        .iter()
        .filter_map(|ev| {
            let v = &ev.payload;
            (v["decision_record_id"] == app.decision_record_id
                && v["decision_id"] == app.decision_id
                && v["decision_version"] == app.decision_version
                && v["decision_digest"] == app.decision_digest
                && v["candidate_commit"] == app.candidate
                && v["candidate_tree"] == app.candidate_tree
                && v["scope"] == scope
                && v["evidence_ref"] == app.receipt_id
                && identifier(&ev.event_id)
                && v["passed"].is_boolean())
            .then(|| {
                json!({
                    "event_id": ev.event_id,
                    "passed": v["passed"],
                    "check_id": v.get("check_id").cloned().unwrap_or(Value::Null),
                    "obligation_id": v.get("obligation_id").cloned().unwrap_or(Value::Null),
                })
            })
        })
        .take(8)
        .collect()
}

fn check_refs_sidecar(
    checks: &[(String, decide::DecisionCheckObservationEvent)],
    app: &Application,
    scope: &str,
) -> Vec<Value> {
    checks
        .iter()
        .filter(|(ev_id, obs)| {
            obs.decision_record_id == app.decision_record_id
                && obs.decision_id == app.decision_id
                && obs.decision_version == app.decision_version
                && obs.decision_digest == app.decision_digest
                && obs.candidate_commit == app.candidate
                && obs.candidate_tree == app.candidate_tree
                && obs.scope == scope
                && obs.evidence_ref == app.receipt_id
                && identifier(ev_id)
        })
        .map(|(ev_id, obs)| {
            json!({
                "event_id": ev_id,
                "passed": obs.passed,
                "check_id": obs.check_id,
                "obligation_id": obs.obligation_id,
            })
        })
        .take(8)
        .collect()
}

fn report(status: &str) -> Value {
    json!({
        "schema_version": "decapod.knowledge-trace.v1",
        "status": status,
        "read_only": true,
        "authoritative": false,
        "corrections": "unsupported",
        "correction_paths": [],
        "derived_dependents": [],
        "coverage_incomplete": true,
        "rows": [],
        "next_cursor": null
    })
}

pub fn project(start: &Path, query: &TraceQuery) -> Value {
    project_visible(start, query).unwrap_or_else(|| report("unavailable"))
}

fn project_visible(start: &Path, q: &TraceQuery) -> Option<Value> {
    let loc = memoria_bridge::resolve_project_memoria_root(start).ok()?;
    let root = &loc.repo_root;
    let repo = compute_repo_id(root);
    if q.repo_id.as_ref().is_some_and(|r| r != &repo) {
        return Some(report("scope_denied"));
    }
    crate::load_project_config_if_present(root).ok()?;

    let backend_kind = state_runtime::effective_state_backend_for_project(root);
    match backend_kind {
        StateBackendKind::Cloud => return Some(report("unsupported")),
        StateBackendKind::Sidecar => {
            // Local sidecar route WITHOUT legacy SQLite: if sidecar repo is not initialized
            // on disk, return unavailable without creating any files or falling back!
            let sidecar = open_existing_sidecar_readonly(root)?;
            return project_from_sidecar(&sidecar, &repo, q);
        }
        StateBackendKind::Sqlite => {}
    }

    let conn = snapshot(root)?;
    let mut result = report("partial");
    let (id, rev) = if let Some(record) = q.decision_record_id.as_ref() {
        let account = decision_sqlite(&conn, &repo, &q.scope, record)?;
        let src = account.advisory_source?;
        let rev = src
            .observed_version_or_digest
            .filter(|s| !src.version_missing && identifier(s));
        result["decision_source"] = json!({
            "decision_record_id": record,
            "decision_id": account.decision_id,
            "decision_version": account.decision_version,
            "item_id": src.stable_id,
            "item_revision": rev,
            "partial_observation": src.partial_observation,
            "visibility_policy": account.visibility_policy,
        });
        (src.stable_id, rev)
    } else {
        (q.item_id.clone()?, Some(q.item_revision.clone()?))
    };
    if rev.as_deref().is_some_and(|s| !identifier(s)) {
        return None;
    }
    let observations = visible_events_sqlite(root, &conn, &id, &q.scope)?;
    let checks = events_for(&conn, events::VERIFICATION, "decision.check.observed");
    finalize_trace_projection(
        result,
        &repo,
        "sqlite_or_project_memoria",
        q,
        &id,
        rev,
        observations,
        checks.is_some(),
        |obs, event_id, raw_app| {
            checked_application_with(obs, event_id, raw_app, |rec_id| {
                decision_sqlite(&conn, &repo, &obs.eligible_scope, rec_id)
            })
        },
        |app| check_refs_sqlite(checks.as_deref().unwrap_or_default(), app, &q.scope),
    )
}

fn project_from_sidecar(sidecar: &SidecarStateRepo, repo: &str, q: &TraceQuery) -> Option<Value> {
    let mut result = report("partial");
    let (id, rev) = if let Some(record) = q.decision_record_id.as_ref() {
        let account = decision_sidecar(sidecar, repo, &q.scope, record)?;
        let src = account.advisory_source?;
        let rev = src
            .observed_version_or_digest
            .filter(|s| !src.version_missing && identifier(s));
        result["decision_source"] = json!({
            "decision_record_id": record,
            "decision_id": account.decision_id,
            "decision_version": account.decision_version,
            "item_id": src.stable_id,
            "item_revision": rev,
            "partial_observation": src.partial_observation,
            "visibility_policy": account.visibility_policy,
        });
        (src.stable_id, rev)
    } else {
        (q.item_id.clone()?, Some(q.item_revision.clone()?))
    };
    if rev.as_deref().is_some_and(|s| !identifier(s)) {
        return None;
    }
    let observations = visible_events_sidecar(sidecar, &id, &q.scope)?;
    let checks = decide::read_decision_check_observations_sidecar(sidecar).ok();
    finalize_trace_projection(
        result,
        repo,
        "local_sidecar",
        q,
        &id,
        rev,
        observations,
        checks.is_some(),
        |obs, event_id, raw_app| {
            checked_application_with(obs, event_id, raw_app, |rec_id| {
                decision_sidecar(sidecar, repo, &obs.eligible_scope, rec_id)
            })
        },
        |app| check_refs_sidecar(checks.as_deref().unwrap_or_default(), app, &q.scope),
    )
}

#[allow(clippy::too_many_arguments)]
fn finalize_trace_projection<FApp, FChecks>(
    mut result: Value,
    repo: &str,
    storage_route: &str,
    q: &TraceQuery,
    id: &str,
    rev: Option<String>,
    observations: Observations,
    checks_supported: bool,
    mut check_app: FApp,
    mut collect_checks: FChecks,
) -> Option<Value>
where
    FApp: FnMut(&ItemStageObservation, &str, Value) -> Option<Application>,
    FChecks: FnMut(&Application) -> Vec<Value>,
{
    let mut rows = BTreeMap::new();
    for (event_id, mut raw) in observations.events {
        let Ok(obs) = serde_json::from_value::<ItemStageObservation>(raw.clone()) else {
            continue;
        };
        if obs.schema_version != OUTCOME_ATTRIBUTION_SCHEMA_VERSION
            || !identifier(&obs.task_id)
            || obs.item_id != id
            || Some(&obs.item_revision) != rev.as_ref()
            || obs.eligible_scope != q.scope
            || observation_id(&obs) != event_id
        {
            continue;
        }
        let app = check_app(&obs, &event_id, raw["application"].take());
        if q.decision_record_id
            .as_ref()
            .is_some_and(|r| app.as_ref().map(|a| &a.decision_record_id) != Some(r))
        {
            continue;
        }
        let independent_checks = app.as_ref().map(&mut collect_checks).unwrap_or_default();
        let refs: Vec<_> = obs
            .evidence_refs
            .into_iter()
            .filter(|id| {
                identifier(id)
                    && ["ev_", "obs_", "proof_", "sha256:"]
                        .iter()
                        .any(|p| id.starts_with(p))
            })
            .take(8)
            .collect();
        let presentation = obs
            .presentation_id
            .as_deref()
            .filter(|p| identifier(p))
            .unwrap_or("unknown");
        let row = json!({
            "event_id": event_id,
            "item_id": id,
            "item_revision": rev,
            "task_id": obs.task_id,
            "eligible_scope": q.scope,
            "stage": obs.stage,
            "presentation": presentation,
            "evidence_refs": refs,
            "application": app,
            "independent_checks": independent_checks,
            "epistemic_status": "observation"
        });
        if let Some(prev) = rows.insert(event_id, row.clone())
            && prev != row
        {
            return None;
        }
    }
    let has_visible_corrections = !observations.visible_corrections.is_empty();
    let digest = sha256_hex(
        &serde_json::to_vec(&(
            repo,
            storage_route,
            &q.scope,
            id,
            &rev,
            &result["decision_source"],
            &observations.source_digest,
            &observations.support_state,
            &observations.visible_corrections,
            &observations.derived_dependents,
            observations.withheld_intermediate_detected,
            checks_supported,
            &rows,
        ))
        .ok()?,
    );
    let offset = match &q.cursor {
        None => 0,
        Some(cursor) => {
            let Some((key, n)) = cursor.rsplit_once('.') else {
                return Some(report("stale_cursor"));
            };
            let Some(n) = n
                .parse::<usize>()
                .ok()
                .filter(|n| key == digest && *n < rows.len())
            else {
                return Some(report("stale_cursor"));
            };
            n
        }
    };
    let limit = q.limit.clamp(1, 64);
    if offset + limit < rows.len() {
        result["next_cursor"] = json!(format!("{digest}.{}", offset + limit));
    }
    result["rows"] = Value::Array(rows.into_values().skip(offset).take(limit).collect());
    result["repo_id"] = json!(repo);
    result["storage_route"] = json!(storage_route);
    result["snapshot"] = json!(digest);
    result["support_state"] = json!(observations.support_state);
    result["corrections"] = json!(if has_visible_corrections {
        "local_visible_partial_external_unsupported"
    } else {
        "unsupported"
    });
    result["correction_paths"] = Value::Array(observations.visible_corrections);
    result["derived_dependents"] = Value::Array(observations.derived_dependents);
    result["withheld_intermediate_detected"] = json!(observations.withheld_intermediate_detected);
    result["coverage_incomplete"] = json!(true);
    result["checks"] = json!(if checks_supported {
        "supported"
    } else {
        "unavailable"
    });
    Some(result)
}

/// Plugin interface · Decision analysis consumer (#2737, #2765).
///
/// Strictly read-only compiled analyzer consuming the exact bounded `decapod.knowledge-trace.v1`
/// JSON response. Highlights ONLY actual recorded applications worth reviewing with versioned
/// evidence references, skips retrieved-only records, preserves missing independent checks
/// without fabricating verdicts, and performs zero mutations.
pub fn analyze_trace_for_review(trace_report: &Value) -> Value {
    let status = trace_report["status"].as_str().unwrap_or("unavailable");
    let rows = trace_report["rows"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut suggestions = Vec::new();
    let mut retrieved_only_skipped = 0usize;
    let mut unbound_applications_skipped = 0usize;

    for row in rows {
        let stage = row["stage"].as_str().unwrap_or("unknown");
        let app = &row["application"];
        if app.is_null() {
            if stage == "applied" {
                unbound_applications_skipped += 1;
            } else {
                retrieved_only_skipped += 1;
            }
            continue;
        }
        let item_id = row["item_id"].as_str().unwrap_or("");
        let item_rev = row["item_revision"].as_str();
        let checks = row["independent_checks"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let any_failed = checks.iter().any(|c| c["passed"].as_bool() == Some(false));
        let checks_missing = checks.is_empty();
        suggestions.push(json!({
            "task_id": row["task_id"],
            "review_priority": if any_failed { "observed_failed" } else if checks_missing { "evidence_missing_review" } else { "reassess_on_change" },
            "versioned_evidence_ref": {
                "item_id": item_id,
                "item_revision": item_rev,
                "decision_record_id": app["decision_record_id"],
                "decision_id": app["decision_id"],
                "decision_version": app["decision_version"],
                "decision_digest": app["decision_digest"],
                "candidate": app["candidate"],
                "candidate_tree": app["candidate_tree"],
                "receipt_id": app["receipt_id"],
                "task_revision": app["task_revision"],
                "evidence_refs": row["evidence_refs"],
            },
            "presentation": row["presentation"],
            "independent_checks_missing": checks_missing,
            "independent_checks": checks,
        }));
    }

    json!({
        "schema_version": "decapod.knowledge-trace-review.v1",
        "read_only": true,
        "authoritative": false,
        "source_status": status,
        "coverage_incomplete": trace_report["coverage_incomplete"].as_bool().unwrap_or(true),
        "retrieved_only_skipped": retrieved_only_skipped,
        "unbound_applications_skipped": unbound_applications_skipped,
        "review_suggestions": suggestions,
    })
}
