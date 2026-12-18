//! `inquisition.handoff`: Zero-transcript `PortableContextBundleV2` composition
//! carrying converged intent, exact commit/branch/tag anchor, active custody,
//! verified claims, open obligations, structured ADR rejected alternatives,
//! unresolved assumptions, epistemic frontier denominators, live delivery chain
//! state (`first_broken_link`), `lesson -> regression_task` loop closures, LCM
//! summary handles, and risk/abstention signals without chat transcript bloat
//! (`DecapodLabs/decapod#2447`).

use crate::core::causal_graph::{CausalGraphQuery, RevisionAnchor, project_causal_graph_readonly};
use crate::core::cloud_observation::canonical_json_sha256;
use crate::core::db_maintenance::redact_secrets;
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
use crate::core::observability_projections::snapshot::{
    is_cloud_backend, load_raw_governance_json_readonly, open_sqlite_readonly,
    read_tasks_readonly_for_backend, resolve_data_root_readonly,
};
use crate::core::trace::redact_string;
use crate::plugins::decide::{
    DecisionAssumption, LessonRegressionBinding, RejectedAlternative,
    read_lesson_regression_bindings_readonly, read_material_decisions_readonly,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value as JsonValue, json};
use std::collections::BTreeSet;
use std::path::Path;
use std::time::Instant;

pub const PORTABLE_CONTEXT_BUNDLE_V2_SCHEMA_VERSION: &str = "decapod.portable-context-bundle.v2";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct HandoffInquisitionQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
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

/// Zero-transcript `PortableContextBundle` v2 (`decapod.portable-context-bundle.v2`, #2447).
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
    pub bundle_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HandoffInquisitionResult {
    pub bundle: PortableContextBundleV2,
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

pub fn run_handoff_inquisition(
    repo_root: &Path,
    query: &HandoffInquisitionQuery,
) -> Result<(InquisitionReceipt, HandoffInquisitionResult), DecapodError> {
    let started = Instant::now();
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

    // 1. Converged intent from governance.json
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
    if let Some((iid, iobj)) = gov.as_ref().and_then(|gov| {
        crate::core::causal_graph::adopted_intent(repo_root, gov, query.task_id.as_deref())
    }) {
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

    // 2. Active custody tasks (zero local SQLite fallback when cloud backend)
    let tasks = read_tasks_readonly_for_backend(repo_root, &data_root, is_cloud, 64).tasks;
    let active_custody: Vec<ActiveCustodySummary> = tasks
        .into_iter()
        .filter(|t| t.status != "done" && t.status != "archived")
        .filter(|t| query.task_id.as_deref().is_none_or(|tid| t.id == tid))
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
        .collect();

    // 3. Verified vs unproven claims + open obligations from graph
    let mut verified_claims = Vec::new();
    let mut unproven_claims = Vec::new();
    let mut open_obligations = Vec::new();
    let mut scoped = BTreeSet::new();
    if let Some(intent) = converged_intent.intent_id.as_deref() {
        for node in &graph.nodes {
            if node.entity_kind == SemanticEntityKind::Obligation
                && node
                    .attributes
                    .get("intent_ref")
                    .and_then(JsonValue::as_str)
                    == Some(intent)
            {
                scoped.insert(node.node_id.as_str());
            }
        }
    }
    let mut pending: Vec<_> = scoped.iter().copied().collect();
    while let Some(source) = pending.pop() {
        for edge in &graph.edges {
            if edge.from_node_id == source
                && edge.edge_kind == crate::core::causal_graph::CausalEdgeKind::DependsOn
                && edge.relationship_basis
                    == crate::core::evidence_query::RelationshipBasis::ExplicitFk
                && scoped.insert(edge.to_node_id.as_str())
            {
                pending.push(&edge.to_node_id);
            }
        }
    }

    for node in &graph.nodes {
        match node.entity_kind {
            SemanticEntityKind::HealthClaim => {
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
            SemanticEntityKind::Obligation
                if node.status != "met"
                    && node.status != "closed"
                    && (query.task_id.is_none() || scoped.contains(node.node_id.as_str())) =>
            {
                let shared = query.task_id.is_some()
                    && node
                        .attributes
                        .get("intent_ref")
                        .and_then(JsonValue::as_str)
                        != converged_intent.intent_id.as_deref();
                let detail = sanitize_text(&node.title);
                open_obligations.push(ObligationSummaryItem {
                    obligation_id: node.entity_id.clone(),
                    status: node.status.clone(),
                    detail: if shared {
                        format!("Shared prerequisite: {detail}")
                    } else {
                        detail
                    },
                });
            }
            _ => {}
        }
    }

    // 4. Structured ADR rejected alternatives, unresolved assumptions, lesson->regression closures, LCM summary handles
    let mut rejected_alternatives: Vec<RejectedAlternative> = Vec::new();
    let mut unresolved_assumptions: Vec<DecisionAssumption> = Vec::new();
    let mut lesson_regression_closures: Vec<LessonRegressionBinding> = Vec::new();
    let mut lcm_summary_handles: Vec<LcmSummaryHandle> = Vec::new();
    let mut risk_signals = BTreeSet::new();

    if let Some(gov_val) = &gov {
        if let Some(assumptions) = gov_val
            .pointer("/sections/trajectory/unresolved_assumptions")
            .and_then(JsonValue::as_array)
        {
            for a in assumptions {
                if let Some(s) = a.as_str() {
                    unresolved_assumptions.push(DecisionAssumption {
                        statement: sanitize_text(s),
                        provenance_class: crate::plugins::decide::DecisionProvenanceClass::Unknown,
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
                crate::plugins::decide::MaterialDecisionDisposition::Superseded
                    | crate::plugins::decide::MaterialDecisionDisposition::Abandoned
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

    let mut blind_spots = Vec::new();
    let mut abstentions = Vec::new();

    if query.task_id.is_some() && converged_intent.intent_id.is_none() {
        risk_signals.insert("handoff_task_intent_unavailable".to_string());
        blind_spots.push(InquisitionBlindSpot {
            code: "HANDOFF_TASK_INTENT_UNAVAILABLE".to_string(),
            scope: "task_intent".to_string(),
            detail: "The requested task has no observable adopted plan and trajectory binding."
                .to_string(),
        });
    }
    if graph.truncated_nodes
        || graph.truncated_edges
        || is_cloud
        || graph
            .blind_spots
            .iter()
            .any(|code| code.starts_with("OBLIGATIONS_"))
    {
        risk_signals.insert("handoff_obligations_incomplete".to_string());
        blind_spots.push(InquisitionBlindSpot {
            code: "HANDOFF_OBLIGATIONS_INCOMPLETE".to_string(),
            scope: "open_obligations".to_string(),
            detail: "The available projection cannot establish all pending checks.".to_string(),
        });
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
    }))?;

    let result = HandoffInquisitionResult { bundle };
    let bytes_read = serde_json::to_vec(&result).map(|v| v.len()).unwrap_or(0);
    let telemetry = SnapshotBudgetTelemetry::build(
        started,
        graph.nodes.len(),
        graph.edges.len(),
        graph.nodes.len()
            + result.bundle.active_custody.len()
            + result.bundle.rejected_alternatives.len(),
        bytes_read,
        DEFAULT_INQUISITION_MAX_NODES,
        DEFAULT_INQUISITION_MAX_EDGES,
        snapshot.sqlite_revision.query_only_enforced,
    );

    let receipt = finalize_inquisition_receipt(
        InquisitionKind::Handoff,
        query,
        &result,
        &snapshot,
        graph.revision_anchor,
        1,
        Some(1),
        graph.truncated_nodes || graph.truncated_edges,
        telemetry,
        blind_spots,
        abstentions,
    )?;

    Ok((receipt, result))
}
