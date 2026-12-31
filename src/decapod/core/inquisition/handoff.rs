//! `inquisition.handoff`: Zero-transcript `PortableContextBundleV2` composition
//! carrying converged intent, exact commit/branch/tag anchor, active custody,
//! verified claims, open obligations, structured ADR rejected alternatives,
//! unresolved assumptions, epistemic frontier denominators, live delivery chain
//! state (`first_broken_link`), `lesson -> regression_task` loop closures, LCM
//! summary handles, and risk/abstention signals without chat transcript bloat
//! (`DecapodLabs/decapod#2447`, `#2881`).

use crate::core::causal_graph::{CausalGraphQuery, RevisionAnchor, project_causal_graph_readonly};
use crate::core::cloud_observation::canonical_json_sha256;
use crate::core::db;
use crate::core::db_maintenance::redact_secrets;
use crate::core::decide_compat::{
    DecisionAssumption, DecisionProvenanceClass, LessonRegressionBinding,
    MaterialDecisionDisposition, RejectedAlternative, read_lesson_regression_bindings_readonly,
    read_material_decisions_readonly,
};
use crate::core::error::DecapodError;
use crate::core::evidence_query::SemanticEntityKind;
use crate::core::inquisition::coverage::{
    CoverageDenominators, CoverageInquisitionQuery, run_coverage_inquisition,
};
use crate::core::inquisition::delivery_chain::{
    BrokenLinkPin, DeliveryChainInquisitionQuery, run_delivery_chain_inquisition,
};
use crate::core::inquisition::{
    DEFAULT_INQUISITION_MAX_EDGES, DEFAULT_INQUISITION_MAX_NODES, InquisitionAbstention,
    InquisitionBlindSpot, InquisitionKind, InquisitionReceipt, SnapshotBudgetTelemetry,
    finalize_inquisition_receipt,
};
use crate::core::observability_projections::qualification::{
    DiagnosticCategory, TotalsSemantics, TypedObservationDiagnostic,
};
use crate::core::observability_projections::snapshot::{
    RemoteReadDiagnosticKind, is_cloud_backend, load_raw_governance_json_readonly,
    open_sqlite_readonly, read_task_by_id_readonly_for_backend, read_tasks_readonly_for_backend,
    resolve_data_root_readonly,
};
use crate::core::trace::redact_string;
use serde::{Deserialize, Serialize};
use serde_json::{Value as JsonValue, json};
use std::collections::BTreeSet;
use std::path::Path;
use std::time::Instant;

pub const PORTABLE_CONTEXT_BUNDLE_V2_SCHEMA_VERSION: &str = "decapod.portable-context-bundle.v2";
pub const DEFAULT_HANDOFF_OBLIGATIONS_PAGE_SIZE: usize = 128;
pub const MAX_HANDOFF_OBLIGATIONS_PAGE_SIZE: usize = 128;

/// Explicit source coverage status for a handoff observation (#2881).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HandoffCoverageStatus {
    #[default]
    Complete,
    Partial,
    Unavailable,
    Denied,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct HandoffInquisitionQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    /// Optional opaque continuation cursor returned by a previous partial handoff page (#2881).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation_cursor: Option<String>,
    /// Optional bounded page size for open obligations (default and cap: 128, #2881).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_obligations_per_page: Option<usize>,
}

/// Zero-transcript pointer to a persisted LCM summary record (never raw chat text).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct LcmSummaryHandle {
    pub summary_id: String,
    pub content_hash: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConvergedIntentSummary {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_intent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refined_intent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_state: Option<String>,
    #[serde(default)]
    pub boundaries: Vec<String>,
    #[serde(default)]
    pub constraints: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ActiveCustodySummary {
    pub task_id: String,
    pub title: String,
    pub status: String,
    pub owner: String,
    pub scope: String,
    pub lease_generation: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClaimSummaryItem {
    pub claim_id: String,
    pub statement: String,
    pub status: String,
    pub verified: bool,
    #[serde(default)]
    pub proof_refs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ObligationSummaryItem {
    pub obligation_id: String,
    pub status: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeliveryStateSummary {
    pub chain_intact: bool,
    pub verified_links: usize,
    pub broken_links: usize,
    pub missing_links: usize,
    pub total_links: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_broken_link: Option<BrokenLinkPin>,
}

/// Zero-transcript `PortableContextBundle` v2 (`decapod.portable-context-bundle.v2`, #2447, #2881).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PortableContextBundleV2 {
    pub schema_version: String,
    /// Unconditionally `false`: handoffs NEVER embed raw chat transcripts.
    pub transcript_included: bool,
    /// Unconditionally `false`: handoff bundles NEVER grant publication readiness.
    pub grants_current_readiness: bool,
    pub revision_anchor: RevisionAnchor,
    pub converged_intent: ConvergedIntentSummary,
    pub active_custody: Vec<ActiveCustodySummary>,
    pub verified_claims: Vec<ClaimSummaryItem>,
    pub unproven_claims: Vec<ClaimSummaryItem>,
    pub open_obligations: Vec<ObligationSummaryItem>,
    pub rejected_alternatives: Vec<RejectedAlternative>,
    pub unresolved_assumptions: Vec<DecisionAssumption>,
    pub epistemic_frontier: CoverageDenominators,
    pub live_delivery_state: DeliveryStateSummary,
    pub lesson_regression_closures: Vec<LessonRegressionBinding>,
    pub lcm_summary_handles: Vec<LcmSummaryHandle>,
    pub risk_and_abstention_signals: Vec<String>,
    /// Explicit source-level coverage status (`complete`, `partial`, `unavailable`, `denied`, #2881).
    #[serde(default)]
    pub coverage_status: HandoffCoverageStatus,
    /// True when scoped open obligations exceeded the bounded page size (#2881).
    #[serde(default)]
    pub has_more_obligations: bool,
    /// Opaque snapshot-bound continuation cursor when `has_more_obligations == true` (#2881).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_continuation_cursor: Option<String>,
    /// Whether the requested `task_id` is explicitly bound in the current governed plan (#2881).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_task_in_plan: Option<bool>,
    pub bundle_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HandoffInquisitionResult {
    pub bundle: PortableContextBundleV2,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct HandoffContinuationToken {
    v: u8,
    snapshot_sig: String,
    task_id: Option<String>,
    intent_id: Option<String>,
    after_obligation_id: String,
}

fn encode_continuation_cursor(token: &HandoffContinuationToken) -> Result<String, DecapodError> {
    serde_json::to_string(token)
        .map_err(|e| DecapodError::ValidationError(format!("handoff cursor encode: {e}")))
}

fn decode_continuation_cursor(raw: &str) -> Result<HandoffContinuationToken, DecapodError> {
    let token: HandoffContinuationToken = serde_json::from_str(raw).map_err(|e| {
        DecapodError::ValidationError(format!(
            "INVALID_HANDOFF_CONTINUATION: malformed continuation cursor ({e}); request a fresh scoped handoff without cursor"
        ))
    })?;
    if token.v != 1 || token.after_obligation_id.trim().is_empty() {
        return Err(DecapodError::ValidationError(
            "INVALID_HANDOFF_CONTINUATION: unsupported cursor version or empty boundary; request a fresh scoped handoff without cursor"
                .to_string(),
        ));
    }
    Ok(token)
}

fn sanitize_text(raw: &str) -> String {
    redact_secrets(&redact_string(raw))
}

fn read_lcm_summary_handles_readonly(conn: &crate::core::db::Connection) -> Vec<LcmSummaryHandle> {
    let has_table = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'summaries' LIMIT 1",
            [],
            |r| r.get::<_, i64>(0),
        )
        .ok()
        .is_some();
    if !has_table {
        return Vec::new();
    }
    let Ok(mut stmt) = conn.prepare(
        "SELECT id, COALESCE(summary_hash, ''), COALESCE(created_at, '') FROM summaries ORDER BY created_at DESC, id ASC LIMIT 32",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |row| {
        Ok(LcmSummaryHandle {
            summary_id: row.get(0)?,
            content_hash: row.get(1)?,
            created_at: row.get(2)?,
        })
    }) else {
        return Vec::new();
    };
    rows.flatten().collect()
}

fn table_exists_readonly(
    conn: &crate::core::db::Connection,
    table_name: &str,
) -> Result<bool, String> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [table_name],
        |row| row.get::<_, i64>(0),
    )
    .map(|v| v != 0)
    .map_err(|e| format!("sqlite_master_query_failed: {e}"))
}

fn compute_obligations_snapshot_sig(
    conn: &crate::core::db::Connection,
    snapshot_revision: &str,
    scope_intent: Option<&str>,
    scope_task: Option<&str>,
) -> Result<String, String> {
    let task_ref = scope_task.map(|t| format!("task:{t}"));
    let (row_count, max_updated, max_id): (i64, String, String) = if let Some(intent_id) =
        scope_intent
    {
        conn.query_row(
            "SELECT COUNT(*), COALESCE(MAX(updated_at), ''), COALESCE(MAX(id), '')
             FROM obligations
             WHERE (intent_ref = ?1 OR intent_ref IN ('shared', '*') OR (?2 IS NOT NULL AND intent_ref = ?2))
               AND status NOT IN ('met', 'closed')",
            db::params![intent_id, task_ref],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .map_err(|e| format!("sqlite_obligation_sig_failed: {e}"))?
    } else {
        conn.query_row(
            "SELECT COUNT(*), COALESCE(MAX(updated_at), ''), COALESCE(MAX(id), '')
             FROM obligations
             WHERE status NOT IN ('met', 'closed')",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .map_err(|e| format!("sqlite_obligation_sig_failed: {e}"))?
    };

    canonical_json_sha256(&json!({
        "snapshot_revision": snapshot_revision,
        "scope_intent": scope_intent,
        "scope_task": scope_task,
        "open_count": row_count,
        "max_updated": max_updated,
        "max_id": max_id,
    }))
    .map_err(|e| format!("obligation_sig_hash_failed: {e}"))
}

#[derive(Debug)]
struct ScopedObligationsPage {
    items: Vec<ObligationSummaryItem>,
    has_more: bool,
    rows_scanned: usize,
    next_cursor: Option<String>,
}

fn read_scoped_open_obligations_page(
    conn: &crate::core::db::Connection,
    snapshot_revision: &str,
    scope_intent: Option<&str>,
    scope_task: Option<&str>,
    after_obligation_id: Option<&str>,
    page_size: usize,
) -> Result<ScopedObligationsPage, String> {
    if !table_exists_readonly(conn, "obligations")? {
        return Ok(ScopedObligationsPage {
            items: Vec::new(),
            has_more: false,
            rows_scanned: 0,
            next_cursor: None,
        });
    }

    let snapshot_sig =
        compute_obligations_snapshot_sig(conn, snapshot_revision, scope_intent, scope_task)?;
    let fetch_limit = (page_size + 1) as i64;
    let task_ref = scope_task.map(|t| format!("task:{t}"));

    let raw_rows: Vec<(String, String, String)> = if let Some(intent_id) = scope_intent {
        let mut stmt = conn
            .prepare(
                "SELECT id, risk_tier, status
                 FROM obligations
                 WHERE (intent_ref = ?1 OR intent_ref IN ('shared', '*') OR (?2 IS NOT NULL AND intent_ref = ?2))
                   AND status NOT IN ('met', 'closed')
                   AND (?3 IS NULL OR id > ?3)
                 ORDER BY id ASC
                 LIMIT ?4",
            )
            .map_err(|e| format!("sqlite_obligations_prepare_failed: {e}"))?;
        let mapped = stmt
            .query_map(
                db::params![intent_id, task_ref, after_obligation_id, fetch_limit],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .map_err(|e| format!("sqlite_obligations_query_failed: {e}"))?;
        let mut out = Vec::new();
        for row in mapped {
            out.push(row.map_err(|e| format!("sqlite_obligations_row_failed: {e}"))?);
        }
        out
    } else {
        let mut stmt = conn
            .prepare(
                "SELECT id, risk_tier, status
                 FROM obligations
                 WHERE status NOT IN ('met', 'closed')
                   AND (?1 IS NULL OR id > ?1)
                 ORDER BY id ASC
                 LIMIT ?2",
            )
            .map_err(|e| format!("sqlite_obligations_prepare_failed: {e}"))?;
        let mapped = stmt
            .query_map(db::params![after_obligation_id, fetch_limit], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(|e| format!("sqlite_obligations_query_failed: {e}"))?;
        let mut out = Vec::new();
        for row in mapped {
            out.push(row.map_err(|e| format!("sqlite_obligations_row_failed: {e}"))?);
        }
        out
    };

    let rows_scanned = raw_rows.len();
    let has_more = raw_rows.len() > page_size;
    let mut items: Vec<ObligationSummaryItem> = raw_rows
        .into_iter()
        .take(page_size)
        .map(|(oid, risk_tier, status)| ObligationSummaryItem {
            detail: sanitize_text(&format!("Obligation {oid} ({risk_tier})")),
            obligation_id: oid,
            status,
        })
        .collect();

    let next_cursor = if has_more {
        items.last().and_then(|last| {
            encode_continuation_cursor(&HandoffContinuationToken {
                v: 1,
                snapshot_sig,
                task_id: scope_task.map(str::to_string),
                intent_id: scope_intent.map(str::to_string),
                after_obligation_id: last.obligation_id.clone(),
            })
            .ok()
        })
    } else {
        None
    };

    // Ensure deterministic ordering
    items.sort_by(|a, b| a.obligation_id.cmp(&b.obligation_id));

    Ok(ScopedObligationsPage {
        items,
        has_more,
        rows_scanned,
        next_cursor,
    })
}

fn populate_converged_intent_from_obj(
    converged_intent: &mut ConvergedIntentSummary,
    iid: &str,
    iobj: &JsonValue,
) {
    converged_intent.intent_id = Some(iid.to_string());
    converged_intent.original_intent = iobj
        .get("raw_intent")
        .and_then(JsonValue::as_str)
        .map(sanitize_text);
    converged_intent.refined_intent = iobj
        .get("refined_intent")
        .and_then(JsonValue::as_str)
        .map(sanitize_text);
    if let Some(bs) = iobj.get("boundaries").and_then(JsonValue::as_array) {
        converged_intent.boundaries = bs
            .iter()
            .filter_map(JsonValue::as_str)
            .map(sanitize_text)
            .collect();
    }
    if let Some(cs) = iobj.get("constraints").and_then(JsonValue::as_array) {
        converged_intent.constraints = cs
            .iter()
            .filter_map(JsonValue::as_str)
            .map(sanitize_text)
            .collect();
    }
}

pub fn run_handoff_inquisition(
    repo_root: &Path,
    query: &HandoffInquisitionQuery,
) -> Result<(InquisitionReceipt, HandoffInquisitionResult), DecapodError> {
    let started = Instant::now();
    let page_size = query
        .max_obligations_per_page
        .unwrap_or(DEFAULT_HANDOFF_OBLIGATIONS_PAGE_SIZE)
        .clamp(1, MAX_HANDOFF_OBLIGATIONS_PAGE_SIZE);

    let decoded_cursor = match query.continuation_cursor.as_deref() {
        Some(raw) if !raw.trim().is_empty() => Some(decode_continuation_cursor(raw)?),
        _ => None,
    };

    let (snapshot, graph) = project_causal_graph_readonly(
        repo_root,
        &CausalGraphQuery {
            max_nodes: DEFAULT_INQUISITION_MAX_NODES,
            max_edges: DEFAULT_INQUISITION_MAX_EDGES,
            ..Default::default()
        },
    )?;
    let (_cov_rcpt, cov_res) =
        run_coverage_inquisition(repo_root, &CoverageInquisitionQuery::default())?;
    let (_dc_rcpt, dc_res) = run_delivery_chain_inquisition(
        repo_root,
        &DeliveryChainInquisitionQuery {
            target_commit: graph.revision_anchor.commit_sha.clone(),
            task_id: query.task_id.clone(),
            environment: query.environment.clone(),
        },
    )?;

    let gov = load_raw_governance_json_readonly(repo_root);
    let data_root = resolve_data_root_readonly(repo_root);
    let is_cloud = is_cloud_backend(repo_root);

    let mut blind_spots = Vec::new();
    let mut abstentions = Vec::new();
    let mut risk_signals = BTreeSet::new();
    let mut missing_fields: Vec<TypedObservationDiagnostic> = Vec::new();
    let mut denial_reasons: Vec<TypedObservationDiagnostic> = Vec::new();
    let mut staleness_reasons: Vec<TypedObservationDiagnostic> = Vec::new();
    let mut coverage_status = HandoffCoverageStatus::Complete;
    let mut extra_rows_scanned: usize = 0;

    // 1. Resolve exact selected task custody first (zero 64-row prefix truncation, #2881)
    let mut selected_task_record: Option<
        crate::core::observability_projections::snapshot::TaskRecordView,
    > = None;
    let active_custody: Vec<ActiveCustodySummary> = if let Some(tid) = query.task_id.as_deref() {
        let lookup = read_task_by_id_readonly_for_backend(repo_root, &data_root, is_cloud, tid);
        if let Some(diag) = lookup.diagnostic {
            let is_denied = matches!(diag.kind, RemoteReadDiagnosticKind::ScopeMismatch);
            coverage_status = if is_denied {
                HandoffCoverageStatus::Denied
            } else {
                HandoffCoverageStatus::Unavailable
            };
            if is_denied {
                denial_reasons.push(TypedObservationDiagnostic {
                    code: diag.code.clone(),
                    category: DiagnosticCategory::Denied,
                    subject_ref: Some("active_custody".to_string()),
                    detail: diag.detail.clone(),
                });
            } else {
                missing_fields.push(TypedObservationDiagnostic {
                    code: diag.code.clone(),
                    category: DiagnosticCategory::BackendUnavailable,
                    subject_ref: Some("active_custody".to_string()),
                    detail: diag.detail.clone(),
                });
            }
            risk_signals.insert(format!("task_lookup_{}: {}", diag.code, diag.detail));
            abstentions.push(InquisitionAbstention {
                code: diag.code,
                subject: format!("task:{tid}"),
                reason: diag.detail,
                recommended_verification_step:
                    "Query the configured remote datastore with valid scope and credentials."
                        .to_string(),
            });
            Vec::new()
        } else if let Some(err) = lookup.query_error {
            coverage_status = HandoffCoverageStatus::Unavailable;
            missing_fields.push(TypedObservationDiagnostic {
                code: "SQLITE_TASK_LOOKUP_FAILED".to_string(),
                category: DiagnosticCategory::Missing,
                subject_ref: Some("active_custody".to_string()),
                detail: err.clone(),
            });
            risk_signals.insert(format!("sqlite_task_lookup_error: {err}"));
            blind_spots.push(InquisitionBlindSpot {
                code: "SQLITE_TASK_LOOKUP_FAILED".to_string(),
                scope: format!("task:{tid}"),
                detail: err.clone(),
            });
            abstentions.push(InquisitionAbstention {
                code: "SOURCE_QUERY_FAILED".to_string(),
                subject: format!("task:{tid}"),
                reason: err,
                recommended_verification_step:
                    "Restore read access to the local SQLite database and rerun handoff."
                        .to_string(),
            });
            Vec::new()
        } else if let Some(t) = lookup.task {
            extra_rows_scanned += 1;
            selected_task_record = Some(t.clone());
            if t.status != "done" && t.status != "archived" {
                vec![ActiveCustodySummary {
                    task_id: t.id,
                    title: sanitize_text(&t.title),
                    status: t.status,
                    owner: if !t.assigned_to.is_empty() {
                        t.assigned_to
                    } else {
                        t.owner
                    },
                    scope: sanitize_text(&t.scope),
                    lease_generation: t.lease_generation,
                }]
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        }
    } else {
        let outcome = read_tasks_readonly_for_backend(repo_root, &data_root, is_cloud, 64);
        if let Some(diag) = outcome.diagnostic {
            let is_denied = matches!(diag.kind, RemoteReadDiagnosticKind::ScopeMismatch);
            coverage_status = if is_denied {
                HandoffCoverageStatus::Denied
            } else {
                HandoffCoverageStatus::Unavailable
            };
            if is_denied {
                denial_reasons.push(TypedObservationDiagnostic {
                    code: diag.code.clone(),
                    category: DiagnosticCategory::Denied,
                    subject_ref: Some("active_custody".to_string()),
                    detail: diag.detail.clone(),
                });
            } else {
                missing_fields.push(TypedObservationDiagnostic {
                    code: diag.code.clone(),
                    category: DiagnosticCategory::BackendUnavailable,
                    subject_ref: Some("active_custody".to_string()),
                    detail: diag.detail.clone(),
                });
            }
        }
        extra_rows_scanned += outcome.tasks.len();
        outcome
            .tasks
            .into_iter()
            .filter(|t| t.status != "done" && t.status != "archived")
            .map(|t| ActiveCustodySummary {
                task_id: t.id,
                title: sanitize_text(&t.title),
                status: t.status,
                owner: if !t.assigned_to.is_empty() {
                    t.assigned_to
                } else {
                    t.owner
                },
                scope: sanitize_text(&t.scope),
                lease_generation: t.lease_generation,
            })
            .collect()
    };

    // Check plan membership for requested task_id
    let selected_task_in_plan: Option<bool> = query.task_id.as_deref().map(|tid| {
        gov.as_ref()
            .and_then(|g| g.pointer("/sections/plan/todo_ids"))
            .and_then(JsonValue::as_array)
            .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some(tid)))
    });

    // 2. Converged intent from governance.json bound to the selected task (never blindly first map key, #2881)
    let mut converged_intent = ConvergedIntentSummary {
        intent_id: None,
        original_intent: None,
        refined_intent: None,
        plan_state: gov
            .as_ref()
            .and_then(|g| g.pointer("/sections/plan/state"))
            .and_then(JsonValue::as_str)
            .map(str::to_string),
        boundaries: Vec::new(),
        constraints: Vec::new(),
    };
    let mut intent_binding_ambiguous = false;
    if let Some(gov_val) = &gov
        && let Some(intents_map) = gov_val.get("intents").and_then(JsonValue::as_object)
    {
        let traj_task_id = gov_val
            .pointer("/sections/trajectory/task_id")
            .and_then(JsonValue::as_str)
            .map(str::trim);
        let traj_intent_id = gov_val
            .pointer("/sections/trajectory/intent_id")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let chosen_intent_id: Option<String> = if let Some(tid) = query.task_id.as_deref() {
            let task_anchor = selected_task_record
                .as_ref()
                .map(|t| t.intent_anchor.trim())
                .filter(|s| !s.is_empty());
            if let Some(anchor) = task_anchor {
                if intents_map.contains_key(anchor) {
                    Some(anchor.to_string())
                } else {
                    // Task declares an intent_anchor that is not in governance.json#/intents
                    intent_binding_ambiguous = true;
                    abstentions.push(InquisitionAbstention {
                        code: "MISSING_INTENT_BINDING".to_string(),
                        subject: format!("task:{tid}"),
                        reason: format!(
                            "Selected task '{tid}' references intent_anchor '{anchor}' which is absent from governance.json#/intents."
                        ),
                        recommended_verification_step:
                            "Bind the task's intent_anchor to an accepted intent in .decapod/governance.json."
                                .to_string(),
                    });
                    None
                }
            } else if traj_task_id == Some(tid)
                && let Some(ti) = traj_intent_id
                && intents_map.contains_key(ti)
            {
                Some(ti.to_string())
            } else if intents_map.len() == 1 {
                intents_map.keys().next().cloned()
            } else if intents_map.len() > 1 {
                intent_binding_ambiguous = true;
                abstentions.push(InquisitionAbstention {
                    code: "AMBIGUOUS_INTENT_BINDING".to_string(),
                    subject: format!("task:{tid}"),
                    reason: format!(
                        "Multiple intents ({}) exist in governance.json and task '{tid}' has no unambiguous intent_anchor binding.",
                        intents_map.len()
                    ),
                    recommended_verification_step:
                        "Set an explicit intent_anchor on the task or bind trajectory.intent_id for this task."
                            .to_string(),
                });
                None
            } else {
                None
            }
        } else if intents_map.len() == 1 {
            intents_map.keys().next().cloned()
        } else if let Some(ti) = traj_intent_id
            && intents_map.contains_key(ti)
        {
            Some(ti.to_string())
        } else if intents_map.len() > 1 {
            intent_binding_ambiguous = true;
            abstentions.push(InquisitionAbstention {
                code: "AMBIGUOUS_INTENT_BINDING".to_string(),
                subject: "handoff_intent".to_string(),
                reason: format!(
                    "Multiple intents ({}) exist in governance.json with no unique binding; refusing to choose by map enumeration order.",
                    intents_map.len()
                ),
                recommended_verification_step:
                    "Specify task_id or bind trajectory.intent_id to disambiguate the active intent."
                        .to_string(),
            });
            None
        } else {
            None
        };

        if let Some(iid) = chosen_intent_id
            && let Some(iobj) = intents_map.get(&iid)
        {
            populate_converged_intent_from_obj(&mut converged_intent, &iid, iobj);
        }
    }

    // 3. Verified vs unproven claims from graph
    let mut verified_claims = Vec::new();
    let mut unproven_claims = Vec::new();
    for node in &graph.nodes {
        if node.entity_kind == SemanticEntityKind::HealthClaim {
            let proof_refs: Vec<String> = node
                .attributes
                .get("proof_refs")
                .and_then(JsonValue::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(JsonValue::as_str)
                        .map(sanitize_text)
                        .collect()
                })
                .unwrap_or_default();
            let verified = matches!(
                node.status.to_ascii_lowercase().as_str(),
                "supported" | "verified" | "met" | "passed"
            ) && !proof_refs.is_empty();
            let item = ClaimSummaryItem {
                claim_id: node.entity_id.clone(),
                statement: sanitize_text(&node.title),
                status: node.status.clone(),
                verified,
                proof_refs,
            };
            if verified {
                verified_claims.push(item);
            } else {
                unproven_claims.push(item);
            }
        }
    }

    // 4. Scoped, keyset-paginated open obligations directly from read-only SQLite (#2881)
    let snapshot_revision = crate::core::causal_graph::compute_snapshot_revision(&snapshot);
    let mut open_obligations: Vec<ObligationSummaryItem> = Vec::new();
    let mut has_more_obligations = false;
    let mut next_continuation_cursor: Option<String> = None;

    if is_cloud {
        if decoded_cursor.is_some() {
            return Err(DecapodError::ValidationError(
                "STALE_HANDOFF_CONTINUATION: continuation cursor cannot be resumed against an unavailable cloud readback route; re-establish scoped handoff when remote readback is available"
                    .to_string(),
            ));
        }
        if coverage_status == HandoffCoverageStatus::Complete {
            coverage_status = HandoffCoverageStatus::Unavailable;
        }
        missing_fields.push(TypedObservationDiagnostic {
            code: "CLOUD_LOCAL_SQLITE_OMITTED".to_string(),
            category: DiagnosticCategory::BackendUnavailable,
            subject_ref: Some("open_obligations".to_string()),
            detail: "Remote backend omits local SQLite obligations without fallback.".to_string(),
        });
    } else {
        match open_sqlite_readonly(&data_root) {
            Ok(Some(conn)) => {
                // Validate continuation cursor against current snapshot and scope BEFORE reading
                let after_id = if let Some(ref cur) = decoded_cursor {
                    if cur.task_id != query.task_id || cur.intent_id != converged_intent.intent_id {
                        return Err(DecapodError::ValidationError(
                            "STALE_HANDOFF_CONTINUATION: continuation cursor scope (task_id/intent_id) does not match current handoff scope; request a fresh scoped handoff without cursor"
                                .to_string(),
                        ));
                    }
                    if coverage_status == HandoffCoverageStatus::Denied {
                        return Err(DecapodError::ValidationError(
                            "STALE_HANDOFF_CONTINUATION: access to handoff scope was denied; cannot resume continuation cursor"
                                .to_string(),
                        ));
                    }
                    let current_sig = compute_obligations_snapshot_sig(
                        &conn,
                        &snapshot_revision,
                        converged_intent.intent_id.as_deref(),
                        query.task_id.as_deref(),
                    )
                    .map_err(|e| {
                        DecapodError::ValidationError(format!(
                            "STALE_HANDOFF_CONTINUATION: failed to verify continuation snapshot ({e})"
                        ))
                    })?;
                    if cur.snapshot_sig != current_sig {
                        return Err(DecapodError::ValidationError(
                            "STALE_HANDOFF_CONTINUATION: underlying obligations or snapshot changed after previous page; request a fresh scoped handoff without cursor"
                                .to_string(),
                        ));
                    }
                    Some(cur.after_obligation_id.as_str())
                } else {
                    None
                };

                if !intent_binding_ambiguous {
                    match read_scoped_open_obligations_page(
                        &conn,
                        &snapshot_revision,
                        converged_intent.intent_id.as_deref(),
                        query.task_id.as_deref(),
                        after_id,
                        page_size,
                    ) {
                        Ok(page) => {
                            extra_rows_scanned += page.rows_scanned;
                            open_obligations = page.items;
                            has_more_obligations = page.has_more;
                            next_continuation_cursor = page.next_cursor;
                            if has_more_obligations
                                && coverage_status == HandoffCoverageStatus::Complete
                            {
                                coverage_status = HandoffCoverageStatus::Partial;
                                risk_signals.insert(format!(
                                    "open_obligations_paginated: page_size={page_size} has_more=true; resume with continuation_cursor"
                                ));
                            }
                        }
                        Err(err) => {
                            coverage_status = HandoffCoverageStatus::Unavailable;
                            missing_fields.push(TypedObservationDiagnostic {
                                code: "SQLITE_OBLIGATIONS_QUERY_FAILED".to_string(),
                                category: DiagnosticCategory::Missing,
                                subject_ref: Some("open_obligations".to_string()),
                                detail: err.clone(),
                            });
                            risk_signals.insert(format!("sqlite_obligations_error: {err}"));
                            blind_spots.push(InquisitionBlindSpot {
                                code: "SQLITE_OBLIGATIONS_QUERY_FAILED".to_string(),
                                scope: "handoff_obligations".to_string(),
                                detail: err.clone(),
                            });
                            abstentions.push(InquisitionAbstention {
                                code: "SOURCE_QUERY_FAILED".to_string(),
                                subject: "handoff_obligations".to_string(),
                                reason: err,
                                recommended_verification_step:
                                    "Verify the local SQLite obligations table is readable and rerun handoff."
                                        .to_string(),
                            });
                        }
                    }
                } else {
                    // Ambiguous intent binding: preserve shared obligations only, never attach opposing-intent obligations
                    if let Ok(exists) = table_exists_readonly(&conn, "obligations")
                        && exists
                        && let Ok(mut stmt) = conn.prepare(
                            "SELECT id, risk_tier, status FROM obligations WHERE intent_ref IN ('shared', '*') AND status NOT IN ('met', 'closed') ORDER BY id ASC LIMIT ?1",
                        )
                        && let Ok(rows) = stmt.query_map([(page_size + 1) as i64], |row| {
                            Ok((
                                row.get::<_, String>(0)?,
                                row.get::<_, String>(1)?,
                                row.get::<_, String>(2)?,
                            ))
                        })
                    {
                        let collected: Vec<_> = rows.flatten().collect();
                        has_more_obligations = collected.len() > page_size;
                        open_obligations = collected
                            .into_iter()
                            .take(page_size)
                            .map(|(oid, risk_tier, status)| ObligationSummaryItem {
                                detail: sanitize_text(&format!("Obligation {oid} ({risk_tier})")),
                                obligation_id: oid,
                                status,
                            })
                            .collect();
                    }
                    if coverage_status == HandoffCoverageStatus::Complete {
                        coverage_status = HandoffCoverageStatus::Partial;
                    }
                }
            }
            Ok(None) => {
                if decoded_cursor.is_some() {
                    return Err(DecapodError::ValidationError(
                        "STALE_HANDOFF_CONTINUATION: local SQLite store is absent; cannot resume continuation cursor"
                            .to_string(),
                    ));
                }
            }
            Err(err) => {
                if decoded_cursor.is_some() {
                    return Err(DecapodError::ValidationError(format!(
                        "STALE_HANDOFF_CONTINUATION: local SQLite store unavailable ({err}); cannot resume continuation cursor"
                    )));
                }
                coverage_status = HandoffCoverageStatus::Unavailable;
                missing_fields.push(TypedObservationDiagnostic {
                    code: "SQLITE_READONLY_OPEN_FAILED".to_string(),
                    category: DiagnosticCategory::Missing,
                    subject_ref: Some("open_obligations".to_string()),
                    detail: err.to_string(),
                });
                risk_signals.insert(format!("sqlite_open_error: {err}"));
                blind_spots.push(InquisitionBlindSpot {
                    code: "SQLITE_READONLY_OPEN_FAILED".to_string(),
                    scope: "handoff_sqlite_state".to_string(),
                    detail: err.to_string(),
                });
                abstentions.push(InquisitionAbstention {
                    code: "SOURCE_UNAVAILABLE".to_string(),
                    subject: "handoff_sqlite_state".to_string(),
                    reason: err.to_string(),
                    recommended_verification_step:
                        "Restore read access to .decapod/data/decapod.db and rerun handoff."
                            .to_string(),
                });
            }
        }
    }

    // 5. Structured ADR rejected alternatives, unresolved assumptions, lesson->regression closures, LCM summary handles
    let mut rejected_alternatives: Vec<RejectedAlternative> = Vec::new();
    let mut unresolved_assumptions: Vec<DecisionAssumption> = Vec::new();
    let mut lesson_regression_closures: Vec<LessonRegressionBinding> = Vec::new();
    let mut lcm_summary_handles: Vec<LcmSummaryHandle> = Vec::new();

    if let Some(gov_val) = &gov {
        if let Some(assumptions) = gov_val
            .pointer("/sections/trajectory/unresolved_assumptions")
            .and_then(JsonValue::as_array)
        {
            for a in assumptions {
                if let Some(s) = a.as_str() {
                    unresolved_assumptions.push(DecisionAssumption {
                        statement: sanitize_text(s),
                        provenance_class: DecisionProvenanceClass::Unknown,
                        verified: false,
                        falsifier: "Unverified trajectory assumption".to_string(),
                    });
                }
            }
        }
        if let Some(risks) = gov_val
            .pointer("/sections/trajectory/shortcut_risk_signals")
            .and_then(JsonValue::as_array)
        {
            for r in risks.iter().filter_map(JsonValue::as_str) {
                risk_signals.insert(sanitize_text(r));
            }
        }
    }

    if !is_cloud && let Ok(Some(conn)) = open_sqlite_readonly(&data_root) {
        let decisions = read_material_decisions_readonly(&conn, query.session_id.as_deref());
        for d in decisions {
            if matches!(
                d.effective_disposition,
                MaterialDecisionDisposition::Superseded | MaterialDecisionDisposition::Abandoned
            ) {
                continue;
            }
            for ra in &d.account.rejected_alternatives {
                rejected_alternatives.push(RejectedAlternative {
                    option: sanitize_text(&ra.option),
                    reason_rejected: sanitize_text(&ra.reason_rejected),
                    falsifier: ra.falsifier.as_deref().map(sanitize_text),
                    revisit_trigger: ra.revisit_trigger.as_deref().map(sanitize_text),
                });
            }
            for a in &d.account.assumptions {
                if !a.verified {
                    unresolved_assumptions.push(DecisionAssumption {
                        statement: sanitize_text(&a.statement),
                        provenance_class: a.provenance_class,
                        verified: false,
                        falsifier: sanitize_text(&a.falsifier),
                    });
                }
            }
        }
        lesson_regression_closures = read_lesson_regression_bindings_readonly(&conn);
        lcm_summary_handles = read_lcm_summary_handles_readonly(&conn);
    }

    if !graph.revision_anchor.is_anchored() {
        risk_signals.insert("unanchored_sha: repository HEAD commit SHA unavailable".to_string());
        blind_spots.push(InquisitionBlindSpot {
            code: "UNANCHORED_SHA".to_string(),
            scope: "handoff_anchor".to_string(),
            detail: "Handoff bundle lacks a verified commit SHA anchor.".to_string(),
        });
    }
    if let Some(pin) = &dc_res.first_broken_link {
        risk_signals.insert(format!(
            "delivery_chain_broken_at:link_{}:{} ({:?})",
            pin.link_index,
            pin.link_kind.as_str(),
            pin.status
        ));
    }
    if cov_res.denominators.unobserved > 0 {
        risk_signals.insert(format!(
            "epistemic_blind_spots:unobserved={}",
            cov_res.denominators.unobserved
        ));
    }
    if is_cloud {
        risk_signals.insert(
            "cloud_backend: local SQLite tasks/decisions/LCM handles omitted (zero silent fallback)"
                .to_string(),
        );
        abstentions.push(InquisitionAbstention {
            code: "CLOUD_LOCAL_SQLITE_OMITTED".to_string(),
            subject: "handoff_sqlite_state".to_string(),
            reason: "Hosted remote backend forbids falling back to local SQLite.".to_string(),
            recommended_verification_step:
                "Query remote task/decision custody via authenticated remote transport.".to_string(),
        });
    }

    if !snapshot.consistency.consistent {
        for reason in &snapshot.consistency.inconsistent_reasons {
            staleness_reasons.push(TypedObservationDiagnostic {
                code: "SNAPSHOT_INCONSISTENT".to_string(),
                category: DiagnosticCategory::Stale,
                subject_ref: Some(snapshot.snapshot_id.clone()),
                detail: reason.clone(),
            });
        }
    }

    let live_delivery_state = DeliveryStateSummary {
        chain_intact: dc_res.chain_intact,
        verified_links: dc_res.verified_links,
        broken_links: dc_res.broken_links,
        missing_links: dc_res.missing_links,
        total_links: dc_res.total_links,
        first_broken_link: dc_res.first_broken_link,
    };

    let risk_and_abstention_signals: Vec<String> = risk_signals.into_iter().collect();
    let mut bundle = PortableContextBundleV2 {
        schema_version: PORTABLE_CONTEXT_BUNDLE_V2_SCHEMA_VERSION.to_string(),
        transcript_included: false,
        grants_current_readiness: false,
        revision_anchor: graph.revision_anchor.clone(),
        converged_intent,
        active_custody,
        verified_claims,
        unproven_claims,
        open_obligations,
        rejected_alternatives,
        unresolved_assumptions,
        epistemic_frontier: cov_res.denominators,
        live_delivery_state,
        lesson_regression_closures,
        lcm_summary_handles,
        risk_and_abstention_signals,
        coverage_status,
        has_more_obligations,
        next_continuation_cursor,
        selected_task_in_plan,
        bundle_hash: String::new(),
    };
    bundle.bundle_hash = canonical_json_sha256(&json!({
        "schema_version": bundle.schema_version,
        "transcript_included": bundle.transcript_included,
        "grants_current_readiness": bundle.grants_current_readiness,
        "revision_anchor": bundle.revision_anchor,
        "converged_intent": bundle.converged_intent,
        "active_custody": bundle.active_custody,
        "verified_claims": bundle.verified_claims,
        "unproven_claims": bundle.unproven_claims,
        "open_obligations": bundle.open_obligations,
        "rejected_alternatives": bundle.rejected_alternatives,
        "unresolved_assumptions": bundle.unresolved_assumptions,
        "epistemic_frontier": bundle.epistemic_frontier,
        "live_delivery_state": bundle.live_delivery_state,
        "lesson_regression_closures": bundle.lesson_regression_closures,
        "lcm_summary_handles": bundle.lcm_summary_handles,
        "risk_and_abstention_signals": bundle.risk_and_abstention_signals,
        "coverage_status": bundle.coverage_status,
        "has_more_obligations": bundle.has_more_obligations,
        "next_continuation_cursor": bundle.next_continuation_cursor,
        "selected_task_in_plan": bundle.selected_task_in_plan,
    }))?;

    let result = HandoffInquisitionResult { bundle };
    let bytes_read = serde_json::to_vec(&result).map(|v| v.len()).unwrap_or(0);
    let telemetry = SnapshotBudgetTelemetry::build(
        started,
        graph.nodes.len(),
        graph.edges.len(),
        graph.nodes.len()
            + extra_rows_scanned
            + result.bundle.active_custody.len()
            + result.bundle.rejected_alternatives.len(),
        bytes_read,
        DEFAULT_INQUISITION_MAX_NODES,
        DEFAULT_INQUISITION_MAX_EDGES,
        snapshot.sqlite_revision.query_only_enforced,
    );

    let source_partial = has_more_obligations
        || graph.truncated_nodes
        || graph.truncated_edges
        || coverage_status != HandoffCoverageStatus::Complete;
    let total_opt = if matches!(
        coverage_status,
        HandoffCoverageStatus::Unavailable | HandoffCoverageStatus::Denied
    ) {
        None
    } else {
        Some(1)
    };

    let mut receipt = finalize_inquisition_receipt(
        InquisitionKind::Handoff,
        query,
        &result,
        &snapshot,
        graph.revision_anchor,
        1,
        total_opt,
        source_partial,
        telemetry,
        blind_spots,
        abstentions,
    )?;

    // Propagate source-level coverage distinctions (complete / partial / unavailable / denied)
    // even when aggregate graph budgets remain below their caps (#2881).
    receipt.coverage.has_more = has_more_obligations || receipt.coverage.has_more;
    receipt.coverage.partial_response = source_partial || receipt.coverage.partial_response;
    receipt.coverage.missing_fields = missing_fields;
    receipt.coverage.denial_reasons = denial_reasons;
    receipt.coverage.staleness_reasons = staleness_reasons;
    receipt.coverage.totals_semantics = match coverage_status {
        HandoffCoverageStatus::Complete if !receipt.coverage.partial_response => {
            TotalsSemantics::Exact
        }
        HandoffCoverageStatus::Partial => TotalsSemantics::Capped,
        HandoffCoverageStatus::Unavailable | HandoffCoverageStatus::Denied => {
            TotalsSemantics::Unknown
        }
        HandoffCoverageStatus::Complete => TotalsSemantics::Capped,
    };

    Ok((receipt, result))
}
