//! Strictly read-only deterministic time-series execution telemetry projection
//! over existing governance, trajectory, trace, and host-observation artifacts (#1095, #2957).
//!
//! Boundary invariant: no background daemon, no new database, no default upload,
//! no secret/transcript leakage, and no fabricated zeros for unavailable metrics.
//! Every projection marks `read_only = true` and `authoritative = false`.

use crate::core::error::DecapodError;
use crate::core::governance_document::GOVERNANCE_PATH;
use crate::core::observability_projections::qualification::{
    AuthorityEvidenceClass, BoundedCoverage, DiagnosticCategory, EndpointSemantics,
    TotalsSemantics, TypedObservationDiagnostic, build_bounded_coverage, build_endpoint_semantics,
    resolve_and_validate_backend_profile, validate_requested_schema_version,
};
use crate::core::observability_projections::snapshot::{
    OBSERVE_SCHEMA_VERSION, ObservationSnapshot, capture_observation_with, is_cloud_backend,
    load_raw_governance_json_readonly, open_sqlite_readonly,
};
use crate::core::observability_projections::timeline::{
    ProofApplicability, TimelineEntry, TimelineProjectionQuery, TrustClass,
    project_activity_timeline,
};
use crate::core::telemetry::{
    DiagnosticOutcome, DiagnosticTelemetryReport, ProofFreshness, RawDiagnosticSample,
    TelemetryRetentionPolicy, TelemetryRingBuffer, WorkloadSizeMetrics, sanitize_telemetry_text,
};
use crate::core::trace::redact_string;
use crate::core::trajectory::path::Judgment as ObservedPathJudgment;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

pub const DEFAULT_TELEMETRY_LIMIT: usize = 256;
pub const HARD_TELEMETRY_LIMIT: usize = 1024;
pub const DEFAULT_BUCKET_SECONDS: u64 = 60;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelemetryProjectionQuery {
    #[serde(default)]
    pub after_seq: u64,
    #[serde(default = "default_telemetry_limit")]
    pub limit: usize,
    #[serde(default = "default_bucket_seconds")]
    pub bucket_seconds: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_repo_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_head_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_schema_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend_profile: Option<String>,
}

impl Default for TelemetryProjectionQuery {
    fn default() -> Self {
        Self {
            after_seq: 0,
            limit: default_telemetry_limit(),
            bucket_seconds: default_bucket_seconds(),
            task_id: None,
            run_id: None,
            expected_repo_id: None,
            expected_head_sha: None,
            expected_schema_version: None,
            backend_profile: None,
        }
    }
}

fn default_telemetry_limit() -> usize {
    DEFAULT_TELEMETRY_LIMIT
}

fn default_bucket_seconds() -> u64 {
    DEFAULT_BUCKET_SECONDS
}

/// Distinct evidence origin classes (#1095) so deterministic mocks, instrumented
/// real agents, operator reports, and independent verifications are never conflated.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceOriginClass {
    DeterministicMock,
    InstrumentedRealAgent,
    OperatorReported,
    IndependentVerification,
    RecordedKernelFact,
    #[default]
    Unknown,
}

/// Numerator/denominator model for useful verified work per unit of human attention (#1095, #2957).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UsefulWorkRatio {
    /// Independently verified/proven completion count only (never raw task counters or self-declared pass).
    pub verified_useful_work_numerator: u64,
    /// Reviewed human attention units; explicit `None` when human review provenance is unavailable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub human_attention_denominator: Option<u64>,
    /// Computed ratio only when denominator is reviewed and non-zero.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ratio_verified_per_human_attention: Option<f64>,
    pub human_interruptions_observed: u64,
    pub approval_decisions_observed: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unnecessary_questions_observed: Option<u64>,
    pub suppressed_escalation_risk_count: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_human_seconds: Option<f64>,
    /// Distinct in-scope attempts eligible for verification ratio accounting (#2957).
    #[serde(default)]
    pub eligible_population: u64,
    /// Excluded, unresolved-binding, uncorroborated, stale, or disputed attempts (#2957).
    #[serde(default)]
    pub uncovered_scope_count: u64,
    /// Explicit availability status of `ratio_verified_per_human_attention`:
    /// `available`, `unavailable_zero_denominator`, or `unavailable_missing_denominator` (#2957).
    #[serde(default)]
    pub ratio_status: String,
    pub definition: String,
}

/// Deterministic time-series bucket over observed execution/governance events.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TelemetryBucket {
    pub bucket_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bucket_start_epoch: Option<u64>,
    pub event_count: usize,
    pub invocations: u64,
    pub policy_denials: u64,
    pub verification_passes: u64,
    pub verification_failures: u64,
    pub recovery_transitions: u64,
    pub cancelled_or_partial_runs: u64,
}

/// Structured integrity/data-quality finding for collector audits (#1095).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct TelemetryIntegrityFinding {
    pub code: String,
    pub severity: String,
    pub detail: String,
    pub source_ref: String,
}

/// Bounded pagination metadata for telemetry series.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TelemetryPagination {
    pub after_seq: u64,
    pub limit: usize,
    pub returned_events: usize,
    pub total_events: usize,
    pub has_more: bool,
}

/// Optional collector input record for deterministic collector audits and local
/// comparison exports (duplicate/partial/cancelled runs, missing fields, join checks).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TelemetryEventSample {
    pub event_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epoch_secs: Option<u64>,
    pub stage: String,
    pub action: String,
    pub outcome: String,
    pub origin_class: EvidenceOriginClass,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_head_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elapsed_ms: Option<u64>,
    #[serde(default)]
    pub independently_verified: bool,
    #[serde(default)]
    pub human_interruption: bool,
    #[serde(default)]
    pub approval_decision: bool,
    #[serde(default)]
    pub cancelled_or_partial: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_wait_us: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_us: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_wait_us: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof_freshness: Option<ProofFreshness>,
    /// Governing trajectory/observation run ID binding this attempt (#2957).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    /// Governing loop identifier when this sample describes a trajectory loop attempt (#2957).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loop_id: Option<String>,
    /// 1-based attempt number within `(run_id, task_id, loop_id)` (#2957).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<u32>,
    /// Logical operation identity for scoped failure->recovery correlation (#2957).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_key: Option<String>,
    /// Explicit prior failed event/attempt ID when this sample is a linked retry (#2957).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_of_event_id: Option<String>,
    /// Independent verification receipt/witness reference when present (#2957).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt_ref: Option<String>,
    /// Declared proof reference strings retained for diagnostics without conferring proof (#2957).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub declared_proof_refs: Vec<String>,
}

/// Top-level strictly read-only execution telemetry projection (#1095, #2957).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ExecutionTelemetryProjection {
    pub schema_version: String,
    pub telemetry_schema_version: String,
    pub read_only: bool,
    pub authoritative: bool,
    #[serde(default)]
    pub endpoint_semantics: EndpointSemantics,
    #[serde(default)]
    pub coverage: BoundedCoverage,
    pub snapshot: ObservationSnapshot,
    pub bucket_seconds: u64,
    pub evidence_classes_present: Vec<EvidenceOriginClass>,
    pub useful_work: UsefulWorkRatio,
    pub total_invocations: u64,
    pub policy_denials: u64,
    pub verification_passes: u64,
    pub verification_failures: u64,
    pub recovery_transitions: u64,
    pub cancelled_or_partial_runs: u64,
    pub retained_governance_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_tokens_observed: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elapsed_ms_observed: Option<u64>,
    pub missing_measurements: Vec<String>,
    pub series: Vec<TelemetryBucket>,
    pub operational_diagnostics: DiagnosticTelemetryReport,
    pub integrity_findings: Vec<TelemetryIntegrityFinding>,
    pub attribution_limits: Vec<String>,
    pub pagination: TelemetryPagination,
    /// Distinct declared-only attempts retained for diagnostic effort visibility (#2957).
    #[serde(default)]
    pub declared_attempts_observed: u64,
    /// Distinct attempts corroborated by applicable independent verification (#2957).
    #[serde(default)]
    pub independently_evidenced_attempts: u64,
    /// Distinct attempts carrying conflicting records across readers/copies (#2957).
    #[serde(default)]
    pub disputed_attempts: u64,
    /// Bounded reason-code counts explaining every difference between observed attempts
    /// and verified useful work (#2957).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub count_differences_by_reason: BTreeMap<String, u64>,
}

fn parse_epoch_secs(ts: &str) -> Option<u64> {
    let trimmed = ts.trim();
    if trimmed.is_empty() {
        return None;
    }
    let stripped = trimmed.strip_suffix('Z').unwrap_or(trimmed);
    if let Ok(v) = stripped.parse::<u64>() {
        return Some(v);
    }
    // Parse ISO-8601 UTC YYYY-MM-DDTHH:MM:SS[Z] without external date crates.
    let (date_part, time_part) = stripped.split_once('T')?;
    let mut d = date_part.split('-');
    let year: i64 = d.next()?.parse().ok()?;
    let month: u32 = d.next()?.parse().ok()?;
    let day: u32 = d.next()?.parse().ok()?;
    let time_core = time_part.split('.').next()?.split('+').next()?;
    let mut t = time_core.split(':');
    let hour: u64 = t.next()?.parse().ok()?;
    let min: u64 = t.next()?.parse().ok()?;
    let sec: u64 = t.next()?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || min > 59 || sec > 59 {
        return None;
    }
    // Howard Hinnant's civil-from-days algorithm (days since 1970-01-01).
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = (y - era * 400) as u64;
    let m = u64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + u64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + (doe as i64) - 719_468;
    if days < 0 {
        return None;
    }
    Some((days as u64) * 86_400 + hour * 3_600 + min * 60 + sec)
}

fn non_empty_trimmed(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn normalize_commit_revision(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    let stripped = trimmed
        .strip_prefix("git:commit:")
        .or_else(|| trimmed.strip_prefix("commit:"))
        .unwrap_or(trimmed)
        .trim();
    (!stripped.is_empty()).then(|| stripped.to_string())
}

fn parse_loop_attempt_token(raw: &str) -> Option<(String, u32)> {
    let rest = raw.strip_prefix("loop:").unwrap_or(raw);
    let (loop_part, attempt_part) = rest.rsplit_once(":attempt:")?;
    let loop_id = loop_part.trim();
    let attempt = attempt_part.trim().parse::<u32>().ok()?;
    if loop_id.is_empty() || attempt == 0 {
        return None;
    }
    Some((loop_id.to_string(), attempt))
}

fn classify_timeline_origin(entry: &TimelineEntry) -> EvidenceOriginClass {
    match entry.trust_class {
        TrustClass::Witnessed => EvidenceOriginClass::IndependentVerification,
        TrustClass::RecordedFact => EvidenceOriginClass::RecordedKernelFact,
        TrustClass::Declared => EvidenceOriginClass::InstrumentedRealAgent,
        TrustClass::Inferred | TrustClass::Unknown => EvidenceOriginClass::Unknown,
    }
}

fn sample_from_timeline_entry(
    entry: &TimelineEntry,
    traj_run_id: Option<&str>,
    receipt_head_sha: Option<&str>,
    witness_meta: Option<&WitnessEventMeta>,
) -> TelemetryEventSample {
    let stage_lc = entry.stage.to_ascii_lowercase();
    let transition_lc = entry.observed_transition.to_ascii_lowercase();
    let action_lc = entry.claimed_action.to_ascii_lowercase();

    let parsed_loop = if entry.event_id.starts_with("loop:") {
        parse_loop_attempt_token(&entry.event_id)
    } else {
        None
    };

    // Extract explicit bound commit revision from the entry itself (temporal/lineage,
    // verified receipt git_revision, or observed-path binding) — NEVER fabricate from live HEAD (#2957).
    let explicit_head = entry
        .temporal
        .as_ref()
        .and_then(|t| normalize_commit_revision(t.source_revision.as_deref()))
        .or_else(|| {
            entry
                .lineage
                .as_ref()
                .and_then(|l| normalize_commit_revision(l.source_revision.as_deref()))
        })
        .or_else(|| {
            if entry.event_id.starts_with("validation:") {
                normalize_commit_revision(receipt_head_sha)
            } else {
                None
            }
        });

    let witnessed_pass_outcome = entry.trust_class == TrustClass::Witnessed
        && (transition_lc.contains("witnessed_outcome=pass")
            || transition_lc.contains("witnessed_outcome=success")
            || transition_lc.contains("witnessed_outcome=authorized"));
    let witnessed_fail_outcome = entry.trust_class == TrustClass::Witnessed
        && (transition_lc.contains("witnessed_outcome=fail")
            || transition_lc.contains("witnessed_outcome=failed")
            || transition_lc.contains("witnessed_outcome=denied"));

    let receipt_pass_outcome = entry.event_id.starts_with("validation:")
        && entry.trust_class == TrustClass::RecordedFact
        && transition_lc.contains("fail=0")
        && !transition_lc.contains("pass=0");

    let outcome = if parsed_loop.is_some() {
        if transition_lc.contains("loop_status=passed") {
            "passed"
        } else if transition_lc.contains("loop_status=failed")
            || transition_lc.contains("loop_status=blocked")
            || transition_lc.contains("loop_status=retrying")
        {
            "failed"
        } else {
            "not_proven"
        }
    } else if witnessed_pass_outcome || receipt_pass_outcome {
        "passed"
    } else if witnessed_fail_outcome {
        "failed"
    } else {
        match entry.proof_applicability {
            ProofApplicability::Proven => "passed",
            ProofApplicability::Failed => "failed",
            ProofApplicability::Stale => "stale",
            ProofApplicability::NotProven => "not_proven",
            ProofApplicability::Unknown => {
                if transition_lc.contains("cancel")
                    || transition_lc.contains("timeout")
                    || transition_lc.contains("partial")
                {
                    "cancelled_or_partial"
                } else if transition_lc.contains("deny")
                    || transition_lc.contains("refus")
                    || transition_lc.contains("block")
                {
                    "denied"
                } else {
                    "recorded"
                }
            }
        }
    };

    // Independent verification requires an actual witnessed event or verified receipt
    // bound to a candidate commit; declared trajectory loops are NEVER independently verified.
    let independently_verified = if parsed_loop.is_some() {
        false
    } else if (witnessed_pass_outcome || receipt_pass_outcome) && explicit_head.is_some() {
        true
    } else {
        entry.proof_applicability == ProofApplicability::Proven
            && matches!(
                entry.trust_class,
                TrustClass::Witnessed | TrustClass::RecordedFact
            )
            && entry.corroborated
            && explicit_head.is_some()
    };

    let proof_freshness = Some(match entry.proof_applicability {
        ProofApplicability::Proven => ProofFreshness::Fresh,
        ProofApplicability::Stale => ProofFreshness::Stale,
        ProofApplicability::Failed | ProofApplicability::NotProven => ProofFreshness::Unproven,
        ProofApplicability::Unknown => ProofFreshness::Unknown,
    });

    let (run_id, loop_id, attempt, operation_key, retry_of_event_id, receipt_ref) =
        if let Some((lid, att)) = parsed_loop {
            (
                non_empty_trimmed(traj_run_id),
                Some(lid.clone()),
                Some(att),
                Some(format!("loop:{lid}")),
                None,
                None,
            )
        } else if let Some(wm) = witness_meta {
            (
                wm.run_id.clone().or_else(|| non_empty_trimmed(traj_run_id)),
                wm.loop_id.clone(),
                wm.attempt,
                wm.operation_key.clone(),
                wm.retry_of_event_id.clone(),
                Some(entry.source_ref.clone()),
            )
        } else if entry.event_id.starts_with("validation:") {
            (
                non_empty_trimmed(traj_run_id),
                None,
                None,
                Some("validation_receipt".to_string()),
                None,
                Some(entry.event_id.clone()),
            )
        } else {
            (None, None, None, None, None, None)
        };

    TelemetryEventSample {
        event_id: entry.event_id.clone(),
        epoch_secs: parse_epoch_secs(&entry.timestamp),
        stage: sanitize_telemetry_text(&entry.stage),
        action: sanitize_telemetry_text(&entry.claimed_action),
        outcome: outcome.to_string(),
        origin_class: if receipt_pass_outcome && independently_verified {
            EvidenceOriginClass::IndependentVerification
        } else {
            classify_timeline_origin(entry)
        },
        task_id: non_empty_trimmed(entry.task_id.as_deref()),
        source_head_sha: explicit_head,
        context_tokens: None,
        elapsed_ms: None,
        independently_verified,
        human_interruption: stage_lc.contains("escalat") || action_lc.contains("question"),
        approval_decision: stage_lc.contains("approv") || transition_lc.contains("approv"),
        cancelled_or_partial: outcome == "cancelled_or_partial",
        queue_wait_us: None,
        execution_us: None,
        lock_wait_us: None,
        proof_freshness,
        run_id,
        loop_id,
        attempt,
        operation_key,
        retry_of_event_id,
        receipt_ref,
        declared_proof_refs: Vec::new(),
    }
}

#[derive(Debug, Clone)]
struct WitnessEventMeta {
    run_id: Option<String>,
    loop_id: Option<String>,
    attempt: Option<u32>,
    operation_key: Option<String>,
    retry_of_event_id: Option<String>,
}

fn load_observed_path_witness_metadata(repo_root: &Path) -> BTreeMap<String, WitnessEventMeta> {
    let mut map = BTreeMap::new();
    let candidates = [
        repo_root.join(".decapod/managed/artifacts/validation/observed-path.json"),
        repo_root.join(".decapod/data/validation/observed-path.json"),
        repo_root.join(".decapod/observed-path.json"),
    ];
    let judgment = candidates.iter().find_map(|p| {
        if p.exists() {
            fs::read(p)
                .ok()
                .and_then(|b| serde_json::from_slice::<ObservedPathJudgment>(&b).ok())
        } else {
            None
        }
    });
    let Some(judgment) = judgment else {
        return map;
    };
    let run_id = judgment
        .binding
        .as_ref()
        .and_then(|b| non_empty_trimmed(Some(b.observation_run_id.as_str())));
    for ev in &judgment.events {
        let parsed = parse_loop_attempt_token(&ev.operation_id)
            .or_else(|| parse_loop_attempt_token(&ev.event_id));
        let (loop_id, attempt, operation_key) = if let Some((lid, att)) = parsed {
            (Some(lid.clone()), Some(att), Some(format!("loop:{lid}")))
        } else {
            let op_key = non_empty_trimmed(Some(ev.operation_id.as_str()))
                .or_else(|| non_empty_trimmed(Some(ev.check.job.as_str())));
            (None, None, op_key)
        };
        let retry_of_event_id = ev
            .previous
            .as_deref()
            .and_then(|p| non_empty_trimmed(Some(p)))
            .map(|p| {
                if p.starts_with("witnessed:") {
                    p
                } else {
                    format!("witnessed:{p}")
                }
            });
        map.insert(
            format!("witnessed:{}", ev.event_id),
            WitnessEventMeta {
                run_id: run_id.clone(),
                loop_id,
                attempt,
                operation_key,
                retry_of_event_id,
            },
        );
    }
    map
}

fn inspect_sqlite_verification_samples(
    data_root: &Path,
    is_cloud: bool,
) -> (Vec<TelemetryEventSample>, BTreeSet<String>) {
    let mut samples = Vec::new();
    let mut covered_db_event_ids = BTreeSet::new();
    if is_cloud {
        return (samples, covered_db_event_ids);
    }
    let Ok(Some(conn)) = open_sqlite_readonly(data_root) else {
        return (samples, covered_db_event_ids);
    };
    let Ok(mut stmt) = conn.prepare(
        "SELECT event_id, ts, actor, subject_id, payload
         FROM events
         WHERE stream = 'verification'
         ORDER BY seq ASC
         LIMIT 512",
    ) else {
        return (samples, covered_db_event_ids);
    };
    let Ok(rows) = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
        ))
    }) else {
        return (samples, covered_db_event_ids);
    };
    for (event_id, ts, actor, subject_id, payload_str) in rows.filter_map(Result::ok) {
        let Ok(val) = serde_json::from_str::<Value>(&payload_str) else {
            continue;
        };
        let inner = val.get("payload").unwrap_or(&val);
        let status_raw = inner
            .get("status")
            .or_else(|| val.get("status"))
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        let status_lc = status_raw.to_ascii_lowercase();
        let outcome = if matches!(status_lc.as_str(), "pass" | "passed" | "ok" | "verified") {
            "passed"
        } else if matches!(status_lc.as_str(), "fail" | "failed" | "error") {
            "failed"
        } else if status_lc == "stale" {
            "stale"
        } else {
            "not_proven"
        };
        let source_head_sha = normalize_commit_revision(
            inner
                .get("candidate_sha")
                .or_else(|| inner.get("source_head_sha"))
                .or_else(|| inner.get("head_sha"))
                .or_else(|| val.get("candidate_sha"))
                .or_else(|| val.get("source_head_sha"))
                .and_then(Value::as_str)
                .or(Some(subject_id.as_str())),
        );
        let task_id = non_empty_trimmed(
            inner
                .pointer("/task_binding/task_id")
                .or_else(|| inner.get("task_id"))
                .or_else(|| val.get("task_id"))
                .and_then(Value::as_str),
        );
        let run_id = non_empty_trimmed(
            inner
                .get("run_id")
                .or_else(|| inner.get("trajectory_id"))
                .or_else(|| val.get("run_id"))
                .and_then(Value::as_str),
        );
        let loop_id = non_empty_trimmed(
            inner
                .get("loop_id")
                .or_else(|| val.get("loop_id"))
                .and_then(Value::as_str),
        );
        let attempt = inner
            .get("attempt")
            .or_else(|| val.get("attempt"))
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .filter(|&n| n > 0);
        let operation_key = non_empty_trimmed(
            inner
                .get("operation_key")
                .or_else(|| inner.get("operation_id"))
                .and_then(Value::as_str),
        )
        .or_else(|| loop_id.as_ref().map(|l| format!("loop:{l}")));
        let retry_of_event_id = non_empty_trimmed(
            inner
                .get("retry_of_event_id")
                .or_else(|| inner.get("previous_event_id"))
                .and_then(Value::as_str),
        );
        let receipt_ref = non_empty_trimmed(
            inner
                .get("record_id")
                .or_else(|| inner.get("receipt_ref"))
                .or_else(|| val.get("record_id"))
                .and_then(Value::as_str),
        );
        let independent_actor = !actor.trim().is_empty()
            && !actor.eq_ignore_ascii_case("agent")
            && !actor.eq_ignore_ascii_case("self");
        let independently_verified =
            outcome == "passed" && source_head_sha.is_some() && independent_actor;

        let db_timeline_id = format!("db:verification:{event_id}");
        covered_db_event_ids.insert(db_timeline_id.clone());
        let recorded_epoch = inner
            .get("recorded_at")
            .and_then(Value::as_str)
            .and_then(parse_epoch_secs)
            .or_else(|| parse_epoch_secs(&ts));

        samples.push(TelemetryEventSample {
            event_id: db_timeline_id,
            epoch_secs: recorded_epoch,
            stage: "validation".to_string(),
            action: sanitize_telemetry_text(
                inner
                    .get("check_name")
                    .and_then(Value::as_str)
                    .unwrap_or("independent_verification"),
            ),
            outcome: outcome.to_string(),
            origin_class: if independent_actor {
                EvidenceOriginClass::IndependentVerification
            } else {
                EvidenceOriginClass::InstrumentedRealAgent
            },
            task_id,
            source_head_sha,
            context_tokens: inner.get("context_tokens").and_then(Value::as_u64),
            elapsed_ms: inner.get("elapsed_ms").and_then(Value::as_u64),
            independently_verified,
            human_interruption: false,
            approval_decision: false,
            cancelled_or_partial: false,
            queue_wait_us: inner.get("queue_wait_us").and_then(Value::as_u64),
            execution_us: inner.get("execution_us").and_then(Value::as_u64),
            lock_wait_us: inner.get("lock_wait_us").and_then(Value::as_u64),
            proof_freshness: Some(if independently_verified {
                ProofFreshness::Fresh
            } else if outcome == "stale" {
                ProofFreshness::Stale
            } else {
                ProofFreshness::Unproven
            }),
            run_id,
            loop_id,
            attempt,
            operation_key,
            retry_of_event_id,
            receipt_ref,
            declared_proof_refs: Vec::new(),
        });
    }
    (samples, covered_db_event_ids)
}

fn measure_retained_governance_bytes(repo_root: &Path) -> u64 {
    let mut total: u64 = 0;
    let gov = repo_root.join(GOVERNANCE_PATH);
    if let Ok(meta) = fs::metadata(&gov) {
        total = total.saturating_add(meta.len());
    }
    let specs_dir = repo_root.join(".decapod/managed/specs");
    if let Ok(entries) = fs::read_dir(&specs_dir) {
        for entry in entries.flatten() {
            if let Ok(meta) = entry.metadata()
                && meta.is_file()
            {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

/// Extract declared trajectory loop attempts from raw `governance.json` using the
/// exact same canonical `(run_id, task_id, loop_id, attempt)` identity as the timeline
/// reader. Never treats bare `proof_refs` strings as independent verification, never
/// falls back to `plan.todo_ids[0]` list order, and never fabricates `source_head_sha`
/// from live `HEAD` (#2957).
fn inspect_governance_for_samples(gov_json: Option<&Value>) -> Vec<TelemetryEventSample> {
    let mut extra = Vec::new();
    let Some(doc) = gov_json else {
        return extra;
    };
    let traj_run_id = non_empty_trimmed(
        doc.pointer("/sections/trajectory/run_id")
            .and_then(Value::as_str),
    );
    let traj_task_id = non_empty_trimmed(
        doc.pointer("/sections/trajectory/task_id")
            .and_then(Value::as_str),
    );
    if let Some(loops) = doc
        .pointer("/sections/trajectory/loops")
        .and_then(Value::as_array)
    {
        for (idx, item) in loops.iter().enumerate() {
            let status = item
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            let loop_id = non_empty_trimmed(item.get("loop_id").and_then(Value::as_str))
                .unwrap_or_else(|| format!("trajectory-loop-{idx}"));
            let attempt = item
                .get("attempt")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
                .filter(|&n| n > 0)
                .unwrap_or((idx as u32).saturating_add(1));
            let run_id = non_empty_trimmed(item.get("trajectory_id").and_then(Value::as_str))
                .or_else(|| traj_run_id.clone());
            let task_id = non_empty_trimmed(item.get("task_id").and_then(Value::as_str))
                .or_else(|| traj_task_id.clone());
            let loop_type = item
                .get("loop_type")
                .and_then(Value::as_str)
                .unwrap_or("verification");
            let declared_proof_refs: Vec<String> = item
                .get("proof_refs")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            let status_lc = status.to_ascii_lowercase();
            let normalized_outcome = match status_lc.as_str() {
                "passed" | "verified" => "passed",
                "failed" | "blocked" | "retrying" => "failed",
                "stale" => "stale",
                "partial" | "cancelled" | "canceled" | "unavailable" | "aborted" => {
                    "cancelled_or_partial"
                }
                _ => "not_proven",
            };
            let cancelled_or_partial = normalized_outcome == "cancelled_or_partial";
            // Explicit candidate revision only if recorded on the loop item itself; never inherited from live HEAD.
            let explicit_head = normalize_commit_revision(
                item.get("candidate_head_sha")
                    .or_else(|| item.get("source_head_sha"))
                    .and_then(Value::as_str),
            );
            extra.push(TelemetryEventSample {
                event_id: format!("loop:{loop_id}:attempt:{attempt}"),
                epoch_secs: item
                    .get("recorded_at")
                    .and_then(Value::as_str)
                    .and_then(parse_epoch_secs),
                stage: sanitize_telemetry_text(loop_type),
                action: sanitize_telemetry_text(
                    item.get("trigger")
                        .and_then(Value::as_str)
                        .unwrap_or("trajectory_loop"),
                ),
                outcome: normalized_outcome.to_string(),
                // Declared loop records are ALWAYS agent-reported declarations until independently corroborated.
                origin_class: EvidenceOriginClass::InstrumentedRealAgent,
                task_id,
                source_head_sha: explicit_head,
                context_tokens: item.get("context_tokens").and_then(Value::as_u64),
                elapsed_ms: item.get("elapsed_ms").and_then(Value::as_u64),
                independently_verified: false,
                human_interruption: loop_type.eq_ignore_ascii_case("human_escalation"),
                approval_decision: loop_type.eq_ignore_ascii_case("approval"),
                cancelled_or_partial,
                queue_wait_us: item.get("queue_wait_us").and_then(Value::as_u64),
                execution_us: item
                    .get("execution_us")
                    .and_then(Value::as_u64)
                    .or_else(|| {
                        item.get("elapsed_ms")
                            .and_then(Value::as_u64)
                            .map(|ms| ms.saturating_mul(1_000))
                    }),
                lock_wait_us: item.get("lock_wait_us").and_then(Value::as_u64),
                proof_freshness: Some(if status_lc == "stale" {
                    ProofFreshness::Stale
                } else {
                    ProofFreshness::Unproven
                }),
                run_id,
                loop_id: Some(loop_id.clone()),
                attempt: Some(attempt),
                operation_key: Some(format!("loop:{loop_id}")),
                retry_of_event_id: None,
                receipt_ref: None,
                declared_proof_refs,
            });
        }
    }
    extra
}

#[derive(Debug, Clone)]
struct SanitizedSample {
    safe_event_id: String,
    safe_stage: String,
    safe_action: String,
    outcome_lc: String,
    epoch_secs: Option<u64>,
    origin_class: EvidenceOriginClass,
    task_id: Option<String>,
    run_id: Option<String>,
    loop_id: Option<String>,
    attempt: Option<u32>,
    operation_key: Option<String>,
    retry_of_event_id: Option<String>,
    source_head_sha: Option<String>,
    context_tokens: Option<u64>,
    elapsed_ms: Option<u64>,
    independently_verified: bool,
    human_interruption: bool,
    approval_decision: bool,
    cancelled_or_partial: bool,
    queue_wait_us: Option<u64>,
    execution_us: Option<u64>,
    lock_wait_us: Option<u64>,
    proof_freshness: Option<ProofFreshness>,
    declared_proof_refs: Vec<String>,
}

fn canonical_attempt_key(
    safe_event_id: &str,
    run_id: Option<&str>,
    task_id: Option<&str>,
    loop_id: Option<&str>,
    attempt: Option<u32>,
    operation_key: Option<&str>,
) -> String {
    if let (Some(lid), Some(att)) = (loop_id, attempt) {
        return format!(
            "attempt:{}:{}:{}:{}",
            run_id.unwrap_or("<unbound_run>"),
            task_id.unwrap_or("<unbound_task>"),
            lid,
            att
        );
    }
    if let (Some(op), Some(att)) = (operation_key, attempt) {
        return format!(
            "op-attempt:{}:{}:{}:{}",
            run_id.unwrap_or("<unbound_run>"),
            task_id.unwrap_or("<unbound_task>"),
            op,
            att
        );
    }
    safe_event_id.to_string()
}

fn classify_outcome_flags(outcome_lc: &str, cancelled_flag: bool) -> (bool, bool, bool, bool) {
    let is_denial = outcome_lc.contains("denied")
        || outcome_lc.contains("refused")
        || outcome_lc.contains("blocked");
    let is_fail = outcome_lc == "failed" || outcome_lc == "stale" || outcome_lc == "error";
    let is_pass = outcome_lc == "passed" || outcome_lc == "verified";
    let is_cancelled_partial = cancelled_flag
        || outcome_lc == "cancelled_or_partial"
        || outcome_lc == "partial"
        || outcome_lc == "cancelled"
        || outcome_lc == "canceled"
        || outcome_lc == "timeout";
    (is_denial, is_fail, is_pass, is_cancelled_partial)
}

#[derive(Debug, Clone)]
struct ReconciledAttempt {
    canonical_key: String,
    representative_event_id: String,
    all_event_ids: BTreeSet<String>,
    safe_stage: String,
    safe_action: String,
    outcome_lc: String,
    epoch_secs: Option<u64>,
    origin_class: EvidenceOriginClass,
    origin_classes: BTreeSet<EvidenceOriginClass>,
    task_id: Option<String>,
    run_id: Option<String>,
    loop_id: Option<String>,
    attempt: Option<u32>,
    operation_key: Option<String>,
    retry_of_event_id: Option<String>,
    source_head_sha: Option<String>,
    context_tokens: Option<u64>,
    elapsed_ms: Option<u64>,
    independently_verified: bool,
    disputed: bool,
    human_interruption: bool,
    approval_decision: bool,
    cancelled_or_partial: bool,
    queue_wait_us: Option<u64>,
    execution_us: Option<u64>,
    lock_wait_us: Option<u64>,
    proof_freshness: Option<ProofFreshness>,
    has_declared_proof_refs: bool,
}

#[derive(Debug, Clone)]
struct RecordedFailure {
    attempt: Option<u32>,
    epoch_secs: Option<u64>,
    event_ids: BTreeSet<String>,
}

/// Pure deterministic telemetry aggregator over bounded event samples (#1095, #2957).
/// Applies scope filters before identity consumption, deduplicates per canonical attempt
/// across representations, flags conflicting copies as disputed, tracks linked scoped
/// recovery in the completing attempt's bucket, guarantees exact bucket-sum equality,
/// redacts secret substrings, and preserves missing metrics and zero denominators explicitly.
pub fn aggregate_telemetry_samples(
    samples: &[TelemetryEventSample],
    snapshot: ObservationSnapshot,
    query: &TelemetryProjectionQuery,
    retained_governance_bytes: u64,
    reviewed_human_attention_denominator: Option<u64>,
    reviewed_unnecessary_questions: Option<u64>,
    observed_active_human_seconds: Option<f64>,
) -> ExecutionTelemetryProjection {
    let bucket_seconds = query.bucket_seconds.max(1);
    let mut findings_set: BTreeSet<TelemetryIntegrityFinding> = BTreeSet::new();
    let mut origin_classes: BTreeSet<EvidenceOriginClass> = BTreeSet::new();
    let mut buckets: BTreeMap<String, TelemetryBucket> = BTreeMap::new();
    let mut count_differences_by_reason: BTreeMap<String, u64> = BTreeMap::new();

    let mut bump_reason = |reason: &str| {
        *count_differences_by_reason
            .entry(reason.to_string())
            .or_insert(0) += 1;
    };

    let filter_task = non_empty_trimmed(query.task_id.as_deref());
    let filter_run = non_empty_trimmed(query.run_id.as_deref());
    let effective_expected_head = normalize_commit_revision(query.expected_head_sha.as_deref())
        .or_else(|| normalize_commit_revision(snapshot.worktree.head_commit.as_deref()));

    // Step 1: Sanitize and apply scope filters BEFORE identity consumption so an out-of-scope
    // or unbound row can never suppress a matching row or inherit the selected scope (#2957).
    let mut grouped_by_attempt: BTreeMap<String, Vec<SanitizedSample>> = BTreeMap::new();
    let mut uncovered_scope_count: u64 = 0;

    for sample in samples {
        let safe_event_id = redact_string(&sample.event_id);
        let safe_action = sanitize_telemetry_text(&sample.action);
        let safe_stage = sanitize_telemetry_text(&sample.stage);
        if safe_action != sample.action
            || safe_stage != sample.stage
            || safe_event_id != sample.event_id
        {
            findings_set.insert(TelemetryIntegrityFinding {
                code: "secret_redacted".to_string(),
                severity: "warning".to_string(),
                detail: "Secret-like substring redacted from telemetry sample before projection."
                    .to_string(),
                source_ref: safe_event_id.clone(),
            });
        }

        let sample_task = non_empty_trimmed(sample.task_id.as_deref());
        let sample_run = non_empty_trimmed(sample.run_id.as_deref());

        if let Some(ref want_task) = filter_task {
            match sample_task.as_deref() {
                Some(got) if got == want_task => {}
                Some(got) => {
                    uncovered_scope_count += 1;
                    bump_reason("mismatched_task_join");
                    findings_set.insert(TelemetryIntegrityFinding {
                        code: "mismatched_task_join".to_string(),
                        severity: "warning".to_string(),
                        detail: format!(
                            "Excluded telemetry sample belonging to task '{got}' (requested '{want_task}')."
                        ),
                        source_ref: safe_event_id,
                    });
                    continue;
                }
                None => {
                    uncovered_scope_count += 1;
                    bump_reason("unresolved_task_binding");
                    findings_set.insert(TelemetryIntegrityFinding {
                        code: "unresolved_task_binding".to_string(),
                        severity: "warning".to_string(),
                        detail: format!(
                            "Excluded telemetry sample without task_id binding; unresolved records cannot inherit requested task '{want_task}'."
                        ),
                        source_ref: safe_event_id,
                    });
                    continue;
                }
            }
        }

        if let Some(ref want_run) = filter_run {
            match sample_run.as_deref() {
                Some(got) if got == want_run => {}
                Some(got) => {
                    uncovered_scope_count += 1;
                    bump_reason("mismatched_run_join");
                    findings_set.insert(TelemetryIntegrityFinding {
                        code: "mismatched_run_join".to_string(),
                        severity: "warning".to_string(),
                        detail: format!(
                            "Excluded telemetry sample belonging to run '{got}' (requested '{want_run}')."
                        ),
                        source_ref: safe_event_id,
                    });
                    continue;
                }
                None => {
                    uncovered_scope_count += 1;
                    bump_reason("unresolved_run_binding");
                    findings_set.insert(TelemetryIntegrityFinding {
                        code: "unresolved_run_binding".to_string(),
                        severity: "warning".to_string(),
                        detail: format!(
                            "Excluded telemetry sample without run_id binding; unresolved records cannot inherit requested run '{want_run}'."
                        ),
                        source_ref: safe_event_id,
                    });
                    continue;
                }
            }
        }

        let loop_id = non_empty_trimmed(sample.loop_id.as_deref());
        let operation_key = non_empty_trimmed(sample.operation_key.as_deref());
        let retry_of_event_id = non_empty_trimmed(sample.retry_of_event_id.as_deref());
        let source_head_sha = normalize_commit_revision(sample.source_head_sha.as_deref());
        let canonical_key = canonical_attempt_key(
            &safe_event_id,
            sample_run.as_deref(),
            sample_task.as_deref(),
            loop_id.as_deref(),
            sample.attempt,
            operation_key.as_deref(),
        );

        grouped_by_attempt
            .entry(canonical_key)
            .or_default()
            .push(SanitizedSample {
                safe_event_id,
                safe_stage,
                safe_action,
                outcome_lc: sample.outcome.to_ascii_lowercase(),
                epoch_secs: sample.epoch_secs,
                origin_class: sample.origin_class,
                task_id: sample_task,
                run_id: sample_run,
                loop_id,
                attempt: sample.attempt,
                operation_key,
                retry_of_event_id,
                source_head_sha,
                context_tokens: sample.context_tokens,
                elapsed_ms: sample.elapsed_ms,
                independently_verified: sample.independently_verified,
                human_interruption: sample.human_interruption,
                approval_decision: sample.approval_decision,
                cancelled_or_partial: sample.cancelled_or_partial,
                queue_wait_us: sample.queue_wait_us,
                execution_us: sample.execution_us,
                lock_wait_us: sample.lock_wait_us,
                proof_freshness: sample.proof_freshness,
                declared_proof_refs: sample.declared_proof_refs.clone(),
            });
    }

    // Step 2: Reconcile each canonical attempt group order-independently (#2957).
    // Exact repeats collapse cleanly; complementary declared + independent records for the
    // exact same non-failing attempt join into 1 corroborated attempt; conflicting outcomes
    // or candidate revisions mark the attempt disputed (never crediting verified work).
    let mut reconciled_attempts: Vec<ReconciledAttempt> = Vec::new();
    for (canonical_key, mut group) in grouped_by_attempt {
        // Canonical sort inside group guarantees input order never affects reconciliation.
        group.sort_by(|a, b| {
            (
                a.independently_verified,
                a.origin_class,
                &a.outcome_lc,
                &a.source_head_sha,
                a.epoch_secs,
                &a.safe_event_id,
                &a.safe_action,
            )
                .cmp(&(
                    b.independently_verified,
                    b.origin_class,
                    &b.outcome_lc,
                    &b.source_head_sha,
                    b.epoch_secs,
                    &b.safe_event_id,
                    &b.safe_action,
                ))
        });

        let mut seen_ids_in_group: BTreeSet<String> = BTreeSet::new();
        let mut has_duplicate_event_id = false;
        let mut any_denial = false;
        let mut any_fail = false;
        let mut any_pass = false;
        let mut any_cancelled = false;
        let mut any_independent_pass = false;
        let mut any_independent_fail = false;
        let mut distinct_heads: BTreeSet<String> = BTreeSet::new();
        let mut group_origins: BTreeSet<EvidenceOriginClass> = BTreeSet::new();
        let mut all_event_ids: BTreeSet<String> = BTreeSet::new();
        let mut has_declared_proof_refs = false;

        for s in &group {
            if !seen_ids_in_group.insert(s.safe_event_id.clone()) {
                has_duplicate_event_id = true;
            }
            all_event_ids.insert(s.safe_event_id.clone());
            group_origins.insert(s.origin_class);
            if !s.declared_proof_refs.is_empty() {
                has_declared_proof_refs = true;
            }
            let (d, f, p, c) = classify_outcome_flags(&s.outcome_lc, s.cancelled_or_partial);
            any_denial |= d;
            any_fail |= f;
            any_pass |= p;
            any_cancelled |= c;
            if s.independently_verified && p {
                any_independent_pass = true;
            }
            if s.origin_class == EvidenceOriginClass::IndependentVerification && f {
                any_independent_fail = true;
            }
            if let Some(ref h) = s.source_head_sha {
                distinct_heads.insert(h.clone());
            }
        }

        let representative_event_id = all_event_ids
            .iter()
            .next()
            .cloned()
            .unwrap_or_else(|| canonical_key.clone());

        if has_duplicate_event_id {
            bump_reason("duplicate_event_id");
            findings_set.insert(TelemetryIntegrityFinding {
                code: "duplicate_event_id".to_string(),
                severity: "warning".to_string(),
                detail: format!(
                    "Duplicate event_id '{representative_event_id}' ignored to prevent inflated telemetry counts."
                ),
                source_ref: representative_event_id.clone(),
            });
        }

        // Conflict when copies disagree on pass vs fail/denial/cancelled, or bind distinct commits.
        let outcome_conflict = any_pass && (any_fail || any_denial || any_cancelled);
        let head_conflict = distinct_heads.len() > 1;
        let independent_conflict = any_independent_pass && any_independent_fail;
        let disputed = outcome_conflict || head_conflict || independent_conflict;
        if disputed {
            bump_reason("conflicting_attempt_record");
            findings_set.insert(TelemetryIntegrityFinding {
                code: "conflicting_attempt_record".to_string(),
                severity: "warning".to_string(),
                detail: format!(
                    "Conflicting records observed for attempt '{canonical_key}'; retained as disputed and excluded from verified useful work."
                ),
                source_ref: representative_event_id.clone(),
            });
        }

        // Conservative reconciled outcome: never drop confirmed failure or dispute!
        let reconciled_outcome = if any_fail || disputed {
            "failed".to_string()
        } else if any_denial {
            "denied".to_string()
        } else if any_cancelled {
            "cancelled_or_partial".to_string()
        } else if any_pass {
            "passed".to_string()
        } else {
            group
                .first()
                .map(|s| s.outcome_lc.clone())
                .unwrap_or_else(|| "unknown".to_string())
        };

        let reconciled_independently_verified =
            !disputed && !any_fail && !any_denial && !any_cancelled && any_independent_pass;

        // Deterministic field selection across representations (preferring corroborated/independent
        // metadata, never letting a conflicting duplicate overwrite tokens/elapsed!).
        let primary = if disputed {
            group
                .iter()
                .find(|s| {
                    let (_, f, _, _) =
                        classify_outcome_flags(&s.outcome_lc, s.cancelled_or_partial);
                    f
                })
                .unwrap_or(&group[0])
        } else if reconciled_independently_verified {
            group
                .iter()
                .find(|s| s.independently_verified)
                .unwrap_or(&group[0])
        } else {
            &group[0]
        };

        let reconciled_head = if head_conflict {
            None
        } else {
            distinct_heads.into_iter().next()
        };
        let reconciled_epoch = if disputed {
            primary.epoch_secs
        } else {
            group.iter().filter_map(|s| s.epoch_secs).min()
        };
        let reconciled_origin = if reconciled_independently_verified {
            EvidenceOriginClass::IndependentVerification
        } else {
            primary.origin_class
        };
        let (context_tokens, elapsed_ms, queue_wait_us, execution_us, lock_wait_us) = if disputed {
            (
                primary.context_tokens,
                primary.elapsed_ms,
                primary.queue_wait_us,
                primary.execution_us,
                primary.lock_wait_us,
            )
        } else {
            (
                group.iter().filter_map(|s| s.context_tokens).max(),
                group.iter().filter_map(|s| s.elapsed_ms).max(),
                group.iter().filter_map(|s| s.queue_wait_us).max(),
                group.iter().filter_map(|s| s.execution_us).max(),
                group.iter().filter_map(|s| s.lock_wait_us).max(),
            )
        };

        reconciled_attempts.push(ReconciledAttempt {
            canonical_key,
            representative_event_id,
            all_event_ids,
            safe_stage: primary.safe_stage.clone(),
            safe_action: primary.safe_action.clone(),
            outcome_lc: reconciled_outcome,
            epoch_secs: reconciled_epoch,
            origin_class: reconciled_origin,
            origin_classes: group_origins,
            task_id: group.iter().find_map(|s| s.task_id.clone()),
            run_id: group.iter().find_map(|s| s.run_id.clone()),
            loop_id: group.iter().find_map(|s| s.loop_id.clone()),
            attempt: group.iter().find_map(|s| s.attempt),
            operation_key: group.iter().find_map(|s| s.operation_key.clone()),
            retry_of_event_id: group.iter().find_map(|s| s.retry_of_event_id.clone()),
            source_head_sha: reconciled_head,
            context_tokens,
            elapsed_ms,
            independently_verified: reconciled_independently_verified,
            disputed,
            human_interruption: group.iter().any(|s| s.human_interruption),
            approval_decision: group.iter().any(|s| s.approval_decision),
            cancelled_or_partial: !reconciled_independently_verified && any_cancelled && !any_fail,
            queue_wait_us,
            execution_us,
            lock_wait_us,
            proof_freshness: if disputed {
                Some(ProofFreshness::Unproven)
            } else {
                primary.proof_freshness
            },
            has_declared_proof_refs,
        });
    }

    // Step 3: Canonical chronological/attempt sort so input reversal yields identical totals,
    // buckets, and scoped recovery transitions (#2957).
    reconciled_attempts.sort_by(|a, b| {
        (
            a.epoch_secs.is_none(),
            a.epoch_secs.unwrap_or(u64::MAX),
            a.attempt.is_none(),
            a.attempt.unwrap_or(u32::MAX),
            &a.canonical_key,
        )
            .cmp(&(
                b.epoch_secs.is_none(),
                b.epoch_secs.unwrap_or(u64::MAX),
                b.attempt.is_none(),
                b.attempt.unwrap_or(u32::MAX),
                &b.canonical_key,
            ))
    });

    let max_epoch = reconciled_attempts
        .iter()
        .filter_map(|s| s.epoch_secs)
        .max()
        .unwrap_or(0);
    let mut ring = TelemetryRingBuffer::new(TelemetryRetentionPolicy {
        bucket_seconds,
        ..Default::default()
    });

    let mut total_invocations: u64 = 0;
    let mut policy_denials: u64 = 0;
    let mut verification_passes: u64 = 0;
    let mut verification_failures: u64 = 0;
    let mut recovery_transitions: u64 = 0;
    let mut cancelled_or_partial_runs: u64 = 0;
    let mut verified_useful_work_numerator: u64 = 0;
    let mut human_interruptions_observed: u64 = 0;
    let mut approval_decisions_observed: u64 = 0;
    let mut suppressed_escalation_risk_count: u64 = 0;
    let mut declared_attempts_observed: u64 = 0;
    let mut independently_evidenced_attempts: u64 = 0;
    let mut disputed_attempts: u64 = 0;

    let mut token_sum: u64 = 0;
    let mut any_tokens_observed = false;
    let mut elapsed_sum: u64 = 0;
    let mut any_elapsed_observed = false;

    // Scoped failure tracking keyed by logical operation identity (never a single global flag!).
    let mut active_failures_by_op: BTreeMap<String, RecordedFailure> = BTreeMap::new();
    let mut recorded_failed_event_ids: BTreeMap<String, String> = BTreeMap::new();

    for att in &reconciled_attempts {
        if att.disputed {
            disputed_attempts += 1;
            uncovered_scope_count += 1;
        }
        if att
            .origin_classes
            .contains(&EvidenceOriginClass::InstrumentedRealAgent)
            && !att.independently_verified
        {
            declared_attempts_observed += 1;
        }
        origin_classes.insert(att.origin_class);
        total_invocations += 1;

        let (is_denial, is_fail, is_pass, is_cancelled_partial) =
            classify_outcome_flags(&att.outcome_lc, att.cancelled_or_partial);

        // Candidate head matching: unresolved `None` NEVER inherits an expected candidate head!
        let head_matches = match (&effective_expected_head, &att.source_head_sha) {
            (Some(exp), Some(got)) if exp == got => true,
            (Some(exp), Some(got)) => {
                if att.independently_verified || query.expected_head_sha.is_some() {
                    bump_reason("mismatched_source_join");
                    findings_set.insert(TelemetryIntegrityFinding {
                        code: "mismatched_source_join".to_string(),
                        severity: "warning".to_string(),
                        detail: format!(
                            "Sample bound to source head '{got}' does not match expected head '{exp}'; excluded from current verified numerator."
                        ),
                        source_ref: att.representative_event_id.clone(),
                    });
                }
                false
            }
            (Some(exp), None) => {
                if att.independently_verified || query.expected_head_sha.is_some() {
                    bump_reason("unresolved_source_head_binding");
                    findings_set.insert(TelemetryIntegrityFinding {
                        code: "unresolved_source_head_binding".to_string(),
                        severity: "warning".to_string(),
                        detail: format!(
                            "Sample '{}' omits source_head_sha binding and cannot inherit expected head '{exp}'.",
                            att.representative_event_id
                        ),
                        source_ref: att.representative_event_id.clone(),
                    });
                }
                false
            }
            (None, _) => true,
        };

        // Logical operation scope key for linked failure -> recovery correlation.
        let op_scope_key: Option<String> = if let Some(ref op) = att.operation_key {
            Some(format!(
                "op:{}:{}:{}",
                att.run_id.as_deref().unwrap_or("<unbound_run>"),
                att.task_id.as_deref().unwrap_or("<unbound_task>"),
                op
            ))
        } else if let Some(ref lid) = att.loop_id {
            Some(format!(
                "op:{}:{}:loop:{}",
                att.run_id.as_deref().unwrap_or("<unbound_run>"),
                att.task_id.as_deref().unwrap_or("<unbound_task>"),
                lid
            ))
        } else if att.epoch_secs.is_some() {
            Some(format!(
                "stage:{}:{}",
                att.task_id.as_deref().unwrap_or("<unbound_task>"),
                att.safe_stage
            ))
        } else {
            None
        };

        let mut recovered_in_this_attempt = false;
        if is_denial {
            policy_denials += 1;
        }
        if is_fail {
            verification_failures += 1;
            if let Some(ref op_key) = op_scope_key {
                active_failures_by_op.insert(
                    op_key.clone(),
                    RecordedFailure {
                        attempt: att.attempt,
                        epoch_secs: att.epoch_secs,
                        event_ids: att.all_event_ids.clone(),
                    },
                );
                for eid in &att.all_event_ids {
                    recorded_failed_event_ids.insert(eid.clone(), op_key.clone());
                }
            } else {
                for eid in &att.all_event_ids {
                    recorded_failed_event_ids.insert(eid.clone(), format!("evt:{eid}"));
                }
            }
        }
        if is_pass {
            verification_passes += 1;
            // Recovery requires an applicable independent passing verification linked to a
            // prior failed attempt via explicit `retry_of_event_id` OR strict attempt/timestamp
            // order within the SAME logical operation scope — never across unrelated operations,
            // unordered pairs, or uncorroborated declarations (#2957).
            if att.independently_verified && head_matches {
                if let Some(ref retry_target) = att.retry_of_event_id
                    && let Some(linked_op) = recorded_failed_event_ids.remove(retry_target)
                {
                    active_failures_by_op.remove(&linked_op);
                    recovered_in_this_attempt = true;
                } else if let Some(ref op_key) = op_scope_key
                    && let Some(prev) = active_failures_by_op.get(op_key)
                {
                    let attempt_ordered = prev
                        .attempt
                        .zip(att.attempt)
                        .is_some_and(|(old_a, new_a)| new_a > old_a);
                    let time_ordered = prev
                        .epoch_secs
                        .zip(att.epoch_secs)
                        .is_some_and(|(old_t, new_t)| new_t > old_t);
                    if attempt_ordered || time_ordered {
                        if let Some(consumed) = active_failures_by_op.remove(op_key) {
                            for eid in &consumed.event_ids {
                                recorded_failed_event_ids.remove(eid);
                            }
                        }
                        recovered_in_this_attempt = true;
                    }
                }
            }

            if recovered_in_this_attempt {
                recovery_transitions += 1;
            }

            if att.independently_verified && head_matches {
                verified_useful_work_numerator += 1;
                independently_evidenced_attempts += 1;
            } else if !att.independently_verified {
                uncovered_scope_count += 1;
                bump_reason("uncorroborated_declared_claim");
                if att.has_declared_proof_refs {
                    bump_reason("declared_proof_ref_uncorroborated");
                }
                findings_set.insert(TelemetryIntegrityFinding {
                    code: "uncorroborated_declared_claim".to_string(),
                    severity: "info".to_string(),
                    detail: "Declared pass without independent verification excluded from verified_useful_work_numerator.".to_string(),
                    source_ref: att.representative_event_id.clone(),
                });
            } else {
                uncovered_scope_count += 1;
            }
        }
        if is_cancelled_partial {
            cancelled_or_partial_runs += 1;
            bump_reason("partial_or_cancelled_run");
            findings_set.insert(TelemetryIntegrityFinding {
                code: "partial_or_cancelled_run".to_string(),
                severity: "info".to_string(),
                detail: "Partial or cancelled execution retained in telemetry denominator."
                    .to_string(),
                source_ref: att.representative_event_id.clone(),
            });
        }
        if att.human_interruption {
            human_interruptions_observed += 1;
        }
        if att.approval_decision {
            approval_decisions_observed += 1;
        }
        if att.safe_stage.to_ascii_lowercase().contains("bypass")
            || att
                .safe_action
                .to_ascii_lowercase()
                .contains("suppressed_escalation")
        {
            suppressed_escalation_risk_count += 1;
        }
        if let Some(toks) = att.context_tokens {
            token_sum = token_sum.saturating_add(toks);
            any_tokens_observed = true;
        }
        if let Some(ms) = att.elapsed_ms {
            elapsed_sum = elapsed_sum.saturating_add(ms);
            any_elapsed_observed = true;
        }

        let (bucket_key, bucket_start_epoch) = match att.epoch_secs {
            Some(ts) => {
                let start = (ts / bucket_seconds) * bucket_seconds;
                (format!("epoch:{start}"), Some(start))
            }
            None => ("unbucketed:no_timestamp".to_string(), None),
        };
        let entry = buckets
            .entry(bucket_key.clone())
            .or_insert_with(|| TelemetryBucket {
                bucket_key,
                bucket_start_epoch,
                event_count: 0,
                invocations: 0,
                policy_denials: 0,
                verification_passes: 0,
                verification_failures: 0,
                recovery_transitions: 0,
                cancelled_or_partial_runs: 0,
            });
        entry.event_count += 1;
        entry.invocations += 1;
        if is_denial {
            entry.policy_denials += 1;
        }
        if is_pass {
            entry.verification_passes += 1;
        }
        if is_fail {
            entry.verification_failures += 1;
        }
        if recovered_in_this_attempt {
            entry.recovery_transitions += 1;
        }
        if is_cancelled_partial {
            entry.cancelled_or_partial_runs += 1;
        }

        let diag_outcome = if is_denial {
            DiagnosticOutcome::Denied
        } else if is_cancelled_partial {
            DiagnosticOutcome::CancelledOrPartial
        } else if is_fail {
            DiagnosticOutcome::Failed
        } else if is_pass {
            DiagnosticOutcome::Succeeded
        } else {
            DiagnosticOutcome::Unknown
        };
        let diag_freshness = if is_pass && att.independently_verified && head_matches {
            ProofFreshness::Fresh
        } else if is_pass && att.independently_verified && !head_matches {
            ProofFreshness::Stale
        } else if att.disputed || is_fail || att.outcome_lc == "not_proven" {
            ProofFreshness::Unproven
        } else {
            att.proof_freshness.unwrap_or(ProofFreshness::Unknown)
        };
        ring.record(
            RawDiagnosticSample {
                epoch_secs: att.epoch_secs.unwrap_or(max_epoch),
                stage: att.safe_stage.clone(),
                operation: att.safe_action.clone(),
                outcome: diag_outcome,
                proof_freshness: diag_freshness,
                queue_wait_us: att.queue_wait_us,
                execution_us: att
                    .execution_us
                    .or_else(|| att.elapsed_ms.map(|ms| ms.saturating_mul(1_000))),
                lock_wait_us: att.lock_wait_us,
                lock_contended: att.lock_wait_us.is_some_and(|w| w > 0),
                repo_identifier: None,
            },
            max_epoch,
        );
    }

    let operational_diagnostics = ring.report(WorkloadSizeMetrics::default(), None);

    let context_tokens_observed = any_tokens_observed.then_some(token_sum);
    let elapsed_ms_observed = any_elapsed_observed.then_some(elapsed_sum);

    let mut missing_measurements = Vec::new();
    if reviewed_human_attention_denominator.is_none() {
        missing_measurements.push("human_attention_denominator".to_string());
    } else if reviewed_human_attention_denominator == Some(0) {
        missing_measurements
            .push("ratio_verified_per_human_attention:zero_denominator".to_string());
    }
    if reviewed_unnecessary_questions.is_none() {
        missing_measurements.push("unnecessary_questions_observed".to_string());
    }
    if observed_active_human_seconds.is_none() {
        missing_measurements.push("active_human_seconds".to_string());
    }
    if context_tokens_observed.is_none() {
        missing_measurements.push("context_tokens_observed".to_string());
    }
    if elapsed_ms_observed.is_none() {
        missing_measurements.push("elapsed_ms_observed".to_string());
    }

    let (ratio_verified_per_human_attention, ratio_status) =
        match reviewed_human_attention_denominator {
            None => (None, "unavailable_missing_denominator".to_string()),
            Some(0) => (None, "unavailable_zero_denominator".to_string()),
            Some(denom) => (
                Some(verified_useful_work_numerator as f64 / denom as f64),
                "available".to_string(),
            ),
        };

    let returned_events = reconciled_attempts.len();
    let total_events = samples.len();
    let clamped_limit = query.limit.clamp(1, HARD_TELEMETRY_LIMIT);
    let has_more = total_events > clamped_limit;
    let endpoint_semantics = build_endpoint_semantics(
        &snapshot,
        "observe.telemetry",
        "execution_telemetry",
        query
            .task_id
            .as_deref()
            .or(query.run_id.as_deref())
            .or(snapshot.worktree.head_commit.as_deref())
            .unwrap_or("repository"),
        "decapod::core::telemetry + events + governance_document",
        AuthorityEvidenceClass::RecordedObservation,
    );
    let coverage = build_bounded_coverage(
        &snapshot,
        "execution_telemetry",
        returned_events,
        if snapshot.backend_profile == "cloud" {
            None
        } else {
            Some(returned_events)
        },
        if snapshot.backend_profile == "cloud" {
            TotalsSemantics::Unknown
        } else if has_more {
            TotalsSemantics::Capped
        } else {
            TotalsSemantics::Exact
        },
        has_more,
    );

    ExecutionTelemetryProjection {
        schema_version: OBSERVE_SCHEMA_VERSION.to_string(),
        telemetry_schema_version: "decapod.execution-telemetry.v1".to_string(),
        read_only: true,
        authoritative: false,
        endpoint_semantics,
        coverage,
        snapshot,
        bucket_seconds,
        evidence_classes_present: origin_classes.into_iter().collect(),
        useful_work: UsefulWorkRatio {
            verified_useful_work_numerator,
            human_attention_denominator: reviewed_human_attention_denominator,
            ratio_verified_per_human_attention,
            human_interruptions_observed,
            approval_decisions_observed,
            unnecessary_questions_observed: reviewed_unnecessary_questions,
            suppressed_escalation_risk_count,
            active_human_seconds: observed_active_human_seconds,
            eligible_population: total_invocations,
            uncovered_scope_count,
            ratio_status,
            definition: "verified_useful_work_numerator counts only independently corroborated passing outcomes bound to the selected attempt and candidate revision; unreviewed or zero human attention leaves the ratio unavailable rather than fabricated zero.".to_string(),
        },
        total_invocations,
        policy_denials,
        verification_passes,
        verification_failures,
        recovery_transitions,
        cancelled_or_partial_runs,
        retained_governance_bytes,
        context_tokens_observed,
        elapsed_ms_observed,
        missing_measurements,
        series: buckets.into_values().collect(),
        operational_diagnostics,
        integrity_findings: findings_set.into_iter().collect(),
        attribution_limits: vec![
            "Read-only local projection over recorded kernel, trajectory, and trace artifacts; never grants validation or publication authority.".to_string(),
            "Unavailable token, elapsed-time, and reviewed human-attention metrics (including zero denominators) are preserved as explicit nulls.".to_string(),
            "Deterministic test fixtures and real-host runs are tagged separately via evidence_classes_present and cannot be extrapolated across classes.".to_string(),
            "Recovery transitions count linked failed-to-passed retries within the same operation scope only and do not establish causal root cause.".to_string(),
        ],
        pagination: TelemetryPagination {
            after_seq: query.after_seq,
            limit: clamped_limit,
            returned_events,
            total_events,
            has_more,
        },
        declared_attempts_observed,
        independently_evidenced_attempts,
        disputed_attempts,
        count_differences_by_reason,
    }
}

/// Project deterministic read-only execution telemetry for `repo_root` (#1095, #2957).
pub fn project_execution_telemetry(
    repo_root: &Path,
    query: &TelemetryProjectionQuery,
) -> Result<ExecutionTelemetryProjection, DecapodError> {
    validate_requested_schema_version(query.expected_schema_version.as_deref())?;
    resolve_and_validate_backend_profile(repo_root, query.backend_profile.as_deref())?;
    let clamped_limit = query.limit.clamp(1, HARD_TELEMETRY_LIMIT);
    let is_cloud = is_cloud_backend(repo_root);
    let (
        snapshot,
        (timeline_proj, gov_json, retained_bytes, witness_meta, sqlite_ver_samples, covered_db_ids),
    ) = capture_observation_with(repo_root, |root, data_root| {
        let timeline_q = TimelineProjectionQuery {
            after_seq: query.after_seq,
            limit: clamped_limit,
            stream: None,
            expected_schema_version: query.expected_schema_version.clone(),
            backend_profile: query.backend_profile.clone(),
        };
        let timeline = project_activity_timeline(root, &timeline_q)?;
        let gov = load_raw_governance_json_readonly(root);
        let bytes = measure_retained_governance_bytes(root);
        let witness_meta = load_observed_path_witness_metadata(root);
        let (ver_samples, covered_ids) = inspect_sqlite_verification_samples(data_root, is_cloud);
        Ok((timeline, gov, bytes, witness_meta, ver_samples, covered_ids))
    })?;

    if let Some(ref expected_repo) = query.expected_repo_id
        && expected_repo != &snapshot.repository.repo_id
    {
        return Err(DecapodError::ValidationError(format!(
            "CROSS_SCOPE_DENIED: telemetry query expected repo_id '{expected_repo}' but repository is '{}'",
            snapshot.repository.repo_id
        )));
    }

    let traj_run_id = gov_json
        .as_ref()
        .and_then(|d| d.pointer("/sections/trajectory/run_id"))
        .and_then(Value::as_str);
    let receipt_head_sha = gov_json
        .as_ref()
        .and_then(|d| d.pointer("/sections/validation/git_revision"))
        .and_then(Value::as_str);

    let mut samples: Vec<TelemetryEventSample> = timeline_proj
        .entries
        .iter()
        .filter(|entry| !covered_db_ids.contains(&entry.event_id))
        .map(|entry| {
            sample_from_timeline_entry(
                entry,
                traj_run_id,
                receipt_head_sha,
                witness_meta.get(&entry.event_id),
            )
        })
        .collect();
    samples.extend(sqlite_ver_samples);
    samples.extend(inspect_governance_for_samples(gov_json.as_ref()));

    let mut proj =
        aggregate_telemetry_samples(&samples, snapshot, query, retained_bytes, None, None, None);

    // Propagate upstream timeline pagination, cursor truncation, history gaps, and missing
    // source diagnostics into reported telemetry coverage so truncation never disappears (#2957).
    let upstream_has_more = timeline_proj.cursor.has_more || timeline_proj.coverage.has_more;
    let upstream_partial = timeline_proj.coverage.partial_response
        || timeline_proj
            .history_markers
            .as_ref()
            .is_some_and(|m| m.partial_history || m.gap_detected || m.compacted_history);
    if upstream_has_more {
        proj.coverage.has_more = true;
        proj.pagination.has_more = true;
        proj.coverage.partial_response = true;
        if proj.coverage.totals_semantics == TotalsSemantics::Exact {
            proj.coverage.totals_semantics = TotalsSemantics::Capped;
            proj.coverage.total = None;
        }
    }
    if upstream_partial {
        proj.coverage.partial_response = true;
        if proj.coverage.totals_semantics == TotalsSemantics::Exact {
            proj.coverage.totals_semantics = TotalsSemantics::Capped;
        }
    }
    if timeline_proj.coverage.totals_semantics == TotalsSemantics::Unknown {
        proj.coverage.totals_semantics = TotalsSemantics::Unknown;
        proj.coverage.total = None;
    }
    if gov_json.is_none() {
        proj.coverage.partial_response = true;
        proj.coverage.missing_fields.push(TypedObservationDiagnostic {
            code: "GOVERNANCE_DOCUMENT_MISSING".to_string(),
            category: DiagnosticCategory::Missing,
            subject_ref: Some(GOVERNANCE_PATH.to_string()),
            detail: "governance.json is absent or unreadable; declared trajectory and validation receipt coverage is incomplete".to_string(),
        });
    }
    for diag in timeline_proj.coverage.missing_fields {
        if !proj
            .coverage
            .missing_fields
            .iter()
            .any(|existing| existing.code == diag.code && existing.subject_ref == diag.subject_ref)
        {
            proj.coverage.missing_fields.push(diag);
        }
    }
    for diag in timeline_proj.coverage.denial_reasons {
        if !proj
            .coverage
            .denial_reasons
            .iter()
            .any(|existing| existing.code == diag.code && existing.subject_ref == diag.subject_ref)
        {
            proj.coverage.denial_reasons.push(diag);
        }
    }
    for diag in timeline_proj.coverage.staleness_reasons {
        if !proj
            .coverage
            .staleness_reasons
            .iter()
            .any(|existing| existing.code == diag.code && existing.subject_ref == diag.subject_ref)
        {
            proj.coverage.staleness_reasons.push(diag);
        }
    }

    let diag_snap = crate::core::telemetry::collect_workspace_diagnostic_telemetry(
        repo_root,
        samples
            .iter()
            .filter_map(|s| s.epoch_secs)
            .max()
            .unwrap_or(0),
        TelemetryRetentionPolicy {
            bucket_seconds: query.bucket_seconds.max(1),
            ..Default::default()
        },
    );
    proj.operational_diagnostics.workload = diag_snap.workload;
    Ok(proj)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::observability_projections::snapshot::capture_observation_with;
    use tempfile::tempdir;

    fn sample_snapshot(dir: &Path) -> ObservationSnapshot {
        capture_observation_with(dir, |_, _| Ok(())).unwrap().0
    }

    #[test]
    fn telemetry_dedupes_duplicates_retains_cancelled_redacts_secrets_and_keeps_missing_null() {
        let dir = tempdir().unwrap();
        let snap = sample_snapshot(dir.path());
        let samples = vec![
            TelemetryEventSample {
                event_id: "evt-1".to_string(),
                epoch_secs: Some(1_700_000_010),
                stage: "validation".to_string(),
                action: "run check with Bearer ghp_1234567890abcdefghijklmnop".to_string(),
                outcome: "failed".to_string(),
                origin_class: EvidenceOriginClass::IndependentVerification,
                task_id: Some("code_1".to_string()),
                source_head_sha: Some("aaa".to_string()),
                ..Default::default()
            },
            // Duplicate event_id must be ignored and flagged (and conflicting copy stays disputed).
            TelemetryEventSample {
                event_id: "evt-1".to_string(),
                epoch_secs: Some(1_700_000_010),
                stage: "validation".to_string(),
                action: "duplicate".to_string(),
                outcome: "passed".to_string(),
                origin_class: EvidenceOriginClass::IndependentVerification,
                task_id: Some("code_1".to_string()),
                source_head_sha: Some("aaa".to_string()),
                context_tokens: Some(999),
                elapsed_ms: Some(100),
                independently_verified: true,
                ..Default::default()
            },
            // Recovery pass with independent verification.
            TelemetryEventSample {
                event_id: "evt-2".to_string(),
                epoch_secs: Some(1_700_000_040),
                stage: "validation".to_string(),
                action: "rerun check".to_string(),
                outcome: "passed".to_string(),
                origin_class: EvidenceOriginClass::IndependentVerification,
                task_id: Some("code_1".to_string()),
                source_head_sha: Some("aaa".to_string()),
                independently_verified: true,
                approval_decision: true,
                queue_wait_us: Some(15),
                execution_us: Some(250),
                lock_wait_us: Some(10),
                ..Default::default()
            },
            // Self-declared pass without independent verification must NOT increment numerator.
            TelemetryEventSample {
                event_id: "evt-3".to_string(),
                epoch_secs: Some(1_700_000_080),
                stage: "completion".to_string(),
                action: "agent claims done".to_string(),
                outcome: "passed".to_string(),
                origin_class: EvidenceOriginClass::InstrumentedRealAgent,
                task_id: Some("code_1".to_string()),
                source_head_sha: Some("aaa".to_string()),
                ..Default::default()
            },
            // Cancelled run retained in denominator.
            TelemetryEventSample {
                event_id: "evt-4".to_string(),
                epoch_secs: Some(1_700_000_090),
                stage: "execution".to_string(),
                action: "timeout".to_string(),
                outcome: "cancelled_or_partial".to_string(),
                origin_class: EvidenceOriginClass::InstrumentedRealAgent,
                task_id: Some("code_1".to_string()),
                source_head_sha: Some("aaa".to_string()),
                human_interruption: true,
                cancelled_or_partial: true,
                ..Default::default()
            },
            // Wrong task join excluded and flagged.
            TelemetryEventSample {
                event_id: "evt-5".to_string(),
                epoch_secs: Some(1_700_000_095),
                stage: "validation".to_string(),
                action: "other task".to_string(),
                outcome: "passed".to_string(),
                origin_class: EvidenceOriginClass::DeterministicMock,
                task_id: Some("code_other".to_string()),
                source_head_sha: Some("aaa".to_string()),
                context_tokens: Some(500),
                elapsed_ms: Some(50),
                independently_verified: true,
                ..Default::default()
            },
            // Wrong source head join excluded from verified numerator and flagged.
            TelemetryEventSample {
                event_id: "evt-6".to_string(),
                epoch_secs: Some(1_700_000_099),
                stage: "validation".to_string(),
                action: "stale commit pass".to_string(),
                outcome: "passed".to_string(),
                origin_class: EvidenceOriginClass::IndependentVerification,
                task_id: Some("code_1".to_string()),
                source_head_sha: Some("bbb_stale".to_string()),
                independently_verified: true,
                ..Default::default()
            },
        ];
        let query = TelemetryProjectionQuery {
            task_id: Some("code_1".to_string()),
            expected_head_sha: Some("aaa".to_string()),
            bucket_seconds: 60,
            ..Default::default()
        };
        let proj = aggregate_telemetry_samples(&samples, snap, &query, 1024, None, None, None);
        assert!(proj.read_only);
        assert!(!proj.authoritative);
        assert_eq!(proj.useful_work.verified_useful_work_numerator, 1);
        assert_eq!(proj.useful_work.human_attention_denominator, None);
        assert_eq!(proj.useful_work.ratio_verified_per_human_attention, None);
        assert_eq!(
            proj.useful_work.ratio_status,
            "unavailable_missing_denominator"
        );
        assert_eq!(proj.useful_work.approval_decisions_observed, 1);
        assert_eq!(proj.useful_work.human_interruptions_observed, 1);
        assert_eq!(proj.recovery_transitions, 1);
        assert_eq!(
            proj.series
                .iter()
                .map(|b| b.recovery_transitions)
                .sum::<u64>(),
            proj.recovery_transitions
        );
        assert_eq!(proj.cancelled_or_partial_runs, 1);
        assert_eq!(proj.context_tokens_observed, None);
        assert_eq!(proj.elapsed_ms_observed, None);
        assert!(
            proj.missing_measurements
                .contains(&"context_tokens_observed".to_string())
        );
        assert!(
            proj.missing_measurements
                .contains(&"human_attention_denominator".to_string())
        );
        assert_eq!(proj.series.len(), 2);

        let codes: BTreeSet<&str> = proj
            .integrity_findings
            .iter()
            .map(|f| f.code.as_str())
            .collect();
        assert!(codes.contains("secret_redacted"));
        assert!(codes.contains("duplicate_event_id"));
        assert!(codes.contains("conflicting_attempt_record"));
        assert!(codes.contains("mismatched_task_join"));
        assert!(codes.contains("mismatched_source_join"));
        assert!(codes.contains("uncorroborated_declared_claim"));
        assert!(codes.contains("partial_or_cancelled_run"));
        let serialized = serde_json::to_string(&proj).unwrap();
        assert!(!serialized.contains("ghp_1234567890abcdefghijklmnop"));
        assert!(!proj.operational_diagnostics.can_grant_authority);
        assert!(proj.operational_diagnostics.diagnostic_only);
        assert!(proj.operational_diagnostics.repo_digest.is_none());
        assert_eq!(proj.operational_diagnostics.proof_freshness.fresh, 1);
        assert_eq!(
            proj.operational_diagnostics.execution.map(|q| q.p50_us),
            Some(250)
        );
    }

    #[test]
    fn issue_2957_scoped_recovery_unrelated_op_unordered_pair_and_bucket_totals() {
        let dir = tempdir().unwrap();
        let snap = sample_snapshot(dir.path());
        // Witnessed failure for A (bucket 1), pass for B (bucket 1), linked retry pass for A (bucket 2),
        // plus an unbucketed event and an unordered fail/pass pair for C (no attempt or timestamp order).
        let samples = vec![
            TelemetryEventSample {
                event_id: "a-fail-1".to_string(),
                epoch_secs: Some(1_700_000_010),
                stage: "validation".to_string(),
                action: "check A".to_string(),
                outcome: "failed".to_string(),
                origin_class: EvidenceOriginClass::IndependentVerification,
                task_id: Some("t1".to_string()),
                run_id: Some("r1".to_string()),
                operation_key: Some("op-A".to_string()),
                attempt: Some(1),
                source_head_sha: Some("shaA".to_string()),
                ..Default::default()
            },
            TelemetryEventSample {
                event_id: "b-pass-1".to_string(),
                epoch_secs: Some(1_700_000_020),
                stage: "validation".to_string(),
                action: "check B".to_string(),
                outcome: "passed".to_string(),
                origin_class: EvidenceOriginClass::IndependentVerification,
                task_id: Some("t1".to_string()),
                run_id: Some("r1".to_string()),
                operation_key: Some("op-B".to_string()),
                attempt: Some(1),
                source_head_sha: Some("shaA".to_string()),
                independently_verified: true,
                ..Default::default()
            },
            // Unordered pair for C (no timestamp, no attempt, no retry_of_event_id): 0 recoveries!
            TelemetryEventSample {
                event_id: "c-fail-unord".to_string(),
                epoch_secs: None,
                stage: "validation".to_string(),
                action: "check C".to_string(),
                outcome: "failed".to_string(),
                origin_class: EvidenceOriginClass::IndependentVerification,
                task_id: Some("t1".to_string()),
                run_id: Some("r1".to_string()),
                operation_key: Some("op-C".to_string()),
                source_head_sha: Some("shaA".to_string()),
                ..Default::default()
            },
            TelemetryEventSample {
                event_id: "c-pass-unord".to_string(),
                epoch_secs: None,
                stage: "validation".to_string(),
                action: "check C".to_string(),
                outcome: "passed".to_string(),
                origin_class: EvidenceOriginClass::IndependentVerification,
                task_id: Some("t1".to_string()),
                run_id: Some("r1".to_string()),
                operation_key: Some("op-C".to_string()),
                source_head_sha: Some("shaA".to_string()),
                independently_verified: true,
                ..Default::default()
            },
        ];

        let query = TelemetryProjectionQuery {
            task_id: Some("t1".to_string()),
            run_id: Some("r1".to_string()),
            expected_head_sha: Some("shaA".to_string()),
            bucket_seconds: 60,
            ..Default::default()
        };

        // Before linked retry of A: B passing MUST yield 0 recoveries (and unordered C yields 0).
        let before_retry =
            aggregate_telemetry_samples(&samples, snap.clone(), &query, 0, Some(0), None, None);
        assert_eq!(before_retry.recovery_transitions, 0);
        assert_eq!(
            before_retry.useful_work.ratio_verified_per_human_attention,
            None
        );
        assert_eq!(
            before_retry.useful_work.ratio_status,
            "unavailable_zero_denominator"
        );

        // Add linked successful retry of A in bucket 2 (epoch 1_700_000_070 -> bucket start 1_700_000_040).
        let mut with_retry = samples.clone();
        with_retry.push(TelemetryEventSample {
            event_id: "a-pass-2".to_string(),
            epoch_secs: Some(1_700_000_070),
            stage: "validation".to_string(),
            action: "check A retry".to_string(),
            outcome: "passed".to_string(),
            origin_class: EvidenceOriginClass::IndependentVerification,
            task_id: Some("t1".to_string()),
            run_id: Some("r1".to_string()),
            operation_key: Some("op-A".to_string()),
            attempt: Some(2),
            retry_of_event_id: Some("a-fail-1".to_string()),
            source_head_sha: Some("shaA".to_string()),
            independently_verified: true,
            ..Default::default()
        });

        let after_retry =
            aggregate_telemetry_samples(&with_retry, snap.clone(), &query, 0, Some(3), None, None);
        assert_eq!(after_retry.recovery_transitions, 1);
        assert_eq!(after_retry.useful_work.verified_useful_work_numerator, 3);
        assert_eq!(after_retry.useful_work.ratio_status, "available");
        assert_eq!(
            after_retry.useful_work.ratio_verified_per_human_attention,
            Some(1.0)
        );
        // Recovery counted strictly in completing attempt's bucket (1_700_000_040 = floor(1700000070/60)*60).
        let completing_bucket = after_retry
            .series
            .iter()
            .find(|b| b.bucket_start_epoch == Some((1_700_000_070 / 60) * 60))
            .expect("completing attempt bucket");
        assert_eq!(completing_bucket.recovery_transitions, 1);
        // Exact bucket sum equality across ALL counters including unbucketed events!
        assert_eq!(
            after_retry
                .series
                .iter()
                .map(|b| b.invocations)
                .sum::<u64>(),
            after_retry.total_invocations
        );
        assert_eq!(
            after_retry
                .series
                .iter()
                .map(|b| b.policy_denials)
                .sum::<u64>(),
            after_retry.policy_denials
        );
        assert_eq!(
            after_retry
                .series
                .iter()
                .map(|b| b.verification_passes)
                .sum::<u64>(),
            after_retry.verification_passes
        );
        assert_eq!(
            after_retry
                .series
                .iter()
                .map(|b| b.verification_failures)
                .sum::<u64>(),
            after_retry.verification_failures
        );
        assert_eq!(
            after_retry
                .series
                .iter()
                .map(|b| b.recovery_transitions)
                .sum::<u64>(),
            after_retry.recovery_transitions
        );
        assert_eq!(
            after_retry
                .series
                .iter()
                .map(|b| b.cancelled_or_partial_runs)
                .sum::<u64>(),
            after_retry.cancelled_or_partial_runs
        );

        // Reversing input order and repeating a copy yields identical totals and buckets!
        let mut reversed = with_retry.clone();
        reversed.push(with_retry[4].clone());
        reversed.reverse();
        let after_rev =
            aggregate_telemetry_samples(&reversed, snap, &query, 0, Some(3), None, None);
        assert_eq!(after_rev.total_invocations, after_retry.total_invocations);
        assert_eq!(
            after_rev.useful_work.verified_useful_work_numerator,
            after_retry.useful_work.verified_useful_work_numerator
        );
        assert_eq!(
            after_rev.recovery_transitions,
            after_retry.recovery_transitions
        );
        assert_eq!(after_rev.series, after_retry.series);
    }

    #[test]
    fn issue_2957_scope_filtering_before_id_consumption_and_no_unbound_inheritance() {
        let dir = tempdir().unwrap();
        let snap = sample_snapshot(dir.path());
        // Out-of-scope task_other uses the EXACT same event_id BEFORE matching task_1,
        // plus an unbound sample (`task_id: None`, `source_head_sha: None`) must NOT inherit scope!
        let samples = vec![
            TelemetryEventSample {
                event_id: "loop:verify:attempt:1".to_string(),
                epoch_secs: Some(1_700_000_010),
                stage: "validation".to_string(),
                action: "other task verify".to_string(),
                outcome: "passed".to_string(),
                origin_class: EvidenceOriginClass::IndependentVerification,
                task_id: Some("task_other".to_string()),
                run_id: Some("run_other".to_string()),
                loop_id: Some("verify".to_string()),
                attempt: Some(1),
                source_head_sha: Some("sha1".to_string()),
                independently_verified: true,
                ..Default::default()
            },
            TelemetryEventSample {
                event_id: "loop:verify:attempt:1".to_string(),
                epoch_secs: Some(1_700_000_020),
                stage: "validation".to_string(),
                action: "selected task verify".to_string(),
                outcome: "passed".to_string(),
                origin_class: EvidenceOriginClass::IndependentVerification,
                task_id: Some("task_1".to_string()),
                run_id: Some("run_1".to_string()),
                loop_id: Some("verify".to_string()),
                attempt: Some(1),
                source_head_sha: Some("sha1".to_string()),
                independently_verified: true,
                ..Default::default()
            },
            TelemetryEventSample {
                event_id: "unbound-task-sample".to_string(),
                epoch_secs: Some(1_700_000_030),
                stage: "validation".to_string(),
                action: "missing task binding".to_string(),
                outcome: "passed".to_string(),
                origin_class: EvidenceOriginClass::IndependentVerification,
                task_id: None,
                run_id: Some("run_1".to_string()),
                source_head_sha: Some("sha1".to_string()),
                independently_verified: true,
                ..Default::default()
            },
            TelemetryEventSample {
                event_id: "unbound-head-sample".to_string(),
                epoch_secs: Some(1_700_000_040),
                stage: "validation".to_string(),
                action: "missing head binding".to_string(),
                outcome: "passed".to_string(),
                origin_class: EvidenceOriginClass::IndependentVerification,
                task_id: Some("task_1".to_string()),
                run_id: Some("run_1".to_string()),
                source_head_sha: None,
                independently_verified: true,
                ..Default::default()
            },
        ];

        let query = TelemetryProjectionQuery {
            task_id: Some("task_1".to_string()),
            expected_head_sha: Some("sha1".to_string()),
            ..Default::default()
        };
        let proj = aggregate_telemetry_samples(&samples, snap, &query, 0, None, None, None);
        // Unrelated task_other row did NOT suppress task_1's matching attempt; unbound rows did NOT inherit!
        assert_eq!(proj.useful_work.verified_useful_work_numerator, 1);
        assert_eq!(proj.total_invocations, 2); // task_1's loop:verify:attempt:1 + unbound-head-sample
        let codes: BTreeSet<&str> = proj
            .integrity_findings
            .iter()
            .map(|f| f.code.as_str())
            .collect();
        assert!(codes.contains("mismatched_task_join"));
        assert!(codes.contains("unresolved_task_binding"));
        assert!(codes.contains("unresolved_source_head_binding"));
    }
}
