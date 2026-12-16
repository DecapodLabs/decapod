//! Structured read-only agent activity, custody, witnessed-vs-declared path,
//! and proof timelines projection (#1713, #860).

use crate::core::error::DecapodError;
use crate::core::governance_document::{self, GOVERNANCE_PATH};
use crate::core::observability_projections::qualification::{
    AuthorityEvidenceClass, BoundedCoverage, EndpointSemantics, TotalsSemantics,
    apply_remote_task_read_outcome, build_bounded_coverage, build_endpoint_semantics,
    resolve_and_validate_backend_profile, validate_requested_schema_version,
};
use crate::core::observability_projections::snapshot::{
    OBSERVE_SCHEMA_VERSION, ObservationSnapshot, capture_observation_with, is_cloud_backend,
    load_raw_governance_json_readonly, read_tasks_readonly_for_backend, run_git_stdout_trimmed,
};
use crate::core::observability_projections::specs::inspect_validation_receipt_value;
use crate::core::projection_budget::{
    EventProjectionQuery, ProjectionBudget, project_events_read_only,
};
use crate::core::trace;
use crate::core::trajectory::{self, TrajectoryArtifact, TrajectoryLoopStatus};
use crate::plugins::knowledge::{
    TemporalFacets, TemporalLineageRef, TemporalPrecision, classify_temporal_string,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimelineProjectionQuery {
    #[serde(default)]
    pub after_seq: u64,
    #[serde(default = "default_timeline_limit")]
    pub limit: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_schema_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend_profile: Option<String>,
}

impl Default for TimelineProjectionQuery {
    fn default() -> Self {
        Self {
            after_seq: 0,
            limit: default_timeline_limit(),
            stream: None,
            expected_schema_version: None,
            backend_profile: None,
        }
    }
}

fn default_timeline_limit() -> usize {
    256
}

/// Explicit provenance / trust class for every timeline event (#1713).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TrustClass {
    /// Independently observed by the kernel-mediated runner (`observed-path.json`).
    Witnessed,
    /// Self-reported by an agent in trajectory/plan/claim fields; uncorroborated.
    Declared,
    /// Immutable repository/SQLite record (e.g. Git commit, SQLite event row).
    RecordedFact,
    /// Derived heuristic; visibly distinct from authoritative state.
    Inferred,
    /// Missing or unverifiable provenance.
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProofApplicability {
    Proven,
    NotProven,
    Failed,
    Stale,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TimelineEntry {
    pub event_id: String,
    pub sequence: u64,
    pub timestamp: String,
    pub stage: String,
    pub actor: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_intent_uri: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_generation: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_revision: Option<String>,
    pub trust_class: TrustClass,
    pub corroborated: bool,
    pub claimed_action: String,
    pub observed_transition: String,
    pub proof_applicability: ProofApplicability,
    pub source_ref: String,
    /// Separated temporal facets distinguishing event, observation/recording,
    /// source revision, and decision effective/revoked times (#2051).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temporal: Option<TemporalFacets>,
    /// Evolution lineage identity bound to `(repository, stream, sequence)` +
    /// `event_id`, `source_revision`, `task_revision`, and `custody_generation`
    /// rather than SQL `rowid` or globally ordered sequence numbers (#2051).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lineage: Option<TemporalLineageRef>,
}

/// Explicit bounded history and coordinate separation markers on the activity
/// timeline projection (#2051).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TimelineHistoryMarkers {
    pub gap_detected: bool,
    pub partial_history: bool,
    pub compacted_history: bool,
    /// Explicitly true: the captured `ObservationSnapshot` represents live
    /// current state and cannot be relabeled as historical state.
    pub current_snapshot_only: bool,
    pub independent_coordinates: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marker_reasons: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TimelineIntegrityFinding {
    pub code: String,
    pub severity: String,
    pub detail: String,
    pub source_ref: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ObjectiveEvidenceEdge {
    pub intent_id: String,
    pub task_id: Option<String>,
    pub claim_id: Option<String>,
    pub evidence_ref: Option<String>,
    pub proof_applicability: ProofApplicability,
    pub broken: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub broken_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TimelineCursor {
    pub stream: String,
    pub after_seq: u64,
    pub next_seq: u64,
    pub retention_floor_seq: u64,
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ActivityTimelineProjection {
    pub schema_version: String,
    pub read_only: bool,
    pub authoritative: bool,
    #[serde(default)]
    pub endpoint_semantics: EndpointSemantics,
    #[serde(default)]
    pub coverage: BoundedCoverage,
    pub snapshot: ObservationSnapshot,
    pub history_intact: bool,
    pub witnessed_path_present: bool,
    pub declared_only_count: usize,
    pub witnessed_count: usize,
    pub integrity_findings: Vec<TimelineIntegrityFinding>,
    pub entries: Vec<TimelineEntry>,
    pub objective_evidence_graph: Vec<ObjectiveEvidenceEdge>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub task_external_intent_uris: BTreeMap<String, String>,
    pub cursor: TimelineCursor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_markers: Option<TimelineHistoryMarkers>,
}

fn load_observed_path_judgment(repo_root: &Path) -> Option<trajectory::path::Judgment> {
    let candidates = [
        repo_root.join(".decapod/managed/artifacts/validation/observed-path.json"),
        repo_root.join(".decapod/data/validation/observed-path.json"),
        repo_root.join(".decapod/observed-path.json"),
    ];
    for candidate in candidates {
        if candidate.exists()
            && let Ok(bytes) = fs::read(&candidate)
            && let Ok(judgment) = serde_json::from_slice::<trajectory::path::Judgment>(&bytes)
        {
            return Some(judgment);
        }
    }
    // Also check `.decapod/governance.json#/sections/observed_path` when embedded.
    if let Ok(Some(doc)) = governance_document::load(repo_root)
        && let Some(val) = doc.sections.get("observed_path")
        && let Ok(judgment) = serde_json::from_value::<trajectory::path::Judgment>(val.clone())
    {
        return Some(judgment);
    }
    None
}

fn verify_trajectory_integrity(
    traj: &TrajectoryArtifact,
    findings: &mut Vec<TimelineIntegrityFinding>,
) {
    // 1. Recompute trajectory artifact hash if present to catch silent edits/tampering.
    if !traj.artifact_hash.is_empty()
        && let Ok(expected) = traj.computed_hash_hex()
        && expected != traj.artifact_hash
    {
        findings.push(TimelineIntegrityFinding {
            code: "TRAJECTORY_HASH_MISMATCH".to_string(),
            severity: "error".to_string(),
            detail: format!(
                "recorded trajectory artifact_hash '{}' does not match recomputed '{}'; declared history may have been altered",
                traj.artifact_hash, expected
            ),
            source_ref: format!("{GOVERNANCE_PATH}#/sections/trajectory"),
        });
    }

    // 2. Check contiguous retry attempts per loop_id so removing/replacing an
    // earlier failed attempt is deterministically exposed (#1713 negative test!).
    let mut attempts_by_loop: BTreeMap<&str, Vec<u32>> = BTreeMap::new();
    for l in &traj.loops {
        attempts_by_loop
            .entry(l.loop_id.as_str())
            .or_default()
            .push(l.attempt);
    }
    for (loop_id, mut attempts) in attempts_by_loop {
        attempts.sort_unstable();
        if attempts.first().copied() != Some(1) {
            findings.push(TimelineIntegrityFinding {
                code: "MISSING_INITIAL_LOOP_ATTEMPT".to_string(),
                severity: "error".to_string(),
                detail: format!(
                    "loop '{loop_id}' starts at attempt {:?} instead of 1; earlier attempt(s) removed or missing",
                    attempts.first()
                ),
                source_ref: format!("{GOVERNANCE_PATH}#/sections/trajectory/loops/{loop_id}"),
            });
        }
        for pair in attempts.windows(2) {
            if pair[1] == pair[0] {
                findings.push(TimelineIntegrityFinding {
                    code: "DUPLICATE_LOOP_ATTEMPT".to_string(),
                    severity: "error".to_string(),
                    detail: format!(
                        "loop '{loop_id}' contains duplicate attempt {}; possible replaced history",
                        pair[0]
                    ),
                    source_ref: format!("{GOVERNANCE_PATH}#/sections/trajectory/loops/{loop_id}"),
                });
            } else if pair[1] != pair[0] + 1 {
                findings.push(TimelineIntegrityFinding {
                    code: "NON_CONTIGUOUS_LOOP_ATTEMPTS".to_string(),
                    severity: "error".to_string(),
                    detail: format!(
                        "loop '{loop_id}' has gap between attempt {} and {}; earlier failed attempt may have been omitted",
                        pair[0], pair[1]
                    ),
                    source_ref: format!("{GOVERNANCE_PATH}#/sections/trajectory/loops/{loop_id}"),
                });
            }
        }
    }

    // 3. Check custody_event_id links exist in recorded custody events (forged linked event detection!).
    let known_custody_ids: BTreeSet<String> = traj
        .custody
        .events
        .iter()
        .map(|e| e.event_id.clone())
        .collect();
    for l in &traj.loops {
        if let Some(ref cid) = l.custody_event_id
            && !known_custody_ids.contains(cid)
        {
            findings.push(TimelineIntegrityFinding {
                code: "FORGED_OR_DANGLING_CUSTODY_LINK".to_string(),
                severity: "error".to_string(),
                detail: format!(
                    "loop '{}' attempt {} references custody_event_id '{}' which is absent from canonical custody ledger",
                    l.loop_id, l.attempt, cid
                ),
                source_ref: format!("{GOVERNANCE_PATH}#/sections/trajectory/loops/{}", l.loop_id),
            });
        }
    }
}

fn verify_observed_path_chain(
    judgment: &trajectory::path::Judgment,
    findings: &mut Vec<TimelineIntegrityFinding>,
) {
    let mut expected_prev: Option<String> = None;
    let mut expected_seq: u64 = 1;
    for ev in &judgment.events {
        if ev.sequence != expected_seq {
            findings.push(TimelineIntegrityFinding {
                code: "WITNESSED_PATH_SEQUENCE_GAP".to_string(),
                severity: "error".to_string(),
                detail: format!(
                    "witnessed event '{}' has sequence {} (expected {})",
                    ev.event_id, ev.sequence, expected_seq
                ),
                source_ref: "observed-path.json".to_string(),
            });
        }
        if ev.previous != expected_prev {
            findings.push(TimelineIntegrityFinding {
                code: "WITNESSED_PATH_BROKEN_CHAIN".to_string(),
                severity: "error".to_string(),
                detail: format!(
                    "witnessed event '{}' links to {:?} instead of expected previous {:?}",
                    ev.event_id, ev.previous, expected_prev
                ),
                source_ref: "observed-path.json".to_string(),
            });
        }
        expected_prev = Some(ev.event_id.clone());
        expected_seq = ev.sequence.saturating_add(1);
    }
}

/// Reconstruct a deterministic, read-only multi-agent activity, custody, and
/// proof timeline from a single consistent snapshot (#1713).
pub fn project_activity_timeline(
    repo_root: &Path,
    query: &TimelineProjectionQuery,
) -> Result<ActivityTimelineProjection, DecapodError> {
    validate_requested_schema_version(query.expected_schema_version.as_deref())?;
    resolve_and_validate_backend_profile(repo_root, query.backend_profile.as_deref())?;
    let is_cloud = is_cloud_backend(repo_root);
    let limit = query.limit.clamp(1, 1024);
    let stream = query.stream.clone().unwrap_or_else(|| "todo".to_string());

    let (snapshot, inner) = capture_observation_with(repo_root, |root, data_root| {
        let doc = governance_document::load(root).ok().flatten();
        let raw_gov = load_raw_governance_json_readonly(root);
        let traj = trajectory::load_trajectory_cookie(root)
            .ok()
            .flatten()
            .or_else(|| {
                raw_gov
                    .as_ref()
                    .and_then(|v| v.get("sections"))
                    .and_then(|s| s.get("trajectory"))
                    .and_then(|t| serde_json::from_value::<TrajectoryArtifact>(t.clone()).ok())
            });
        let observed_path = load_observed_path_judgment(root);
        let tasks_outcome = read_tasks_readonly_for_backend(root, data_root, is_cloud, 256);
        let tasks = tasks_outcome.tasks.clone();

        let events_page = if is_cloud {
            None
        } else {
            let mut ev_query = EventProjectionQuery::for_stream(&stream);
            ev_query.after_seq = query.after_seq;
            ev_query.budget = ProjectionBudget {
                max_rows: limit.min(256),
                ..ProjectionBudget::default()
            };
            project_events_read_only(data_root, &ev_query).ok()
        };

        Ok((
            doc,
            raw_gov,
            traj,
            observed_path,
            tasks,
            tasks_outcome,
            events_page,
        ))
    })?;

    let (doc, raw_gov, traj, observed_path, tasks, tasks_outcome, events_page) = inner;
    let mut findings = Vec::new();
    let mut entries = Vec::new();
    let mut seq_counter: u64 = 1;

    let policy_rev = doc
        .as_ref()
        .and_then(|d| d.change.as_ref().map(|c| c.id.clone()));
    let deterministic_gov_ts = doc
        .as_ref()
        .and_then(|d| d.sections.get("plan"))
        .and_then(|p| p.get("updated_at"))
        .and_then(|v| v.as_str())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| "governance:recorded".to_string());
    let repo_id = snapshot.repository.repo_id.clone();
    let recorded_gov_ts =
        (deterministic_gov_ts != "governance:recorded").then(|| deterministic_gov_ts.clone());
    let head_rev = snapshot
        .worktree
        .head_commit
        .as_ref()
        .map(|sha| format!("git:commit:{sha}"));
    let task_meta_by_id: BTreeMap<String, (i64, i64)> = tasks
        .iter()
        .map(|t| (t.id.clone(), (t.revision, t.lease_generation)))
        .collect();
    let declared_temporal = || TemporalFacets {
        event_time: None,
        event_time_precision: TemporalPrecision::Unknown,
        observed_at: None,
        recorded_at: recorded_gov_ts.clone(),
        source_revision: head_rev.clone(),
        decision_effective_at: None,
        decision_revoked_at: None,
        uncertainty_flags: vec!["event_time_unknown".to_string()],
    };

    // 1. Intent / custody events
    if let Some(ref traj) = traj {
        verify_trajectory_integrity(traj, &mut findings);

        entries.push(TimelineEntry {
            event_id: format!("intent:{}", traj.run_id),
            sequence: seq_counter,
            timestamp: deterministic_gov_ts.clone(),
            stage: "human_request".to_string(),
            actor: "human_or_caller".to_string(),
            task_id: traj.task_id.clone(),
            intent_id: traj.intent_id.clone(),
            lease_generation: None,
            policy_revision: policy_rev.clone(),
            trust_class: TrustClass::Declared,
            corroborated: false,
            claimed_action: trace::redact_string(&traj.original_intent),
            observed_transition: "intent_recorded".to_string(),
            proof_applicability: ProofApplicability::NotProven,
            source_ref: format!("{GOVERNANCE_PATH}#/sections/trajectory/original_intent"),
            temporal: Some(declared_temporal()),
            lineage: None,
            external_intent_uri: None,
        });
        seq_counter += 1;

        if traj.derived_intent != traj.original_intent {
            entries.push(TimelineEntry {
                event_id: format!("interpretation:{}", traj.run_id),
                sequence: seq_counter,
                timestamp: deterministic_gov_ts.clone(),
                stage: "interpretation".to_string(),
                actor: "agent".to_string(),
                task_id: traj.task_id.clone(),
                intent_id: traj.intent_id.clone(),
                lease_generation: None,
                policy_revision: policy_rev.clone(),
                trust_class: TrustClass::Declared,
                corroborated: false,
                claimed_action: trace::redact_string(&traj.derived_intent),
                observed_transition: "agent_interpretation_recorded".to_string(),
                proof_applicability: ProofApplicability::NotProven,
                source_ref: format!("{GOVERNANCE_PATH}#/sections/trajectory/derived_intent"),
                temporal: Some(declared_temporal()),
                lineage: None,
                external_intent_uri: None,
            });
            seq_counter += 1;
        }

        // Trajectory loops: strictly `Declared` unless corroborated by witnessed path.
        for l in &traj.loops {
            let stage = match l.status {
                TrajectoryLoopStatus::Failed | TrajectoryLoopStatus::Blocked => {
                    "refused_transition"
                }
                TrajectoryLoopStatus::Retrying => "remediation",
                TrajectoryLoopStatus::Passed => "rule_check",
                TrajectoryLoopStatus::Open => "interpretation",
            };
            let applicability = match l.status {
                TrajectoryLoopStatus::Failed | TrajectoryLoopStatus::Blocked => {
                    ProofApplicability::Failed
                }
                TrajectoryLoopStatus::Passed => ProofApplicability::NotProven, // declared grader != witnessed proof
                _ => ProofApplicability::Unknown,
            };
            entries.push(TimelineEntry {
                event_id: format!("loop:{}:attempt:{}", l.loop_id, l.attempt),
                sequence: seq_counter,
                timestamp: deterministic_gov_ts.clone(),
                stage: stage.to_string(),
                actor: format!("{:?}", l.trigger).to_ascii_lowercase(),
                task_id: traj.task_id.clone(),
                intent_id: Some(l.intent_id.clone()),
                lease_generation: None,
                policy_revision: policy_rev.clone(),
                trust_class: TrustClass::Declared,
                corroborated: false,
                claimed_action: if l.tool_calls.is_empty() {
                    format!("{:?} attempt {}", l.loop_type, l.attempt)
                } else {
                    trace::redact_string(&l.tool_calls.join(", "))
                },
                observed_transition: format!(
                    "loop_status={:?}, grader={:?}",
                    l.status, l.grader_result
                )
                .to_ascii_lowercase(),
                proof_applicability: applicability,
                source_ref: format!(
                    "{GOVERNANCE_PATH}#/sections/trajectory/loops/{}/{}",
                    l.loop_id, l.attempt
                ),
                temporal: Some(declared_temporal()),
                lineage: None,
                external_intent_uri: None,
            });
            seq_counter += 1;
        }
    }

    // 2. Witnessed native proof path (#1767 correlation!)
    let witnessed_path_present = observed_path.is_some();
    if let Some(ref judgment) = observed_path {
        verify_observed_path_chain(judgment, &mut findings);
        let binding_actor = judgment
            .binding
            .as_ref()
            .map(|b| b.actor.clone())
            .unwrap_or_else(|| "kernel_mediated_native_runner".to_string());
        let binding_lease = judgment.binding.as_ref().map(|b| b.lease_generation);
        let binding_rev = judgment
            .binding
            .as_ref()
            .map(|b| b.instruction_revision.clone())
            .or_else(|| policy_rev.clone());
        let binding_head_rev = judgment
            .binding
            .as_ref()
            .map(|b| format!("git:commit:{}", b.subject.head_revision));
        let head_matches = judgment
            .binding
            .as_ref()
            .and_then(|b| {
                snapshot
                    .worktree
                    .head_commit
                    .as_deref()
                    .map(|h| b.subject.head_revision == h)
            })
            .unwrap_or(false);

        for ev in &judgment.events {
            let applicability = if !head_matches {
                ProofApplicability::Stale
            } else if ev.outcome.eq_ignore_ascii_case("pass")
                || ev.outcome.eq_ignore_ascii_case("success")
                || ev.outcome.eq_ignore_ascii_case("authorized")
            {
                ProofApplicability::Proven
            } else if ev.outcome.eq_ignore_ascii_case("fail")
                || ev.outcome.eq_ignore_ascii_case("failed")
                || ev.outcome.eq_ignore_ascii_case("denied")
            {
                ProofApplicability::Failed
            } else {
                ProofApplicability::Unknown
            };
            entries.push(TimelineEntry {
                event_id: format!("witnessed:{}", ev.event_id),
                sequence: seq_counter,
                timestamp: deterministic_gov_ts.clone(),
                stage: "validation".to_string(),
                actor: binding_actor.clone(),
                task_id: traj.as_ref().and_then(|t| t.task_id.clone()),
                intent_id: traj.as_ref().and_then(|t| t.intent_id.clone()),
                lease_generation: binding_lease,
                policy_revision: binding_rev.clone(),
                trust_class: TrustClass::Witnessed,
                corroborated: true,
                claimed_action: format!("{}:{}", ev.kind, ev.check.job),
                observed_transition: format!("witnessed_outcome={}", ev.outcome),
                proof_applicability: applicability,
                source_ref: format!("observed-path.json#seq:{}", ev.sequence),
                temporal: Some(TemporalFacets {
                    event_time: None,
                    event_time_precision: TemporalPrecision::Unknown,
                    observed_at: None,
                    recorded_at: recorded_gov_ts.clone(),
                    source_revision: binding_head_rev.clone(),
                    decision_effective_at: None,
                    decision_revoked_at: None,
                    uncertainty_flags: vec!["event_time_unknown".to_string()],
                }),
                lineage: Some(TemporalLineageRef {
                    repository: Some(repo_id.clone()),
                    stream: "witnessed_path".to_string(),
                    sequence: ev.sequence,
                    event_id: ev.event_id.clone(),
                    source_revision: binding_head_rev.clone(),
                    task_revision: None,
                    custody_generation: binding_lease,
                }),
                external_intent_uri: None,
            });
            seq_counter += 1;
        }
    }

    // 3. SQLite task/lifecycle events (bounded cursor from projection_budget!)
    let mut cursor = TimelineCursor {
        stream: stream.clone(),
        after_seq: query.after_seq,
        next_seq: query.after_seq,
        retention_floor_seq: 0,
        has_more: false,
    };
    let mut stream_gap_detected = false;
    let mut marker_reasons = Vec::new();
    if let Some(page) = events_page {
        cursor = TimelineCursor {
            stream: page.cursor.stream,
            after_seq: page.cursor.after_seq,
            next_seq: page.cursor.next_seq,
            retention_floor_seq: page.cursor.retention_floor_seq,
            has_more: page.cursor.has_more,
        };
        if cursor.retention_floor_seq > 0 {
            marker_reasons.push(format!(
                "stream '{}' compacted through seq {}",
                cursor.stream, cursor.retention_floor_seq
            ));
        }
        let mut expected_seq = cursor
            .after_seq
            .max(cursor.retention_floor_seq)
            .saturating_add(1);
        for ev in page.items {
            if ev.seq > expected_seq {
                stream_gap_detected = true;
                marker_reasons.push(format!(
                    "stream '{}' sequence gap between {} and {}",
                    ev.stream, expected_seq, ev.seq
                ));
            }
            expected_seq = ev.seq.saturating_add(1);
            let inner = ev.payload.get("payload").unwrap_or(&ev.payload);
            let task_id = ev
                .payload
                .get("task_id")
                .or_else(|| inner.get("task_id"))
                .or_else(|| ev.payload.get("id"))
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned);
            let (ev_time, ev_prec, _, ev_flag) = classify_temporal_string(
                inner
                    .get("event_time")
                    .or_else(|| ev.payload.get("event_time"))
                    .and_then(|v| v.as_str()),
            );
            let observed_at = inner
                .get("observed_at")
                .or_else(|| ev.payload.get("observed_at"))
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned);
            let source_revision = inner
                .get("source_revision")
                .or_else(|| ev.payload.get("source_revision"))
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned);
            let decision_effective_at = inner
                .get("decision_effective_at")
                .or_else(|| inner.get("effective_from"))
                .or_else(|| ev.payload.get("decision_effective_at"))
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned);
            let decision_revoked_at = inner
                .get("decision_revoked_at")
                .or_else(|| inner.get("effective_to"))
                .or_else(|| ev.payload.get("decision_revoked_at"))
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned);
            let task_rev = inner
                .get("task_revision")
                .or_else(|| ev.payload.get("task_revision"))
                .and_then(|v| v.as_i64())
                .or_else(|| {
                    task_id
                        .as_deref()
                        .and_then(|tid| task_meta_by_id.get(tid).map(|(rev, _)| *rev))
                });
            let custody_gen = inner
                .get("custody_generation")
                .or_else(|| inner.get("lease_generation"))
                .or_else(|| ev.payload.get("custody_generation"))
                .or_else(|| ev.payload.get("lease_generation"))
                .and_then(|v| v.as_i64())
                .or_else(|| {
                    task_id
                        .as_deref()
                        .and_then(|tid| task_meta_by_id.get(tid).map(|(_, lease_gen)| *lease_gen))
                });
            let mut uncertainty_flags = Vec::new();
            if let Some(flag) = ev_flag {
                uncertainty_flags.push(flag.to_string());
            }
            let event_repo = inner
                .get("repository")
                .or_else(|| ev.payload.get("repository"))
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| repo_id.clone());
            entries.push(TimelineEntry {
                event_id: format!("db:{}:{}", ev.stream, ev.event_id),
                sequence: seq_counter,
                timestamp: ev.ts.clone(),
                stage: "task_lifecycle".to_string(),
                actor: ev.actor,
                task_id,
                intent_id: traj.as_ref().and_then(|t| t.intent_id.clone()),
                lease_generation: custody_gen,
                policy_revision: policy_rev.clone(),
                trust_class: TrustClass::RecordedFact,
                corroborated: true,
                claimed_action: ev.event_type.clone(),
                observed_transition: format!("event_seq={}", ev.seq),
                proof_applicability: ProofApplicability::NotProven,
                source_ref: format!(".decapod/data/decapod.db#events/{}/{}", ev.stream, ev.seq),
                temporal: Some(TemporalFacets {
                    event_time: ev_time,
                    event_time_precision: ev_prec,
                    observed_at,
                    recorded_at: Some(ev.ts),
                    source_revision: source_revision.clone(),
                    decision_effective_at,
                    decision_revoked_at,
                    uncertainty_flags,
                }),
                lineage: Some(TemporalLineageRef {
                    repository: Some(event_repo),
                    stream: ev.stream,
                    sequence: ev.seq,
                    event_id: ev.event_id,
                    source_revision,
                    task_revision: task_rev,
                    custody_generation: custody_gen,
                }),
                external_intent_uri: None,
            });
            seq_counter += 1;
        }
    }

    // 4. Git commits since merge-base (bounded) — independent Git coordinate
    if let Some(mb) = snapshot.baseline.merge_base_sha.as_deref()
        && let Some(log) = run_git_stdout_trimmed(
            repo_root,
            &[
                "log",
                "--reverse",
                "-n",
                "32",
                "--format=%H\t%aI\t%cI\t%an\t%s",
                &format!("{mb}..HEAD"),
            ],
        )
    {
        for (idx, line) in log.lines().enumerate() {
            let parts: Vec<&str> = line.splitn(5, '\t').collect();
            if parts.len() == 5 {
                let commit_rev = format!("git:commit:{}", parts[0]);
                let (authored_time, authored_prec, _, authored_flag) =
                    classify_temporal_string(Some(parts[1]));
                let mut uncertainty_flags = Vec::new();
                if let Some(flag) = authored_flag {
                    uncertainty_flags.push(flag.to_string());
                }
                entries.push(TimelineEntry {
                    event_id: format!("git:{}", parts[0]),
                    sequence: seq_counter,
                    timestamp: parts[1].to_string(),
                    stage: "remediation".to_string(),
                    actor: parts[3].to_string(),
                    task_id: traj.as_ref().and_then(|t| t.task_id.clone()),
                    intent_id: traj.as_ref().and_then(|t| t.intent_id.clone()),
                    lease_generation: None,
                    policy_revision: policy_rev.clone(),
                    trust_class: TrustClass::RecordedFact,
                    corroborated: true,
                    claimed_action: trace::redact_string(parts[4]),
                    observed_transition: format!(
                        "git_commit:{}",
                        &parts[0][..parts[0].len().min(12)]
                    ),
                    proof_applicability: ProofApplicability::NotProven,
                    source_ref: commit_rev.clone(),
                    temporal: Some(TemporalFacets {
                        event_time: authored_time,
                        event_time_precision: authored_prec,
                        observed_at: None,
                        recorded_at: Some(parts[2].to_string()),
                        source_revision: Some(commit_rev.clone()),
                        decision_effective_at: None,
                        decision_revoked_at: None,
                        uncertainty_flags,
                    }),
                    lineage: Some(TemporalLineageRef {
                        repository: Some(repo_id.clone()),
                        stream: "git".to_string(),
                        sequence: (idx as u64) + 1,
                        event_id: format!("git:{}", parts[0]),
                        source_revision: Some(commit_rev),
                        task_revision: None,
                        custody_generation: None,
                    }),
                    external_intent_uri: None,
                });
                seq_counter += 1;
            }
        }
    }

    // 5. Validation receipt (with raw JSON fallback so tampered receipts are still surfaced!)
    let raw_val_section = doc
        .as_ref()
        .and_then(|d| d.sections.get("validation"))
        .or_else(|| {
            raw_gov
                .as_ref()
                .and_then(|v| v.get("sections"))
                .and_then(|s| s.get("validation"))
        });
    let receipt =
        inspect_validation_receipt_value(raw_val_section, snapshot.worktree.head_commit.as_deref());
    if receipt.present {
        if receipt.forged_or_tampered {
            findings.push(TimelineIntegrityFinding {
                code: "FORGED_VALIDATION_RECEIPT".to_string(),
                severity: "error".to_string(),
                detail: receipt
                    .integrity_error
                    .clone()
                    .unwrap_or_else(|| "validation receipt hash mismatch".to_string()),
                source_ref: format!("{GOVERNANCE_PATH}#/sections/validation"),
            });
        }
        let applicability = if receipt.forged_or_tampered {
            ProofApplicability::Failed
        } else if receipt.stale_vs_head {
            ProofApplicability::Stale
        } else if receipt.integrity_valid && receipt.fail_count == 0 {
            ProofApplicability::Proven
        } else {
            ProofApplicability::Failed
        };
        entries.push(TimelineEntry {
            event_id: format!(
                "validation:{}",
                receipt.receipt_hash.as_deref().unwrap_or("unhashed")
            ),
            sequence: seq_counter,
            timestamp: deterministic_gov_ts.clone(),
            stage: "validation".to_string(),
            actor: "decapod_validate".to_string(),
            task_id: traj.as_ref().and_then(|t| t.task_id.clone()),
            intent_id: traj.as_ref().and_then(|t| t.intent_id.clone()),
            lease_generation: None,
            policy_revision: policy_rev.clone(),
            trust_class: if receipt.integrity_valid {
                TrustClass::RecordedFact
            } else {
                TrustClass::Unknown
            },
            corroborated: receipt.integrity_valid && !receipt.stale_vs_head,
            claimed_action: "validation_receipt".to_string(),
            observed_transition: format!(
                "status={} pass={} fail={} stale_vs_head={}",
                receipt.status.as_deref().unwrap_or("unknown"),
                receipt.pass_count,
                receipt.fail_count,
                receipt.stale_vs_head
            ),
            proof_applicability: applicability,
            source_ref: format!("{GOVERNANCE_PATH}#/sections/validation"),
            temporal: Some(declared_temporal()),
            lineage: None,
            external_intent_uri: None,
        });
    }

    // Objective -> evidence graph (with raw JSON fallback when governance_document::load fails due to tampering)
    let mut objective_evidence_graph = Vec::new();
    let root_intent = traj
        .as_ref()
        .and_then(|t| t.intent_id.clone())
        .unwrap_or_else(|| "intent:unknown".to_string());
    let claim_entries: Vec<(String, Vec<String>)> = if let Some(ref doc) = doc {
        doc.claims
            .iter()
            .map(|(id, c)| (id.clone(), c.proof_refs.clone()))
            .collect()
    } else if let Some(raw_claims) = raw_gov
        .as_ref()
        .and_then(|v| v.get("claims"))
        .and_then(|c| c.as_object())
    {
        raw_claims
            .iter()
            .map(|(id, v)| {
                let refs = v
                    .get("proof_refs")
                    .and_then(|r| r.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(ToOwned::to_owned))
                            .collect()
                    })
                    .unwrap_or_default();
                (id.clone(), refs)
            })
            .collect()
    } else {
        Vec::new()
    };
    for (claim_id, proof_refs) in claim_entries {
        let broken = proof_refs.is_empty() || !findings.is_empty();
        objective_evidence_graph.push(ObjectiveEvidenceEdge {
            intent_id: root_intent.clone(),
            task_id: tasks.first().map(|t| t.id.clone()),
            claim_id: Some(claim_id),
            evidence_ref: proof_refs.first().cloned(),
            proof_applicability: if !findings.is_empty() {
                ProofApplicability::Failed
            } else if proof_refs.is_empty() {
                ProofApplicability::NotProven
            } else if receipt.integrity_valid && !receipt.stale_vs_head {
                ProofApplicability::Proven
            } else {
                ProofApplicability::Stale
            },
            broken,
            broken_reason: if !findings.is_empty() {
                Some("timeline_integrity_anomalies_detected".to_string())
            } else if proof_refs.is_empty() {
                Some("claim_missing_proof_ref".to_string())
            } else {
                None
            },
        });
    }

    let declared_only_count = entries
        .iter()
        .filter(|e| e.trust_class == TrustClass::Declared && !e.corroborated)
        .count();
    let witnessed_count = entries
        .iter()
        .filter(|e| e.trust_class == TrustClass::Witnessed)
        .count();

    // Enforce bounded entries count
    let total_observed_entries = entries.len();
    let truncated_entries = total_observed_entries > limit;
    if truncated_entries {
        entries.truncate(limit);
    }

    let findings_have_gap = findings.iter().any(|f| {
        matches!(
            f.code.as_str(),
            "WITNESSED_PATH_SEQUENCE_GAP"
                | "NON_CONTIGUOUS_LOOP_ATTEMPTS"
                | "MISSING_INITIAL_LOOP_ATTEMPT"
        )
    });
    let gap_detected = stream_gap_detected || findings_have_gap;
    let compacted_history = cursor.retention_floor_seq > 0;
    let partial_history =
        cursor.has_more || !snapshot.consistency.consistent || gap_detected || compacted_history;
    if cursor.has_more {
        marker_reasons.push("bounded_page_has_more_events".to_string());
    }
    if !snapshot.consistency.consistent {
        marker_reasons.push("snapshot_inconsistent_retry_recommended".to_string());
    }
    if findings_have_gap {
        marker_reasons.push("trajectory_or_witnessed_sequence_gap_detected".to_string());
    }
    let history_markers = Some(TimelineHistoryMarkers {
        gap_detected,
        partial_history,
        compacted_history,
        current_snapshot_only: true,
        independent_coordinates: vec![
            "git".to_string(),
            "live_workspace".to_string(),
            format!("event_stream:{}", cursor.stream),
        ],
        marker_reasons,
    });
    let endpoint_semantics = build_endpoint_semantics(
        &snapshot,
        "observe.timeline",
        "activity_timeline",
        &format!("stream:{stream}"),
        "decapod::core::events + trajectory + validation_history",
        if witnessed_path_present {
            AuthorityEvidenceClass::RecordedObservation
        } else {
            AuthorityEvidenceClass::AgentDeclaration
        },
    );
    let has_more = cursor.has_more || truncated_entries;
    let totals_semantics = if is_cloud {
        TotalsSemantics::Unknown
    } else if has_more {
        TotalsSemantics::Capped
    } else {
        TotalsSemantics::Exact
    };
    let mut coverage = build_bounded_coverage(
        &snapshot,
        format!("stream:{stream}"),
        entries.len(),
        if totals_semantics == TotalsSemantics::Exact {
            Some(entries.len())
        } else {
            None
        },
        totals_semantics,
        has_more,
    );
    apply_remote_task_read_outcome(&mut coverage, &tasks_outcome, &snapshot.repository.repo_id);

    let task_external_intent_uris: BTreeMap<String, String> = tasks
        .iter()
        .filter_map(|t| {
            crate::core::intent_intake::try_extract_external_intent_uri(&t.r#ref)
                .map(|parsed| (t.id.clone(), parsed.canonical_uri))
        })
        .collect();
    for entry in &mut entries {
        if entry.external_intent_uri.is_none()
            && let Some(ref tid) = entry.task_id
            && let Some(uri) = task_external_intent_uris.get(tid)
        {
            entry.external_intent_uri = Some(uri.clone());
        }
    }

    Ok(ActivityTimelineProjection {
        schema_version: OBSERVE_SCHEMA_VERSION.to_string(),
        read_only: true,
        authoritative: false,
        endpoint_semantics,
        coverage,
        snapshot,
        history_intact: findings.is_empty(),
        witnessed_path_present,
        declared_only_count,
        witnessed_count,
        integrity_findings: findings,
        entries,
        objective_evidence_graph,
        task_external_intent_uris,
        cursor,
        history_markers,
    })
}
