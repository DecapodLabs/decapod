//! `inquisition.handoff`: Zero-transcript `PortableContextBundleV2` composition
//! carrying converged intent, exact commit/branch/tag anchor, active custody,
//! verified claims, open obligations, structured ADR rejected alternatives,
//! unresolved assumptions, epistemic frontier denominators, live delivery chain
//! state (`first_broken_link`), `lesson -> regression_task` loop closures, LCM
//! summary handles, bounded continuation pagination, explicit 4-state source
//! coverage (`complete`/`partial`/`unavailable`/`denied`), and risk/abstention
//! signals without chat transcript bloat (`DecapodLabs/decapod#2447`, `#2881`).

use crate::core::causal_graph::{
    CausalGraphQuery, CoherentCausalGraphInputs, RevisionAnchor, ScopedObligationRecord,
    build_causal_graph_from_coherent_inputs, finalize_causal_graph,
};
use crate::core::cloud_observation::canonical_json_sha256;
use crate::core::db_maintenance::redact_secrets;
use crate::core::decide_compat::{
    DecisionAssumption, DecisionProvenanceClass, LessonRegressionBinding,
    MaterialDecisionDisposition, RejectedAlternative, read_lesson_regression_bindings_readonly,
    read_material_decisions_readonly,
};
use crate::core::error::DecapodError;
use crate::core::evidence_query::SemanticEntityKind;
use crate::core::inquisition::coverage::{
    CoverageDenominators, CoverageInquisitionQuery, evaluate_coverage_on_graph,
};
use crate::core::inquisition::delivery_chain::{
    BrokenLinkPin, DeliveryChainInquisitionQuery, evaluate_delivery_chain_on_graph,
};
use crate::core::inquisition::{
    DEFAULT_INQUISITION_MAX_EDGES, DEFAULT_INQUISITION_MAX_NODES, InquisitionAbstention,
    InquisitionBlindSpot, InquisitionKind, InquisitionReceipt, SnapshotBudgetTelemetry,
    finalize_inquisition_receipt_with_coverage,
};
use crate::core::observability_projections::qualification::{
    BoundedCoverage, DiagnosticCategory, TotalsSemantics, TypedObservationDiagnostic,
};
use crate::core::observability_projections::snapshot::{
    GovernanceReadError, RemoteReadDiagnosticKind, RemoteTaskReadAdapter, SqliteOpenError,
    TaskRecordView, capture_observation_bounded_with, compute_repo_id,
    load_raw_governance_json_readonly_typed, open_sqlite_readonly_typed, read_task_by_id_on_conn,
    read_task_by_id_readonly_with_remote_adapter, read_tasks_on_conn,
    read_tasks_readonly_with_remote_adapter, task_record_view_from_frontier_task,
};
use crate::core::state_backend::StateBackendKind;
use crate::core::trace::redact_string;
use serde::{Deserialize, Serialize};
use serde_json::{Value as JsonValue, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::time::Instant;

pub const PORTABLE_CONTEXT_BUNDLE_V2_SCHEMA_VERSION: &str = "decapod.portable-context-bundle.v2";
pub const DEFAULT_HANDOFF_OBLIGATIONS_PER_PAGE: usize = 128;
pub const MAX_HANDOFF_OBLIGATIONS_PER_PAGE: usize = 128;
const HANDOFF_CURSOR_PREFIX: &str = "hc1.";
const MAX_HANDOFF_CURSOR_BYTES: usize = 4096;
const MAX_SHARED_OBLIGATION_ROOTS: usize = 256;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct HandoffInquisitionQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation_cursor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_obligations_per_page: Option<usize>,
}

/// Explicit 4-way coverage classification shared consistently across
/// `PortableContextBundleV2` and `InquisitionReceipt.coverage` (#2881).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HandoffCoverageStatus {
    Complete,
    Partial,
    Unavailable,
    Denied,
}

/// Bounded keyset pagination metadata for `open_obligations` (#2881).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HandoffPaginationSummary {
    pub page_size: usize,
    pub page_index: usize,
    pub returned: usize,
    pub is_continuation_page: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_obligation_id: Option<String>,
    pub has_more: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    /// True ONLY when this response starts from the beginning (page 1), has no
    /// remaining rows, and observed every required source completely.
    pub complete_from_zero: bool,
}

/// Per-source coverage summary embedded in `PortableContextBundleV2` (#2881).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HandoffSourceCoverage {
    pub status: HandoffCoverageStatus,
    pub backend: String,
    pub task_source: HandoffCoverageStatus,
    pub obligation_source: HandoffCoverageStatus,
    pub governance_source: HandoffCoverageStatus,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<TypedObservationDiagnostic>,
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
    pub obligations_pagination: HandoffPaginationSummary,
    pub coverage: HandoffSourceCoverage,
    pub rejected_alternatives: Vec<RejectedAlternative>,
    pub unresolved_assumptions: Vec<DecisionAssumption>,
    pub epistemic_frontier: CoverageDenominators,
    pub live_delivery_state: DeliveryStateSummary,
    pub lesson_regression_closures: Vec<LessonRegressionBinding>,
    pub lcm_summary_handles: Vec<LcmSummaryHandle>,
    pub risk_and_abstention_signals: Vec<String>,
    pub bundle_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HandoffInquisitionResult {
    pub bundle: PortableContextBundleV2,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct HandoffCursorToken {
    v: u8,
    repo_id: String,
    backend: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    intent_id: Option<String>,
    after_obligation_id: String,
    page_index: usize,
    prior_delivered: usize,
    state_fingerprint: String,
    mac: String,
}

fn cursor_mac(token: &HandoffCursorToken) -> Result<String, DecapodError> {
    canonical_json_sha256(&json!({
        "domain": "decapod.handoff-cursor.v1",
        "v": token.v,
        "repo_id": token.repo_id,
        "backend": token.backend,
        "task_id": token.task_id,
        "intent_id": token.intent_id,
        "after_obligation_id": token.after_obligation_id,
        "page_index": token.page_index,
        "prior_delivered": token.prior_delivered,
        "state_fingerprint": token.state_fingerprint,
    }))
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn decode_hex(raw: &str) -> Result<Vec<u8>, DecapodError> {
    if !raw.len().is_multiple_of(2) {
        return Err(DecapodError::ValidationError(
            "INVALID_CONTINUATION_CURSOR: odd-length hex payload".to_string(),
        ));
    }
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for chunk in bytes.as_chunks::<2>().0 {
        let hi = (chunk[0] as char).to_digit(16);
        let lo = (chunk[1] as char).to_digit(16);
        match (hi, lo) {
            (Some(h), Some(l)) => out.push(((h << 4) | l) as u8),
            _ => {
                return Err(DecapodError::ValidationError(
                    "INVALID_CONTINUATION_CURSOR: non-hex payload".to_string(),
                ));
            }
        }
    }
    Ok(out)
}

fn encode_handoff_cursor(mut token: HandoffCursorToken) -> Result<String, DecapodError> {
    token.mac = cursor_mac(&token)?;
    let raw = serde_json::to_vec(&token)
        .map_err(|e| DecapodError::ValidationError(format!("handoff cursor encode failed: {e}")))?;
    Ok(format!("{HANDOFF_CURSOR_PREFIX}{}", encode_hex(&raw)))
}

fn decode_handoff_cursor(raw: &str) -> Result<HandoffCursorToken, DecapodError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_HANDOFF_CURSOR_BYTES {
        return Err(DecapodError::ValidationError(
            "INVALID_CONTINUATION_CURSOR: cursor is empty or exceeds bound".to_string(),
        ));
    }
    let Some(hex_body) = trimmed.strip_prefix(HANDOFF_CURSOR_PREFIX) else {
        return Err(DecapodError::ValidationError(
            "INVALID_CONTINUATION_CURSOR: unrecognized cursor version prefix".to_string(),
        ));
    };
    let bytes = decode_hex(hex_body)?;
    let token: HandoffCursorToken = serde_json::from_slice(&bytes).map_err(|_| {
        DecapodError::ValidationError("INVALID_CONTINUATION_CURSOR: malformed payload".to_string())
    })?;
    if token.v != 1
        || token.page_index < 2
        || token.after_obligation_id.trim().is_empty()
        || token.repo_id.trim().is_empty()
        || token.state_fingerprint.trim().is_empty()
    {
        return Err(DecapodError::ValidationError(
            "INVALID_CONTINUATION_CURSOR: missing required cursor anchor fields".to_string(),
        ));
    }
    let expected = cursor_mac(&token)?;
    if token.mac != expected {
        return Err(DecapodError::ValidationError(
            "INVALID_CONTINUATION_CURSOR: cursor integrity check failed".to_string(),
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

struct ScopedObligationsPage {
    rows: Vec<ScopedObligationRecord>,
    shared_edges: Vec<(String, String)>,
    has_more: bool,
    rows_scanned: usize,
}

fn table_exists_checked(conn: &crate::core::db::Connection, table: &str) -> Result<bool, String> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [table],
        |row| row.get::<_, bool>(0),
    )
    .map_err(|e| format!("sqlite_master table check for '{table}' failed: {e}"))
}

fn index_exists_checked(conn: &crate::core::db::Connection, index: &str) -> Result<bool, String> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'index' AND name = ?1)",
        [index],
        |row| row.get::<_, bool>(0),
    )
    .map_err(|e| format!("sqlite_master index check for '{index}' failed: {e}"))
}

fn decode_obligation_row(
    row: &crate::core::db::Row<'_>,
) -> crate::core::db::Result<ScopedObligationRecord> {
    Ok(ScopedObligationRecord {
        id: row.get(0)?,
        intent_ref: row.get(1)?,
        risk_tier: row.get(2)?,
        status: row.get(3)?,
        updated_at: row.get(4)?,
    })
}

/// Strictly read-only, bounded keyset-paginated obligation selection using
/// `obligation_intent_ref_v1` (when present, zero DDL/writes) plus bounded
/// shared dependency expansion via `obligation_edges` (#2881).
fn query_scoped_obligations_page_on_conn(
    conn: &crate::core::db::Connection,
    intent_id: Option<&str>,
    after_id: Option<&str>,
    page_size: usize,
) -> Result<ScopedObligationsPage, String> {
    if !table_exists_checked(conn, "obligations")? {
        return Ok(ScopedObligationsPage {
            rows: Vec::new(),
            shared_edges: Vec::new(),
            has_more: false,
            rows_scanned: 0,
        });
    }

    let fetch_limit = (page_size + 1) as i64;
    let mut rows_scanned = 0usize;
    let mut merged: BTreeMap<String, ScopedObligationRecord> = BTreeMap::new();
    let mut shared_edges: Vec<(String, String)> = Vec::new();
    let mut roots_truncated = false;

    if let Some(iid) = intent_id {
        let has_index = index_exists_checked(conn, "obligation_intent_ref_v1")?;
        let indexed_clause = if has_index {
            "INDEXED BY obligation_intent_ref_v1 "
        } else {
            ""
        };
        if let Some(after) = after_id {
            let sql = format!(
                "SELECT id, intent_ref, risk_tier, status, updated_at \
                 FROM obligations {indexed_clause}\
                 WHERE intent_ref = ?1 AND status NOT IN ('met', 'closed') AND id > ?2 \
                 ORDER BY id ASC LIMIT ?3"
            );
            let mut stmt = conn
                .prepare(&sql)
                .map_err(|e| format!("scoped obligations page prepare failed: {e}"))?;
            let iter = stmt
                .query_map(
                    crate::core::db::params![iid, after, fetch_limit],
                    decode_obligation_row,
                )
                .map_err(|e| format!("scoped obligations page query failed: {e}"))?;
            for item in iter {
                let rec = item.map_err(|e| format!("scoped obligations row decode failed: {e}"))?;
                rows_scanned += 1;
                merged.insert(rec.id.clone(), rec);
            }
        } else {
            let sql = format!(
                "SELECT id, intent_ref, risk_tier, status, updated_at \
                 FROM obligations {indexed_clause}\
                 WHERE intent_ref = ?1 AND status NOT IN ('met', 'closed') \
                 ORDER BY id ASC LIMIT ?2"
            );
            let mut stmt = conn
                .prepare(&sql)
                .map_err(|e| format!("scoped obligations prepare failed: {e}"))?;
            let iter = stmt
                .query_map(
                    crate::core::db::params![iid, fetch_limit],
                    decode_obligation_row,
                )
                .map_err(|e| format!("scoped obligations query failed: {e}"))?;
            for item in iter {
                let rec = item.map_err(|e| format!("scoped obligations row decode failed: {e}"))?;
                rows_scanned += 1;
                merged.insert(rec.id.clone(), rec);
            }
        }

        // Permissible shared requirements linked via `obligation_edges` (only queried
        // when the table exists and contains at least one row; O(1) skip otherwise).
        if table_exists_checked(conn, "obligation_edges")? {
            let has_any_edge: bool = conn
                .query_row("SELECT EXISTS(SELECT 1 FROM obligation_edges)", [], |row| {
                    row.get(0)
                })
                .map_err(|e| format!("obligation_edges probe failed: {e}"))?;
            if has_any_edge {
                let root_limit = (MAX_SHARED_OBLIGATION_ROOTS + 1) as i64;
                let root_sql = format!(
                    "SELECT id FROM obligations {indexed_clause}\
                     WHERE intent_ref = ?1 ORDER BY id ASC LIMIT ?2"
                );
                let mut rstmt = conn
                    .prepare(&root_sql)
                    .map_err(|e| format!("shared obligation roots prepare failed: {e}"))?;
                let riter = rstmt
                    .query_map(crate::core::db::params![iid, root_limit], |row| {
                        row.get::<_, String>(0)
                    })
                    .map_err(|e| format!("shared obligation roots query failed: {e}"))?;
                let mut direct_roots = Vec::new();
                for r in riter {
                    direct_roots
                        .push(r.map_err(|e| format!("shared obligation root decode failed: {e}"))?);
                }
                rows_scanned += direct_roots.len();
                if direct_roots.len() > MAX_SHARED_OBLIGATION_ROOTS {
                    direct_roots.truncate(MAX_SHARED_OBLIGATION_ROOTS);
                    roots_truncated = true;
                }

                // Bounded BFS (depth <= 4) over `obligation_edges` from direct roots.
                let mut visited_nodes: BTreeSet<String> = direct_roots.iter().cloned().collect();
                let mut frontier: Vec<String> = direct_roots;
                let mut shared_candidate_ids: BTreeSet<String> = BTreeSet::new();
                let mut edge_stmt = conn
                    .prepare(
                        "SELECT to_id FROM obligation_edges WHERE from_id = ?1 ORDER BY to_id ASC LIMIT 64",
                    )
                    .map_err(|e| format!("obligation_edges lookup prepare failed: {e}"))?;
                for _depth in 0..4 {
                    if frontier.is_empty()
                        || shared_candidate_ids.len() >= MAX_SHARED_OBLIGATION_ROOTS
                    {
                        break;
                    }
                    let mut next_frontier = Vec::new();
                    for from_id in frontier {
                        let eiter = edge_stmt
                            .query_map([from_id.as_str()], |row| row.get::<_, String>(0))
                            .map_err(|e| format!("obligation_edges lookup failed: {e}"))?;
                        for to_res in eiter {
                            let to_id = to_res
                                .map_err(|e| format!("obligation_edges row decode failed: {e}"))?;
                            rows_scanned += 1;
                            shared_edges.push((from_id.clone(), to_id.clone()));
                            if visited_nodes.insert(to_id.clone()) {
                                shared_candidate_ids.insert(to_id.clone());
                                next_frontier.push(to_id);
                                if shared_candidate_ids.len() >= MAX_SHARED_OBLIGATION_ROOTS {
                                    break;
                                }
                            }
                        }
                    }
                    frontier = next_frontier;
                }

                if !shared_candidate_ids.is_empty() {
                    let mut get_stmt = conn
                        .prepare(
                            "SELECT id, intent_ref, risk_tier, status, updated_at \
                             FROM obligations WHERE id = ?1 LIMIT 1",
                        )
                        .map_err(|e| format!("shared obligation fetch prepare failed: {e}"))?;
                    for cid in shared_candidate_ids {
                        if let Some(after) = after_id
                            && cid.as_str() <= after
                        {
                            continue;
                        }
                        let mut iter = get_stmt
                            .query_map([cid.as_str()], decode_obligation_row)
                            .map_err(|e| format!("shared obligation fetch failed: {e}"))?;
                        if let Some(res) = iter.next() {
                            let rec = res
                                .map_err(|e| format!("shared obligation row decode failed: {e}"))?;
                            rows_scanned += 1;
                            if rec.status != "met" && rec.status != "closed" {
                                merged.insert(rec.id.clone(), rec);
                            }
                        }
                    }
                }
            }
        }
    } else if let Some(after) = after_id {
        let mut stmt = conn
            .prepare(
                "SELECT id, intent_ref, risk_tier, status, updated_at \
                 FROM obligations \
                 WHERE status NOT IN ('met', 'closed') AND id > ?1 \
                 ORDER BY id ASC LIMIT ?2",
            )
            .map_err(|e| format!("unscoped obligations page prepare failed: {e}"))?;
        let iter = stmt
            .query_map(
                crate::core::db::params![after, fetch_limit],
                decode_obligation_row,
            )
            .map_err(|e| format!("unscoped obligations page query failed: {e}"))?;
        for item in iter {
            let rec = item.map_err(|e| format!("unscoped obligations row decode failed: {e}"))?;
            rows_scanned += 1;
            merged.insert(rec.id.clone(), rec);
        }
    } else {
        let mut stmt = conn
            .prepare(
                "SELECT id, intent_ref, risk_tier, status, updated_at \
                 FROM obligations \
                 WHERE status NOT IN ('met', 'closed') \
                 ORDER BY id ASC LIMIT ?1",
            )
            .map_err(|e| format!("unscoped obligations prepare failed: {e}"))?;
        let iter = stmt
            .query_map([fetch_limit], decode_obligation_row)
            .map_err(|e| format!("unscoped obligations query failed: {e}"))?;
        for item in iter {
            let rec = item.map_err(|e| format!("unscoped obligations row decode failed: {e}"))?;
            rows_scanned += 1;
            merged.insert(rec.id.clone(), rec);
        }
    }

    let mut ordered: Vec<ScopedObligationRecord> = merged.into_values().collect();
    let has_more = ordered.len() > page_size || roots_truncated;
    ordered.truncate(page_size);
    shared_edges.sort();
    shared_edges.dedup();
    Ok(ScopedObligationsPage {
        rows: ordered,
        shared_edges,
        has_more,
        rows_scanned,
    })
}

fn backend_label(backend: StateBackendKind) -> &'static str {
    match backend {
        StateBackendKind::Sqlite => "sqlite",
        StateBackendKind::Sidecar => "sidecar",
        StateBackendKind::Cloud => "cloud",
    }
}

fn fill_intent_summary_from_obj(
    target: &mut ConvergedIntentSummary,
    intent_id: &str,
    iobj: &JsonValue,
) {
    target.intent_id = Some(intent_id.to_string());
    target.original_intent = iobj
        .get("raw_intent")
        .and_then(JsonValue::as_str)
        .map(sanitize_text);
    target.refined_intent = iobj
        .get("refined_intent")
        .and_then(JsonValue::as_str)
        .map(sanitize_text);
    if let Some(bs) = iobj.get("boundaries").and_then(JsonValue::as_array) {
        target.boundaries = bs
            .iter()
            .filter_map(JsonValue::as_str)
            .map(sanitize_text)
            .collect();
    }
    if let Some(cs) = iobj.get("constraints").and_then(JsonValue::as_array) {
        target.constraints = cs
            .iter()
            .filter_map(JsonValue::as_str)
            .map(sanitize_text)
            .collect();
    }
}

fn is_active_task_status(status: &str) -> bool {
    status != "done" && status != "completed" && status != "archived"
}

fn task_state_signature(task: Option<&TaskRecordView>) -> String {
    match task {
        Some(t) => format!(
            "{}|{}|{}|{}|{}|{}|{}|{}",
            t.id,
            t.status,
            t.revision,
            t.updated_at,
            t.owner,
            t.assigned_to,
            t.lease_generation,
            t.intent_anchor
        ),
        None => "<none>".to_string(),
    }
}

struct CoherentHandoffObservation {
    backend: StateBackendKind,
    gov: Option<JsonValue>,
    governance_source: HandoffCoverageStatus,
    task_source: HandoffCoverageStatus,
    obligation_source: HandoffCoverageStatus,
    diagnostics: Vec<TypedObservationDiagnostic>,
    blind_spots: Vec<InquisitionBlindSpot>,
    abstentions: Vec<InquisitionAbstention>,
    risk_signals: BTreeSet<String>,
    converged_intent: ConvergedIntentSummary,
    bound_intent_id: Option<String>,
    active_custody: Vec<ActiveCustodySummary>,
    open_obligations: Vec<ObligationSummaryItem>,
    obligations_has_more: bool,
    obligations_rows_scanned: usize,
    tasks_truncated: bool,
    rejected_alternatives: Vec<RejectedAlternative>,
    unresolved_assumptions: Vec<DecisionAssumption>,
    lesson_regression_closures: Vec<LessonRegressionBinding>,
    lcm_summary_handles: Vec<LcmSummaryHandle>,
    graph_acc: crate::core::causal_graph::GraphAccumulator,
    state_fingerprint: String,
    access_denied: bool,
    sidecar_or_remote_unavailable: bool,
    page_index: usize,
    prior_delivered: usize,
    after_obligation_id: Option<String>,
}

pub fn run_handoff_inquisition(
    repo_root: &Path,
    query: &HandoffInquisitionQuery,
) -> Result<(InquisitionReceipt, HandoffInquisitionResult), DecapodError> {
    run_handoff_inquisition_with_remote_adapter(repo_root, query, None, None)
}

/// Strictly read-only handoff inquisition supporting an optional caller-provided
/// `RemoteTaskReadAdapter` for testing and hosted Dactyl verification with zero
/// local SQLite substitution (#2881).
pub fn run_handoff_inquisition_with_remote_adapter(
    repo_root: &Path,
    query: &HandoffInquisitionQuery,
    remote_adapter: Option<&dyn RemoteTaskReadAdapter>,
    expected_repo_id: Option<&str>,
) -> Result<(InquisitionReceipt, HandoffInquisitionResult), DecapodError> {
    let started = Instant::now();
    let page_size = query
        .max_obligations_per_page
        .unwrap_or(DEFAULT_HANDOFF_OBLIGATIONS_PER_PAGE);
    if page_size == 0 || page_size > MAX_HANDOFF_OBLIGATIONS_PER_PAGE {
        return Err(DecapodError::ValidationError(format!(
            "INVALID_PAGE_SIZE: max_obligations_per_page must be between 1 and {MAX_HANDOFF_OBLIGATIONS_PER_PAGE} (got {page_size})"
        )));
    }
    let decoded_cursor = match query.continuation_cursor.as_deref() {
        Some(raw) => Some(decode_handoff_cursor(raw)?),
        None => None,
    };
    let normalized_task_id = query
        .task_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let (snapshot, _post_fp, obs) = capture_observation_bounded_with(
        repo_root,
        |root, data_root, pre_sqlite_fp| {
            let repo_id = compute_repo_id(root);
            let backend = if remote_adapter.is_some() {
                StateBackendKind::Cloud
            } else {
                crate::core::state_runtime::effective_state_backend_for_project(root)
            };
            let backend_str = backend_label(backend);

            let mut diagnostics: Vec<TypedObservationDiagnostic> = Vec::new();
            let mut blind_spots: Vec<InquisitionBlindSpot> = Vec::new();
            let mut abstentions: Vec<InquisitionAbstention> = Vec::new();
            let mut risk_signals: BTreeSet<String> = BTreeSet::new();

            // 1. Read governance.json once with explicit absence vs EACCES vs corrupt distinction.
            let (gov, gov_sha, governance_source) =
                match load_raw_governance_json_readonly_typed(root) {
                    Ok(Some((v, sha))) => (Some(v), Some(sha), HandoffCoverageStatus::Complete),
                    Ok(None) => (None, None, HandoffCoverageStatus::Complete),
                    Err(GovernanceReadError::PermissionDenied(msg)) => {
                        diagnostics.push(TypedObservationDiagnostic {
                            code: "GOVERNANCE_ACCESS_DENIED".to_string(),
                            category: DiagnosticCategory::Denied,
                            subject_ref: Some(".decapod/governance.json".to_string()),
                            detail: msg.clone(),
                        });
                        abstentions.push(InquisitionAbstention {
                            code: "GOVERNANCE_ACCESS_DENIED".to_string(),
                            subject: ".decapod/governance.json".to_string(),
                            reason: msg,
                            recommended_verification_step:
                                "Restore read permission on .decapod/governance.json and retry."
                                    .to_string(),
                        });
                        (None, None, HandoffCoverageStatus::Denied)
                    }
                    Err(GovernanceReadError::Unavailable(msg)) => {
                        diagnostics.push(TypedObservationDiagnostic {
                            code: "GOVERNANCE_READ_UNAVAILABLE".to_string(),
                            category: DiagnosticCategory::BackendUnavailable,
                            subject_ref: Some(".decapod/governance.json".to_string()),
                            detail: msg.clone(),
                        });
                        blind_spots.push(InquisitionBlindSpot {
                            code: "GOVERNANCE_READ_UNAVAILABLE".to_string(),
                            scope: "governance".to_string(),
                            detail: msg,
                        });
                        (None, None, HandoffCoverageStatus::Unavailable)
                    }
                };

            // 2. Read task custody from active backend (ONE coherent connection; ZERO cross-backend substitution).
            let mut sqlite_conn = None;
            let mut sidecar_frontier_oid: Option<String> = None;
            let mut loaded_tasks: Vec<TaskRecordView> = Vec::new();
            let mut tasks_truncated = false;
            let mut task_source = HandoffCoverageStatus::Complete;
            let mut obligation_source = HandoffCoverageStatus::Complete;

            match backend {
                StateBackendKind::Sqlite => match open_sqlite_readonly_typed(data_root) {
                    Ok(Some(conn)) => {
                        if let Some(tid) = normalized_task_id.as_deref() {
                            match read_task_by_id_on_conn(&conn, tid) {
                                Ok(Some(task)) => loaded_tasks.push(task),
                                Ok(None) => {}
                                Err(err) => {
                                    task_source = HandoffCoverageStatus::Unavailable;
                                    diagnostics.push(TypedObservationDiagnostic {
                                        code: "SQLITE_TASKS_QUERY_FAILED".to_string(),
                                        category: DiagnosticCategory::BackendUnavailable,
                                        subject_ref: Some(".decapod/data/decapod.db".to_string()),
                                        detail: err.clone(),
                                    });
                                    blind_spots.push(InquisitionBlindSpot {
                                        code: "SQLITE_TASKS_QUERY_FAILED".to_string(),
                                        scope: "tasks".to_string(),
                                        detail: err,
                                    });
                                }
                            }
                        } else {
                            match read_tasks_on_conn(&conn, 64) {
                                Ok((rows, has_more)) => {
                                    loaded_tasks = rows;
                                    tasks_truncated = has_more;
                                    if has_more {
                                        task_source = HandoffCoverageStatus::Partial;
                                        diagnostics.push(TypedObservationDiagnostic {
                                            code: "TASKS_LIST_TRUNCATED".to_string(),
                                            category: DiagnosticCategory::Missing,
                                            subject_ref: Some("tasks".to_string()),
                                            detail: "Unscoped handoff task list exceeded 64 rows; pass --task-id for exact task lookup.".to_string(),
                                        });
                                    }
                                }
                                Err(err) => {
                                    task_source = HandoffCoverageStatus::Unavailable;
                                    diagnostics.push(TypedObservationDiagnostic {
                                        code: "SQLITE_TASKS_QUERY_FAILED".to_string(),
                                        category: DiagnosticCategory::BackendUnavailable,
                                        subject_ref: Some(".decapod/data/decapod.db".to_string()),
                                        detail: err.clone(),
                                    });
                                    blind_spots.push(InquisitionBlindSpot {
                                        code: "SQLITE_TASKS_QUERY_FAILED".to_string(),
                                        scope: "tasks".to_string(),
                                        detail: err,
                                    });
                                }
                            }
                        }
                        sqlite_conn = Some(conn);
                    }
                    Ok(None) => {
                        // Local SQLite file genuinely does not exist (not EACCES).
                    }
                    Err(SqliteOpenError::PermissionDenied(msg)) => {
                        task_source = HandoffCoverageStatus::Denied;
                        obligation_source = HandoffCoverageStatus::Denied;
                        diagnostics.push(TypedObservationDiagnostic {
                            code: "SQLITE_ACCESS_DENIED".to_string(),
                            category: DiagnosticCategory::Denied,
                            subject_ref: Some(".decapod/data/decapod.db".to_string()),
                            detail: msg.clone(),
                        });
                        abstentions.push(InquisitionAbstention {
                            code: "SQLITE_ACCESS_DENIED".to_string(),
                            subject: ".decapod/data/decapod.db".to_string(),
                            reason: msg,
                            recommended_verification_step:
                                "Restore read access to .decapod/data/decapod.db and retry a fresh scoped handoff."
                                    .to_string(),
                        });
                    }
                    Err(SqliteOpenError::Unavailable(msg)) => {
                        task_source = HandoffCoverageStatus::Unavailable;
                        obligation_source = HandoffCoverageStatus::Unavailable;
                        diagnostics.push(TypedObservationDiagnostic {
                            code: "SQLITE_SOURCE_UNAVAILABLE".to_string(),
                            category: DiagnosticCategory::BackendUnavailable,
                            subject_ref: Some(".decapod/data/decapod.db".to_string()),
                            detail: msg.clone(),
                        });
                        blind_spots.push(InquisitionBlindSpot {
                            code: "SQLITE_SOURCE_UNAVAILABLE".to_string(),
                            scope: "sqlite".to_string(),
                            detail: msg,
                        });
                    }
                },
                StateBackendKind::Sidecar => {
                    // Never consult local SQLite `.decapod/data/decapod.db` on sidecar backend.
                    obligation_source = HandoffCoverageStatus::Unavailable;
                    diagnostics.push(TypedObservationDiagnostic {
                        code: "SIDECAR_OBLIGATIONS_UNSUPPORTED".to_string(),
                        category: DiagnosticCategory::BackendUnavailable,
                        subject_ref: Some("sidecar:obligations".to_string()),
                        detail: "Project sidecar backend does not host SQLite obligations; local SQLite was not consulted (zero silent substitution).".to_string(),
                    });
                    abstentions.push(InquisitionAbstention {
                        code: "SIDECAR_OBLIGATIONS_UNSUPPORTED".to_string(),
                        subject: "handoff_obligations".to_string(),
                        reason: "Project sidecar state repository does not expose SQLite obligation rows and refuses local SQLite substitution.".to_string(),
                        recommended_verification_step:
                            "Verify obligations via governed validation or explicit local SQLite store where configured.".to_string(),
                    });

                    match crate::core::state_runtime::resolve_target_for_project(root) {
                        Ok(target) => {
                            let state_dir = &target.local_state_dir;
                            match fs::symlink_metadata(state_dir) {
                                Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
                                    task_source = HandoffCoverageStatus::Denied;
                                    diagnostics.push(TypedObservationDiagnostic {
                                        code: "SIDECAR_ACCESS_DENIED".to_string(),
                                        category: DiagnosticCategory::Denied,
                                        subject_ref: Some(target.state_repo_name.clone()),
                                        detail: format!("SIDECAR_ACCESS_DENIED: permission denied accessing sidecar state repository: {err}"),
                                    });
                                    abstentions.push(InquisitionAbstention {
                                        code: "SIDECAR_ACCESS_DENIED".to_string(),
                                        subject: "sidecar_state".to_string(),
                                        reason: format!("Permission denied reading sidecar state repository: {err}"),
                                        recommended_verification_step: "Restore read access to the sibling <repo>.decapod sidecar repository.".to_string(),
                                    });
                                }
                                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                                    task_source = HandoffCoverageStatus::Unavailable;
                                    diagnostics.push(TypedObservationDiagnostic {
                                        code: "SIDECAR_NOT_INITIALIZED".to_string(),
                                        category: DiagnosticCategory::BackendUnavailable,
                                        subject_ref: Some(target.state_repo_name.clone()),
                                        detail: "Sidecar state repository does not exist; read-only handoff never initializes sidecars or substitutes local SQLite.".to_string(),
                                    });
                                }
                                Err(err) => {
                                    task_source = HandoffCoverageStatus::Unavailable;
                                    diagnostics.push(TypedObservationDiagnostic {
                                        code: "SIDECAR_STATE_UNAVAILABLE".to_string(),
                                        category: DiagnosticCategory::BackendUnavailable,
                                        subject_ref: Some(target.state_repo_name.clone()),
                                        detail: format!(
                                            "Unable to stat sidecar state repository: {err}"
                                        ),
                                    });
                                }
                                Ok(_) => {
                                    // Check directory readability explicitly before git open.
                                    if let Err(err) = fs::read_dir(state_dir) {
                                        if err.kind() == std::io::ErrorKind::PermissionDenied {
                                            task_source = HandoffCoverageStatus::Denied;
                                            diagnostics.push(TypedObservationDiagnostic {
                                                code: "SIDECAR_ACCESS_DENIED".to_string(),
                                                category: DiagnosticCategory::Denied,
                                                subject_ref: Some(target.state_repo_name.clone()),
                                                detail: format!("SIDECAR_ACCESS_DENIED: permission denied reading sidecar directory: {err}"),
                                            });
                                        } else {
                                            task_source = HandoffCoverageStatus::Unavailable;
                                            diagnostics.push(TypedObservationDiagnostic {
                                                code: "SIDECAR_STATE_UNAVAILABLE".to_string(),
                                                category: DiagnosticCategory::BackendUnavailable,
                                                subject_ref: Some(target.state_repo_name.clone()),
                                                detail: format!(
                                                    "Unable to read sidecar directory: {err}"
                                                ),
                                            });
                                        }
                                    } else if !memoria_core::git_transport::is_git_repository(
                                        state_dir,
                                    ) {
                                        task_source = HandoffCoverageStatus::Unavailable;
                                        diagnostics.push(TypedObservationDiagnostic {
                                            code: "SIDECAR_NOT_INITIALIZED".to_string(),
                                            category: DiagnosticCategory::BackendUnavailable,
                                            subject_ref: Some(target.state_repo_name.clone()),
                                            detail: "Sidecar directory is not an initialized Git state repository; local SQLite was not consulted.".to_string(),
                                        });
                                    } else {
                                        match crate::core::sidecar_state::SidecarStateRepo::open(
                                            state_dir,
                                        ) {
                                            Ok(sidecar) => {
                                                if let Some(tid) = normalized_task_id.as_deref() {
                                                    match sidecar.get_task_readonly_offline(tid) {
                                                        Ok((foid, Some(ft), _)) => {
                                                            sidecar_frontier_oid = foid;
                                                            loaded_tasks.push(
                                                                task_record_view_from_frontier_task(
                                                                    &ft,
                                                                ),
                                                            );
                                                        }
                                                        Ok((foid, None, _)) => {
                                                            sidecar_frontier_oid = foid;
                                                        }
                                                        Err(err) => {
                                                            let is_perm = err
                                                                .to_string()
                                                                .to_ascii_lowercase()
                                                                .contains("permission denied");
                                                            task_source = if is_perm {
                                                                HandoffCoverageStatus::Denied
                                                            } else {
                                                                HandoffCoverageStatus::Unavailable
                                                            };
                                                            diagnostics.push(TypedObservationDiagnostic {
                                                                code: if is_perm {
                                                                    "SIDECAR_ACCESS_DENIED".to_string()
                                                                } else {
                                                                    "SIDECAR_READ_FAILED".to_string()
                                                                },
                                                                category: if is_perm {
                                                                    DiagnosticCategory::Denied
                                                                } else {
                                                                    DiagnosticCategory::BackendUnavailable
                                                                },
                                                                subject_ref: Some(target.state_repo_name.clone()),
                                                                detail: err.to_string(),
                                                            });
                                                        }
                                                    }
                                                } else {
                                                    match sidecar.list_active_readonly_offline(64) {
                                                        Ok((foid, fts, truncated)) => {
                                                            sidecar_frontier_oid = foid;
                                                            tasks_truncated = truncated;
                                                            if truncated {
                                                                task_source =
                                                                    HandoffCoverageStatus::Partial;
                                                            }
                                                            loaded_tasks.extend(fts.iter().map(
                                                                task_record_view_from_frontier_task,
                                                            ));
                                                        }
                                                        Err(err) => {
                                                            task_source =
                                                                HandoffCoverageStatus::Unavailable;
                                                            diagnostics.push(TypedObservationDiagnostic {
                                                                code: "SIDECAR_READ_FAILED".to_string(),
                                                                category: DiagnosticCategory::BackendUnavailable,
                                                                subject_ref: Some(target.state_repo_name.clone()),
                                                                detail: err.to_string(),
                                                            });
                                                        }
                                                    }
                                                }
                                            }
                                            Err(err) => {
                                                task_source = HandoffCoverageStatus::Unavailable;
                                                diagnostics.push(TypedObservationDiagnostic {
                                                    code: "SIDECAR_OPEN_FAILED".to_string(),
                                                    category:
                                                        DiagnosticCategory::BackendUnavailable,
                                                    subject_ref: Some(
                                                        target.state_repo_name.clone(),
                                                    ),
                                                    detail: err.to_string(),
                                                });
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        Err(err) => {
                            task_source = HandoffCoverageStatus::Unavailable;
                            diagnostics.push(TypedObservationDiagnostic {
                                code: "SIDECAR_TARGET_UNRESOLVED".to_string(),
                                category: DiagnosticCategory::BackendUnavailable,
                                subject_ref: Some("sidecar".to_string()),
                                detail: err.to_string(),
                            });
                        }
                    }
                }
                StateBackendKind::Cloud => {
                    risk_signals.insert(
                        "cloud_backend: local SQLite tasks/obligations/decisions/LCM handles omitted (zero silent fallback)"
                            .to_string(),
                    );
                    abstentions.push(InquisitionAbstention {
                        code: "CLOUD_LOCAL_SQLITE_OMITTED".to_string(),
                        subject: "handoff_sqlite_state".to_string(),
                        reason: "Hosted remote backend forbids falling back to local SQLite."
                            .to_string(),
                        recommended_verification_step:
                            "Query remote task/decision custody via authenticated remote transport."
                                .to_string(),
                    });

                    let outcome = if let Some(tid) = normalized_task_id.as_deref() {
                        read_task_by_id_readonly_with_remote_adapter(
                            root,
                            data_root,
                            true,
                            tid,
                            remote_adapter,
                            expected_repo_id,
                        )
                    } else {
                        read_tasks_readonly_with_remote_adapter(
                            root,
                            data_root,
                            true,
                            64,
                            remote_adapter,
                            expected_repo_id,
                        )
                    };
                    if let Some(diag) = outcome.diagnostic {
                        let (src_status, cat) = match diag.kind {
                            RemoteReadDiagnosticKind::ScopeMismatch => (
                                HandoffCoverageStatus::Denied,
                                DiagnosticCategory::ScopeMismatch,
                            ),
                            RemoteReadDiagnosticKind::AccessDenied => {
                                (HandoffCoverageStatus::Denied, DiagnosticCategory::Denied)
                            }
                            RemoteReadDiagnosticKind::BackendUnavailable => (
                                HandoffCoverageStatus::Unavailable,
                                DiagnosticCategory::BackendUnavailable,
                            ),
                        };
                        task_source = src_status;
                        obligation_source = src_status;
                        diagnostics.push(TypedObservationDiagnostic {
                            code: diag.code.clone(),
                            category: cat,
                            subject_ref: Some(repo_id.clone()),
                            detail: diag.detail.clone(),
                        });
                        if src_status == HandoffCoverageStatus::Denied {
                            abstentions.push(InquisitionAbstention {
                                code: diag.code,
                                subject: "remote_task_custody".to_string(),
                                reason: diag.detail,
                                recommended_verification_step:
                                    "Re-authenticate or verify repository scope before retrying handoff."
                                        .to_string(),
                            });
                        }
                    } else {
                        loaded_tasks = outcome.tasks;
                        obligation_source = HandoffCoverageStatus::Unavailable;
                        diagnostics.push(TypedObservationDiagnostic {
                            code: "CLOUD_OBLIGATIONS_UNSUPPORTED".to_string(),
                            category: DiagnosticCategory::BackendUnavailable,
                            subject_ref: Some("cloud:obligations".to_string()),
                            detail: "Hosted remote obligation readback is unsupported; local SQLite was not consulted (zero silent fallback).".to_string(),
                        });
                    }
                }
            }

            let access_denied = governance_source == HandoffCoverageStatus::Denied
                || task_source == HandoffCoverageStatus::Denied
                || obligation_source == HandoffCoverageStatus::Denied;
            let sidecar_or_remote_unavailable = task_source == HandoffCoverageStatus::Unavailable
                || governance_source == HandoffCoverageStatus::Unavailable;

            // 3. Resolve converged intent, plan membership, and active custody strictly from explicit bindings
            //    (NEVER fall back to the sole/first map key when task_id is specified and absent or unlinked!).
            let mut converged_intent = ConvergedIntentSummary {
                intent_id: None,
                original_intent: None,
                refined_intent: None,
                plan_state: None,
                boundaries: Vec::new(),
                constraints: Vec::new(),
            };
            let mut bound_intent_id: Option<String> = None;
            let mut intent_binding_ambiguous = false;

            let plan_obj = gov.as_ref().and_then(|g| g.pointer("/sections/plan"));
            let plan_state_raw = plan_obj
                .and_then(|p| p.get("state"))
                .and_then(JsonValue::as_str);
            let plan_todo_ids: Vec<&str> = plan_obj
                .and_then(|p| p.get("todo_ids"))
                .and_then(JsonValue::as_array)
                .map(|arr| arr.iter().filter_map(JsonValue::as_str).collect())
                .unwrap_or_default();
            let intents_map = gov
                .as_ref()
                .and_then(|g| g.get("intents"))
                .and_then(JsonValue::as_object);
            let traj_obj = gov.as_ref().and_then(|g| g.pointer("/sections/trajectory"));

            let selected_task: Option<&TaskRecordView> =
                if let Some(tid) = normalized_task_id.as_deref() {
                    loaded_tasks.iter().find(|t| t.id == tid)
                } else {
                    None
                };

            if !access_denied {
                if let Some(tid) = normalized_task_id.as_deref() {
                    if let Some(task) = selected_task {
                        let in_current_plan =
                            plan_todo_ids.is_empty() || plan_todo_ids.contains(&tid);
                        if in_current_plan {
                            converged_intent.plan_state = plan_state_raw.map(str::to_string);
                        } else {
                            risk_signals.insert(format!(
                                "task_outside_current_plan: task '{tid}' is not listed in sections.plan.todo_ids"
                            ));
                            abstentions.push(InquisitionAbstention {
                                code: "TASK_OUTSIDE_CURRENT_PLAN".to_string(),
                                subject: tid.to_string(),
                                reason: format!(
                                    "Task '{tid}' is not a member of the active governed plan's todo_ids."
                                ),
                                recommended_verification_step:
                                    "Confirm plan membership before adopting plan state for this task."
                                        .to_string(),
                            });
                        }

                        let anchor_ref = Some(task.intent_anchor.trim()).filter(|s| !s.is_empty());
                        let traj_task_matches = traj_obj
                            .and_then(|t| t.get("task_id"))
                            .and_then(JsonValue::as_str)
                            == Some(tid);
                        let traj_ref = if traj_task_matches {
                            traj_obj
                                .and_then(|t| t.get("intent_id"))
                                .and_then(JsonValue::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                        } else {
                            None
                        };

                        match (anchor_ref, traj_ref) {
                            (Some(a), Some(t)) if a != t => {
                                intent_binding_ambiguous = true;
                                risk_signals.insert(format!(
                                    "ambiguous_intent_binding: task '{tid}' anchor '{a}' conflicts with trajectory intent '{t}'"
                                ));
                                abstentions.push(InquisitionAbstention {
                                    code: "AMBIGUOUS_INTENT_BINDING".to_string(),
                                    subject: tid.to_string(),
                                    reason: format!(
                                        "Task '{tid}' intent_anchor '{a}' conflicts with trajectory intent_id '{t}'; refusing arbitrary selection."
                                    ),
                                    recommended_verification_step:
                                        "Reconcile task.intent_anchor with trajectory.intent_id in .decapod/governance.json."
                                            .to_string(),
                                });
                            }
                            (Some(explicit_id), _) | (None, Some(explicit_id)) => {
                                if let Some(iobj) = intents_map.and_then(|m| m.get(explicit_id)) {
                                    bound_intent_id = Some(explicit_id.to_string());
                                    fill_intent_summary_from_obj(
                                        &mut converged_intent,
                                        explicit_id,
                                        iobj,
                                    );
                                } else {
                                    risk_signals.insert(format!(
                                        "missing_intent_binding: intent '{explicit_id}' referenced by task '{tid}' not found in governance.json"
                                    ));
                                    abstentions.push(InquisitionAbstention {
                                        code: "MISSING_INTENT_BINDING".to_string(),
                                        subject: tid.to_string(),
                                        reason: format!(
                                            "Task '{tid}' references intent '{explicit_id}', which is absent from governance.json intents; refusing first-map-key fallback."
                                        ),
                                        recommended_verification_step:
                                            "Bind task.intent_anchor to a declared intent in .decapod/governance.json."
                                                .to_string(),
                                    });
                                }
                            }
                            (None, None) => {
                                risk_signals.insert(format!(
                                    "missing_intent_binding: task '{tid}' has no explicit intent_anchor or trajectory binding"
                                ));
                                abstentions.push(InquisitionAbstention {
                                    code: "MISSING_INTENT_BINDING".to_string(),
                                    subject: tid.to_string(),
                                    reason: format!(
                                        "Task '{tid}' carries no explicit intent_anchor or trajectory intent binding; refusing first-map-key fallback."
                                    ),
                                    recommended_verification_step:
                                        "Record an explicit intent_anchor on the task before handoff."
                                            .to_string(),
                                });
                            }
                        }
                    } else if task_source == HandoffCoverageStatus::Complete {
                        risk_signals.insert(format!(
                            "task_not_found: requested task_id '{tid}' was not found in exact task lookup"
                        ));
                        abstentions.push(InquisitionAbstention {
                            code: "TASK_NOT_FOUND".to_string(),
                            subject: tid.to_string(),
                            reason: format!(
                                "Requested task '{tid}' does not exist in the active backend store."
                            ),
                            recommended_verification_step:
                                "Verify the task ID and active workspace repository before retrying handoff."
                                    .to_string(),
                        });
                        abstentions.push(InquisitionAbstention {
                            code: "MISSING_INTENT_BINDING".to_string(),
                            subject: tid.to_string(),
                            reason: format!(
                                "Cannot bind intent for absent task '{tid}'; refusing first-map-key fallback."
                            ),
                            recommended_verification_step:
                                "Select an existing authorized task ID or omit task_id for an unscoped summary."
                                    .to_string(),
                        });
                    }
                } else {
                    // Unscoped handoff (task_id omitted): only bind when unambiguous.
                    converged_intent.plan_state = plan_state_raw.map(str::to_string);
                    if let Some(map) = intents_map {
                        if map.len() == 1 {
                            if let Some((sole_id, sole_obj)) = map.iter().next() {
                                bound_intent_id = Some(sole_id.clone());
                                fill_intent_summary_from_obj(
                                    &mut converged_intent,
                                    sole_id,
                                    sole_obj,
                                );
                            }
                        } else if map.len() > 1 {
                            let traj_iid = traj_obj
                                .and_then(|t| t.get("intent_id"))
                                .and_then(JsonValue::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty());
                            if let Some(ti) = traj_iid
                                && let Some(iobj) = map.get(ti)
                            {
                                bound_intent_id = Some(ti.to_string());
                                fill_intent_summary_from_obj(&mut converged_intent, ti, iobj);
                            } else {
                                intent_binding_ambiguous = true;
                                risk_signals.insert(format!(
                                    "ambiguous_intent_binding: {} intents present without explicit task_id or trajectory intent_id",
                                    map.len()
                                ));
                                abstentions.push(InquisitionAbstention {
                                    code: "AMBIGUOUS_INTENT_BINDING".to_string(),
                                    subject: "repository_intents".to_string(),
                                    reason: format!(
                                        "Multiple intents ({}) exist in governance.json without an explicit selection; refusing map-order fallback.",
                                        map.len()
                                    ),
                                    recommended_verification_step:
                                        "Pass --task-id <id> to select an explicitly bound task and intent."
                                            .to_string(),
                                });
                            }
                        }
                    }
                }
            }

            // 4. Compute O(1) coherent state fingerprint & validate continuation cursor BEFORE querying obligations.
            let head_commit =
                crate::core::observability_projections::snapshot::run_git_stdout_trimmed(
                    root,
                    &["rev-parse", "HEAD"],
                );
            let state_fingerprint = canonical_json_sha256(&json!({
                "repo_id": repo_id,
                "backend": backend_str,
                "head_commit": head_commit,
                "gov_sha": gov_sha,
                "sqlite_fp": pre_sqlite_fp,
                "sidecar_frontier_oid": sidecar_frontier_oid,
                "selected_task": task_state_signature(selected_task),
                "bound_intent_id": bound_intent_id,
            }))?;

            let mut page_index = 1usize;
            let mut prior_delivered = 0usize;
            let mut after_obligation_id: Option<String> = None;

            if let Some(cursor) = decoded_cursor.as_ref()
                && !access_denied
                && !sidecar_or_remote_unavailable
            {
                if cursor.repo_id != repo_id
                    || cursor.backend != backend_str
                    || cursor.task_id != normalized_task_id
                    || cursor.intent_id != bound_intent_id
                {
                    return Err(DecapodError::ValidationError(
                        "CONTINUATION_SCOPE_MISMATCH: continuation_cursor does not match current repository, backend, task_id, or bound intent; issue a fresh scoped handoff request without continuation_cursor".to_string(),
                    ));
                }
                if cursor.state_fingerprint != state_fingerprint {
                    return Err(DecapodError::ValidationError(
                        "STALE_CONTINUATION_CURSOR: underlying repository, governance, or datastore state changed since cursor was issued; retry with a fresh scoped handoff request (omit continuation_cursor)".to_string(),
                    ));
                }
                page_index = cursor.page_index;
                prior_delivered = cursor.prior_delivered;
                after_obligation_id = Some(cursor.after_obligation_id.clone());
            }

            // 5. Build active custody list (empty on Denied).
            let active_custody: Vec<ActiveCustodySummary> = if access_denied {
                Vec::new()
            } else {
                loaded_tasks
                    .iter()
                    .filter(|t| is_active_task_status(&t.status))
                    .filter(|t| normalized_task_id.as_deref().is_none_or(|tid| t.id == tid))
                    .map(|t| ActiveCustodySummary {
                        task_id: t.id.clone(),
                        title: sanitize_text(&t.title),
                        status: t.status.clone(),
                        owner: if !t.assigned_to.is_empty() {
                            t.assigned_to.clone()
                        } else {
                            t.owner.clone()
                        },
                        scope: sanitize_text(&t.scope),
                        lease_generation: t.lease_generation,
                    })
                    .collect()
            };

            // 6. Select applicable obligations in SQL before clipping presentation (bounded, indexed, keyset-paginated).
            let mut scoped_obligation_rows: Vec<ScopedObligationRecord> = Vec::new();
            let mut scoped_obligation_edges: Vec<(String, String)> = Vec::new();
            let mut obligations_has_more = false;
            let mut obligations_rows_scanned = 0usize;

            if !access_denied
                && backend == StateBackendKind::Sqlite
                && let Some(conn) = sqlite_conn.as_deref()
            {
                let should_query_obligations = if normalized_task_id.is_some() {
                    // Only query obligations for a selected task when its intent binding succeeded.
                    bound_intent_id.is_some()
                } else {
                    !intent_binding_ambiguous
                };
                if should_query_obligations {
                    match query_scoped_obligations_page_on_conn(
                        conn,
                        bound_intent_id.as_deref(),
                        after_obligation_id.as_deref(),
                        page_size,
                    ) {
                        Ok(page) => {
                            scoped_obligation_rows = page.rows;
                            scoped_obligation_edges = page.shared_edges;
                            obligations_has_more = page.has_more;
                            obligations_rows_scanned = page.rows_scanned;
                            if page.has_more {
                                obligation_source = HandoffCoverageStatus::Partial;
                                diagnostics.push(TypedObservationDiagnostic {
                                    code: "OBLIGATIONS_PAGE_TRUNCATED".to_string(),
                                    category: DiagnosticCategory::Missing,
                                    subject_ref: Some(
                                        bound_intent_id
                                            .clone()
                                            .unwrap_or_else(|| "obligations".to_string()),
                                    ),
                                    detail: format!(
                                        "More than {page_size} applicable open obligations exist; follow next_cursor to retrieve remaining obligations."
                                    ),
                                });
                            }
                        }
                        Err(err) => {
                            obligation_source = HandoffCoverageStatus::Unavailable;
                            diagnostics.push(TypedObservationDiagnostic {
                                code: "SQLITE_OBLIGATIONS_QUERY_FAILED".to_string(),
                                category: DiagnosticCategory::BackendUnavailable,
                                subject_ref: Some(
                                    ".decapod/data/decapod.db#obligations".to_string(),
                                ),
                                detail: err.clone(),
                            });
                            blind_spots.push(InquisitionBlindSpot {
                                code: "SQLITE_OBLIGATIONS_QUERY_FAILED".to_string(),
                                scope: "obligations".to_string(),
                                detail: err,
                            });
                        }
                    }
                }
            }

            let open_obligations: Vec<ObligationSummaryItem> = scoped_obligation_rows
                .iter()
                .map(|o| ObligationSummaryItem {
                    obligation_id: o.id.clone(),
                    status: o.status.clone(),
                    detail: sanitize_text(&format!("Obligation {} ({})", o.id, o.risk_tier)),
                })
                .collect();

            // 7. Decisions, unresolved assumptions, lesson->regression closures, LCM summary handles
            //    (from the SAME open SQLite snapshot connection; zero SQLite access on sidecar/cloud).
            let mut rejected_alternatives: Vec<RejectedAlternative> = Vec::new();
            let mut unresolved_assumptions: Vec<DecisionAssumption> = Vec::new();
            let mut lesson_regression_closures: Vec<LessonRegressionBinding> = Vec::new();
            let mut lcm_summary_handles: Vec<LcmSummaryHandle> = Vec::new();

            if !access_denied && let Some(gov_val) = &gov {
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

            if !access_denied
                && backend == StateBackendKind::Sqlite
                && let Some(conn) = sqlite_conn.as_deref()
            {
                let decisions = read_material_decisions_readonly(conn, query.session_id.as_deref());
                for d in decisions {
                    if matches!(
                        d.effective_disposition,
                        MaterialDecisionDisposition::Superseded
                            | MaterialDecisionDisposition::Abandoned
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
                lesson_regression_closures = read_lesson_regression_bindings_readonly(conn);
                lcm_summary_handles = read_lcm_summary_handles_readonly(conn);
            }

            // 8. Build the causal graph from this EXACT SAME coherent observation!
            let cg_query = CausalGraphQuery {
                max_nodes: DEFAULT_INQUISITION_MAX_NODES,
                max_edges: DEFAULT_INQUISITION_MAX_EDGES,
                focus_task_id: normalized_task_id.clone(),
                focus_intent_id: bound_intent_id.clone(),
                ..Default::default()
            };
            let graph_tasks: Vec<TaskRecordView> = if access_denied {
                Vec::new()
            } else {
                loaded_tasks
            };
            let graph_acc = build_causal_graph_from_coherent_inputs(
                root,
                &cg_query,
                &CoherentCausalGraphInputs {
                    gov: if access_denied { None } else { gov.as_ref() },
                    sqlite_conn: if access_denied {
                        None
                    } else {
                        sqlite_conn.as_deref()
                    },
                    preloaded_tasks: Some((&graph_tasks, tasks_truncated)),
                    preloaded_obligations: Some((
                        &scoped_obligation_rows,
                        &scoped_obligation_edges,
                        obligations_has_more,
                    )),
                    backend,
                },
            )?;

            Ok(CoherentHandoffObservation {
                backend,
                gov,
                governance_source,
                task_source,
                obligation_source,
                diagnostics,
                blind_spots,
                abstentions,
                risk_signals,
                converged_intent,
                bound_intent_id,
                active_custody,
                open_obligations,
                obligations_has_more,
                obligations_rows_scanned,
                tasks_truncated,
                rejected_alternatives,
                unresolved_assumptions,
                lesson_regression_closures,
                lcm_summary_handles,
                graph_acc,
                state_fingerprint,
                access_denied,
                sidecar_or_remote_unavailable,
                page_index,
                prior_delivered,
                after_obligation_id,
            })
        },
    )?;

    let cg_query = CausalGraphQuery {
        max_nodes: DEFAULT_INQUISITION_MAX_NODES,
        max_edges: DEFAULT_INQUISITION_MAX_EDGES,
        focus_task_id: normalized_task_id.clone(),
        focus_intent_id: obs.bound_intent_id.clone(),
        ..Default::default()
    };
    let graph = finalize_causal_graph(repo_root, &cg_query, &snapshot, obs.graph_acc);
    let (cov_res, _cov_bs, _cov_abs) =
        evaluate_coverage_on_graph(&graph, &CoverageInquisitionQuery::default());
    let dc_query = DeliveryChainInquisitionQuery {
        target_commit: graph.revision_anchor.commit_sha.clone(),
        task_id: normalized_task_id.clone(),
        environment: query.environment.clone(),
    };
    let (dc_res, _dc_bs, _dc_abs) = evaluate_delivery_chain_on_graph(
        repo_root,
        &graph,
        if obs.access_denied {
            None
        } else {
            obs.gov.as_ref()
        },
        &dc_query,
        graph.revision_anchor.commit_sha.clone(),
    );

    // Verified vs unproven claims from coherent graph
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

    let mut blind_spots = obs.blind_spots;
    let abstentions = obs.abstentions;
    let mut risk_signals = obs.risk_signals;
    let mut diagnostics = obs.diagnostics;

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
    if !snapshot.consistency.consistent {
        for reason in &snapshot.consistency.inconsistent_reasons {
            // Do not misclassify an already-classified Denied/Unavailable SQLite open error as staleness.
            if reason.starts_with("sqlite_partial_read:")
                && (obs.access_denied || obs.sidecar_or_remote_unavailable)
            {
                continue;
            }
            diagnostics.push(TypedObservationDiagnostic {
                code: "SNAPSHOT_INCONSISTENT".to_string(),
                category: DiagnosticCategory::Stale,
                subject_ref: Some(snapshot.snapshot_id.clone()),
                detail: reason.clone(),
            });
        }
    }

    let is_continuation_page = obs.after_obligation_id.is_some();
    if is_continuation_page && !obs.access_denied && !obs.sidecar_or_remote_unavailable {
        diagnostics.push(TypedObservationDiagnostic {
            code: "CONTINUATION_SLICE_ONLY".to_string(),
            category: DiagnosticCategory::Missing,
            subject_ref: obs.after_obligation_id.clone(),
            detail: format!(
                "Continuation page {} starts after obligation '{}' and omits earlier pages; does not represent a complete-from-zero snapshot.",
                obs.page_index,
                obs.after_obligation_id.as_deref().unwrap_or_default()
            ),
        });
    }

    if (graph.truncated_nodes || graph.truncated_edges || graph.source_truncated)
        && !diagnostics
            .iter()
            .any(|d| d.code == "OBLIGATIONS_PAGE_TRUNCATED" || d.code == "TASKS_LIST_TRUNCATED")
    {
        diagnostics.push(TypedObservationDiagnostic {
            code: "SOURCE_OVERFLOW_TRUNCATED".to_string(),
            category: DiagnosticCategory::Missing,
            subject_ref: Some(snapshot.repository.repo_id.clone()),
            detail:
                "Underlying source or graph exceeded per-page or budget cap; coverage is partial."
                    .to_string(),
        });
    }

    let next_cursor = if obs.obligations_has_more
        && !obs.access_denied
        && !obs.sidecar_or_remote_unavailable
        && let Some(last) = obs.open_obligations.last()
    {
        Some(encode_handoff_cursor(HandoffCursorToken {
            v: 1,
            repo_id: snapshot.repository.repo_id.clone(),
            backend: backend_label(obs.backend).to_string(),
            task_id: normalized_task_id.clone(),
            intent_id: obs.bound_intent_id.clone(),
            after_obligation_id: last.obligation_id.clone(),
            page_index: obs.page_index + 1,
            prior_delivered: obs.prior_delivered + obs.open_obligations.len(),
            state_fingerprint: obs.state_fingerprint.clone(),
            mac: String::new(),
        })?)
    } else {
        None
    };

    let has_any_truncation = obs.obligations_has_more
        || obs.tasks_truncated
        || graph.truncated_nodes
        || graph.truncated_edges
        || graph.source_truncated;

    // Determine overall 4-state coverage strictly consistently across bundle and receipt.
    let overall_status = if obs.access_denied {
        HandoffCoverageStatus::Denied
    } else if obs.task_source == HandoffCoverageStatus::Unavailable
        || obs.obligation_source == HandoffCoverageStatus::Unavailable
        || obs.governance_source == HandoffCoverageStatus::Unavailable
    {
        HandoffCoverageStatus::Unavailable
    } else if has_any_truncation || is_continuation_page || !snapshot.consistency.consistent {
        HandoffCoverageStatus::Partial
    } else {
        HandoffCoverageStatus::Complete
    };

    let complete_from_zero = overall_status == HandoffCoverageStatus::Complete
        && !is_continuation_page
        && !obs.obligations_has_more;

    let obligations_pagination = HandoffPaginationSummary {
        page_size,
        page_index: obs.page_index,
        returned: obs.open_obligations.len(),
        is_continuation_page,
        after_obligation_id: obs.after_obligation_id.clone(),
        has_more: obs.obligations_has_more && next_cursor.is_some(),
        next_cursor,
        complete_from_zero,
    };

    let source_coverage = HandoffSourceCoverage {
        status: overall_status,
        backend: backend_label(obs.backend).to_string(),
        task_source: obs.task_source,
        obligation_source: if is_continuation_page
            && obs.obligation_source == HandoffCoverageStatus::Complete
        {
            HandoffCoverageStatus::Partial
        } else {
            obs.obligation_source
        },
        governance_source: obs.governance_source,
        diagnostics: diagnostics.clone(),
    };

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
        converged_intent: obs.converged_intent,
        active_custody: obs.active_custody,
        verified_claims,
        unproven_claims,
        open_obligations: obs.open_obligations,
        obligations_pagination,
        coverage: source_coverage,
        rejected_alternatives: obs.rejected_alternatives,
        unresolved_assumptions: obs.unresolved_assumptions,
        epistemic_frontier: cov_res.denominators,
        live_delivery_state,
        lesson_regression_closures: obs.lesson_regression_closures,
        lcm_summary_handles: obs.lcm_summary_handles,
        risk_and_abstention_signals,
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
        "obligations_pagination": bundle.obligations_pagination,
        "coverage": bundle.coverage,
        "rejected_alternatives": bundle.rejected_alternatives,
        "unresolved_assumptions": bundle.unresolved_assumptions,
        "epistemic_frontier": bundle.epistemic_frontier,
        "live_delivery_state": bundle.live_delivery_state,
        "lesson_regression_closures": bundle.lesson_regression_closures,
        "lcm_summary_handles": bundle.lcm_summary_handles,
        "risk_and_abstention_signals": bundle.risk_and_abstention_signals,
    }))?;

    let returned_count = bundle.open_obligations.len();
    let result = HandoffInquisitionResult { bundle };
    let bytes_read = serde_json::to_vec(&result).map(|v| v.len()).unwrap_or(0);
    let rows_scanned = graph.nodes.len()
        + result.bundle.active_custody.len()
        + obs.obligations_rows_scanned
        + result.bundle.rejected_alternatives.len();
    let telemetry = SnapshotBudgetTelemetry::build(
        started,
        graph.nodes.len(),
        graph.edges.len(),
        rows_scanned,
        bytes_read,
        DEFAULT_INQUISITION_MAX_NODES,
        DEFAULT_INQUISITION_MAX_EDGES,
        snapshot.sqlite_revision.query_only_enforced,
    );

    let mut denial_reasons = Vec::new();
    let mut missing_fields = Vec::new();
    let mut staleness_reasons = Vec::new();
    for diag in &diagnostics {
        match diag.category {
            DiagnosticCategory::Denied | DiagnosticCategory::ScopeMismatch => {
                denial_reasons.push(diag.clone());
            }
            DiagnosticCategory::Stale | DiagnosticCategory::Expired => {
                staleness_reasons.push(diag.clone());
            }
            _ => {
                missing_fields.push(diag.clone());
            }
        }
    }
    if telemetry.budget_exhausted && overall_status == HandoffCoverageStatus::Complete {
        missing_fields.push(TypedObservationDiagnostic {
            code: "INQUISITION_BUDGET_EXHAUSTED".to_string(),
            category: DiagnosticCategory::Missing,
            subject_ref: Some(snapshot.snapshot_id.clone()),
            detail: "Snapshot budget telemetry reached cap during handoff assembly.".to_string(),
        });
    }

    let is_complete =
        overall_status == HandoffCoverageStatus::Complete && !telemetry.budget_exhausted;
    let receipt_coverage = BoundedCoverage {
        scope: "inquisition.handoff".to_string(),
        cursor_or_snapshot_id: snapshot.snapshot_id.clone(),
        returned: returned_count,
        total: is_complete.then_some(returned_count),
        totals_semantics: if is_complete {
            TotalsSemantics::Exact
        } else {
            TotalsSemantics::Unknown
        },
        has_more: has_any_truncation || telemetry.budget_exhausted,
        partial_response: !is_complete,
        missing_fields,
        denial_reasons,
        staleness_reasons,
    };

    let receipt = finalize_inquisition_receipt_with_coverage(
        InquisitionKind::Handoff,
        query,
        &result,
        &snapshot,
        graph.revision_anchor,
        receipt_coverage,
        telemetry,
        blind_spots,
        abstentions,
    )?;

    Ok((receipt, result))
}
