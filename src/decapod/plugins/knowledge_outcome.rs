//! Per-item knowledge stage attribution and deterministic matched-commit replay
//! evaluation over `<repo>/.decapod/memoria/` (`DecapodLabs/decapod#2627`).
//!
//! ## Let the Agent Work (LTAW) Deletion Record
//! - Deleted the standalone JSONL telemetry service (`OutcomeObservationStore` writing
//!   `knowledge_outcome_observations.jsonl`) and synthetic trial theater
//!   (`validate_and_publish_matched_trials` fabricating `MatchedTrialRun` structs).
//! - Folded per-item stage observations directly into canonical `.decapod/memoria/events/`
//!   (and legacy `events` stream pre-cutover), reusing existing observation and retrieval
//!   feedback surfaces with zero new telemetry service.

use crate::core::error::DecapodError;
use crate::core::events;
use crate::core::store::Store;
use crate::plugins::memoria_bridge::{MemoriaKnowledgeEvent, RepoMemoriaStore};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub const OUTCOME_ATTRIBUTION_SCHEMA_VERSION: &str = "decapod.knowledge-outcome.v2";

/// Distinct per-item lifecycle stages (#2627).
/// Exposure (`Discovered`/`Retrieved`/`Considered`) and unverified `Applied` NEVER
/// credit success; only `Verified` or `Evaluated` with independent `evidence_refs` do.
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
    /// (#2737, #2788). A presentation change creates no new knowledge revision or corroboration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presentation_id: Option<String>,
}

impl ItemStageObservation {
    /// True ONLY when independently verified/evaluated with non-empty `evidence_refs`.
    /// Never credits exposure (`Discovered`/`Retrieved`/`Considered`) or self-report alone.
    pub fn credits_success(&self) -> bool {
        matches!(
            self.stage,
            KnowledgeStage::Verified | KnowledgeStage::Evaluated
        ) && self.polarity == ItemFeedbackPolarity::Positive
            && !self.evidence_refs.is_empty()
    }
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
    let binding = crate::core::observability_projections::source_provenance::knowledge_trace::bind(
        repo_root,
        store,
        obs,
        decision_record_id,
        candidate,
    )
    .ok_or_else(|| {
        DecapodError::ValidationError(
            "KNOWLEDGE_APPLICATION_UNBOUND: expected a visible, exact source, task, decision and candidate"
                .into(),
        )
    })?;
    append_observation(repo_root, store, obs, Some(binding))
}

pub(crate) fn observation_id(obs: &ItemStageObservation) -> String {
    format!(
        "obs_{}",
        &crate::plugins::memoria_bridge::sha256_hex(obs.idempotency_key.as_bytes())[..24]
    )
}

fn append_observation(
    repo_root: &Path,
    store: &Store,
    obs: &ItemStageObservation,
    application: Option<serde_json::Value>,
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
            return Ok(false); // Idempotent retry deduplicated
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

    // Local sidecar state repository route (zero legacy decapod.db!) (#2737).
    if crate::core::state_runtime::is_state_project(repo_root) {
        use crate::core::state_backend::{AuditDatasetLog, GovernanceAuditRecord};
        let sidecar = crate::core::state_runtime::open_sidecar_for_project(repo_root)?;
        let existing_records =
            sidecar.list_control_records("knowledge_stage_observations", 2048)?;
        if let Some(existing) = existing_records.iter().find(|r| r.event_id == event_id) {
            let existing_val = serde_json::from_str::<serde_json::Value>(&existing.payload_json)
                .unwrap_or(serde_json::Value::Null);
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

    // Legacy SQLite route with idempotency conflict check.
    let db_path = store.root.join(crate::core::schemas::LOCAL_DB_NAME);
    if db_path.is_file()
        && let Ok(conn) = crate::core::db::Connection::open(&db_path)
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
        &serde_json::json!({
            "event_id": event_id,
            "ts": obs.ts,
            "event_type": "knowledge.stage_observation",
            "observation": payload,
        }),
    )?;
    Ok(true)
}

/// Load all per-item stage observations from `.decapod/memoria/events/`.
pub fn load_item_stage_observations(
    repo_root: &Path,
) -> Result<Vec<ItemStageObservation>, DecapodError> {
    let memoria = RepoMemoriaStore::open_project(repo_root)?;
    let mat = memoria.materialize_state()?;
    let mut out = Vec::new();
    for ev in mat.events {
        if ev.event_type == "knowledge.stage_observation"
            && let Ok(obs) = serde_json::from_value::<ItemStageObservation>(ev.payload)
        {
            out.push(obs);
        }
    }
    out.sort_by(|a, b| a.idempotency_key.cmp(&b.idempotency_key));
    Ok(out)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ItemAttributionSummary {
    pub item_id: String,
    pub item_revision: String,
    pub stage_counts: BTreeMap<String, usize>,
    pub verified_successes: usize,
    pub item_specific_negatives: usize,
    pub stale_revision_negatives_ignored: usize,
}

/// Summarize per-item attribution bound strictly to the current `(item_id, current_revision)`.
///
/// Guarantees (#2627):
/// - Unrelated task failures NEVER penalize ignored (`B`) or truncated (`C`) items.
/// - Negative feedback bound to an older `item_revision` does NOT poison a corrected/superseded
///   revision (`stale_revision_negatives_ignored`).
/// - Exposure (`Discovered`/`Retrieved`/`Considered`) never increments `verified_successes`.
/// - Feedback counts never alter epistemic authority.
pub fn summarize_item_attribution(
    observations: &[ItemStageObservation],
    item_id: &str,
    current_revision: &str,
) -> ItemAttributionSummary {
    let mut summary = ItemAttributionSummary {
        item_id: item_id.to_string(),
        item_revision: current_revision.to_string(),
        ..Default::default()
    };
    let mut seen_keys = BTreeSet::new();
    for obs in observations {
        if obs.item_id != item_id || !seen_keys.insert(&obs.idempotency_key) {
            continue;
        }
        if obs.item_revision != current_revision {
            if obs.polarity == ItemFeedbackPolarity::Negative {
                summary.stale_revision_negatives_ignored += 1;
            }
            continue;
        }
        let stage_name = serde_json::to_value(obs.stage)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| "unknown".to_string());
        *summary.stage_counts.entry(stage_name).or_default() += 1;
        if obs.credits_success() {
            summary.verified_successes += 1;
        }
        if obs.polarity == ItemFeedbackPolarity::Negative {
            summary.item_specific_negatives += 1;
        }
    }
    summary
}

/// Three replay arms evaluated from identical base commits (#2627).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum ReplayArm {
    RecallDisabled,
    LegacySqliteRecall,
    RepoMemoriaRecall,
}

/// Measured result of a single deterministic task replay run under one arm.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MatchedReplayRun {
    pub task_id: String,
    pub base_commit: String,
    pub arm: ReplayArm,
    pub repeated_failed_attempts: usize,
    pub human_interventions: usize,
    pub independent_check_passed: bool,
    pub citations_total: usize,
    pub citations_accurate: usize,
    pub abstained: bool,
    pub latency_us: u64,
    pub serialized_bytes: usize,
    /// Actual measured tokens when reported by a runtime tokenizer; `None` if unavailable.
    pub measured_tokens: Option<usize>,
    /// Separate heuristic token estimate (`serialized_bytes / 4`), never conflated with measured.
    pub estimated_tokens: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ReplayArmReport {
    pub arm: ReplayArm,
    pub total_tasks: usize,
    pub passed_tasks: usize,
    pub failed_tasks: usize,
    pub total_repeated_failed_attempts: usize,
    pub total_human_interventions: usize,
    pub citation_accuracy_num: usize,
    pub citation_accuracy_den: usize,
    pub abstentions: usize,
    pub total_latency_us: u64,
    pub total_serialized_bytes: usize,
    pub total_measured_tokens: Option<usize>,
    pub total_estimated_tokens: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MatchedReplayReport {
    pub schema_version: String,
    pub base_commit: String,
    pub arms: Vec<ReplayArmReport>,
}

/// Aggregate matched-commit replay runs across arms, rejecting mismatched commits or
/// unbalanced denominators fail-closed (#2627).
pub fn evaluate_matched_replay(
    runs: &[MatchedReplayRun],
) -> Result<MatchedReplayReport, DecapodError> {
    if runs.is_empty() {
        return Err(DecapodError::ValidationError(
            "MATCHED_REPLAY_EMPTY: at least one replay run is required".into(),
        ));
    }
    let base_commit = runs[0].base_commit.clone();
    let mut by_arm: BTreeMap<ReplayArm, Vec<&MatchedReplayRun>> = BTreeMap::new();
    for r in runs {
        if r.base_commit != base_commit {
            return Err(DecapodError::ValidationError(format!(
                "MATCHED_REPLAY_COMMIT_MISMATCH: run '{}' used commit '{}' != '{}'",
                r.task_id, r.base_commit, base_commit
            )));
        }
        by_arm.entry(r.arm).or_default().push(r);
    }

    let expected_tasks: BTreeSet<&str> = by_arm
        .values()
        .next()
        .map(|v| v.iter().map(|r| r.task_id.as_str()).collect())
        .unwrap_or_default();

    let mut arms = Vec::new();
    for (arm, arm_runs) in by_arm {
        let arm_tasks: BTreeSet<&str> = arm_runs.iter().map(|r| r.task_id.as_str()).collect();
        if arm_tasks != expected_tasks {
            return Err(DecapodError::ValidationError(format!(
                "MATCHED_REPLAY_TASK_MISMATCH: arm {:?} task set differs from baseline arm",
                arm
            )));
        }
        let total_tasks = arm_runs.len();
        let passed_tasks = arm_runs
            .iter()
            .filter(|r| r.independent_check_passed)
            .count();
        let failed_tasks = total_tasks - passed_tasks;
        let all_measured = arm_runs.iter().all(|r| r.measured_tokens.is_some());
        let total_measured_tokens = if all_measured {
            Some(
                arm_runs
                    .iter()
                    .map(|r| r.measured_tokens.unwrap_or(0))
                    .sum(),
            )
        } else {
            None
        };
        arms.push(ReplayArmReport {
            arm,
            total_tasks,
            passed_tasks,
            failed_tasks,
            total_repeated_failed_attempts: arm_runs
                .iter()
                .map(|r| r.repeated_failed_attempts)
                .sum(),
            total_human_interventions: arm_runs.iter().map(|r| r.human_interventions).sum(),
            citation_accuracy_num: arm_runs.iter().map(|r| r.citations_accurate).sum(),
            citation_accuracy_den: arm_runs.iter().map(|r| r.citations_total).sum(),
            abstentions: arm_runs.iter().filter(|r| r.abstained).count(),
            total_latency_us: arm_runs.iter().map(|r| r.latency_us).sum(),
            total_serialized_bytes: arm_runs.iter().map(|r| r.serialized_bytes).sum(),
            total_measured_tokens,
            total_estimated_tokens: arm_runs.iter().map(|r| r.estimated_tokens).sum(),
        });
    }

    Ok(MatchedReplayReport {
        schema_version: OUTCOME_ATTRIBUTION_SCHEMA_VERSION.to_string(),
        base_commit,
        arms,
    })
}
