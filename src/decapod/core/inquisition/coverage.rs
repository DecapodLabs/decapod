//! `inquisition.coverage`: Epistemic coverage & blind-spot matrix partitioning
//! targets into 6 mutually exclusive buckets with exact integer denominators
//! and ZERO synthetic percentages (`DecapodLabs/decapod#2447`).
//!
//! Epistemic honesty invariant:
//! - Partitions observed targets into:
//!   1. `verified_current`
//!   2. `asserted_unproven`
//!   3. `stale_or_drifted`
//!   4. `contradicted_or_counterexampled`
//!   5. `abstained_or_inaccessible`
//!   6. `zero_evidence_blind_spots`
//! - NEVER emits synthetic percentages (such as `0%` or `100%`) hiding zero
//!   denominators or unobserved strata.

use crate::core::causal_graph::{
    CausalEdgeKind, CausalGraph, CausalGraphQuery, project_causal_graph_readonly,
    validate_commit_sha,
};
use crate::core::error::DecapodError;
use crate::core::evidence_query::{CausalStratum, SemanticEntityKind};
use crate::core::inquisition::{
    DEFAULT_INQUISITION_MAX_EDGES, DEFAULT_INQUISITION_MAX_NODES, InquisitionAbstention,
    InquisitionBlindSpot, InquisitionKind, InquisitionReceipt, SnapshotBudgetTelemetry,
    finalize_inquisition_receipt,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Instant;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CoverageInquisitionQuery {
    #[serde(default)]
    pub strata: Vec<CausalStratum>,
    #[serde(default)]
    pub entity_kinds: Vec<SemanticEntityKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_commit: Option<String>,
    #[serde(default)]
    pub scope_paths: Vec<String>,
}

/// Exact integer denominators — NEVER synthetic percentages.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CoverageDenominators {
    pub observed: usize,
    pub verified: usize,
    pub asserted_unproven: usize,
    pub missing: usize,
    pub stale: usize,
    pub contradicted: usize,
    pub abstained: usize,
    pub unobserved: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct CoverageTargetItem {
    pub node_id: String,
    pub entity_kind: SemanticEntityKind,
    pub stratum: CausalStratum,
    pub entity_id: String,
    pub title: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchored_commit_sha: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CoverageBuckets {
    pub verified_current: Vec<CoverageTargetItem>,
    pub asserted_unproven: Vec<CoverageTargetItem>,
    pub stale_or_drifted: Vec<CoverageTargetItem>,
    pub contradicted_or_counterexampled: Vec<CoverageTargetItem>,
    pub abstained_or_inaccessible: Vec<CoverageTargetItem>,
    pub zero_evidence_blind_spots: Vec<CoverageTargetItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CoverageInquisitionResult {
    /// Unconditionally `true`: Decapod never emits synthetic summary percentages.
    pub synthetic_percentages_omitted: bool,
    pub denominators: CoverageDenominators,
    pub per_stratum_denominators: BTreeMap<String, CoverageDenominators>,
    pub buckets: CoverageBuckets,
    pub unobserved_strata: Vec<String>,
}

pub fn run_coverage_inquisition(
    repo_root: &Path,
    query: &CoverageInquisitionQuery,
) -> Result<(InquisitionReceipt, CoverageInquisitionResult), DecapodError> {
    let started = Instant::now();
    if let Some(sha) = query.target_commit.as_deref() {
        validate_commit_sha(sha, None)?;
    }

    let (snapshot, graph) = project_causal_graph_readonly(
        repo_root,
        &CausalGraphQuery {
            target_commit: query.target_commit.clone(),
            strata: query.strata.clone(),
            entity_kinds: query.entity_kinds.clone(),
            max_nodes: DEFAULT_INQUISITION_MAX_NODES,
            max_edges: DEFAULT_INQUISITION_MAX_EDGES,
            ..Default::default()
        },
    )?;

    let (result, blind_spots, abstentions) = evaluate_coverage_on_graph(&graph, query);
    let bytes_read = serde_json::to_vec(&result).map(|v| v.len()).unwrap_or(0);
    let telemetry = SnapshotBudgetTelemetry::build(
        started,
        graph.nodes.len(),
        graph.edges.len(),
        graph.nodes.len() + graph.edges.len(),
        bytes_read,
        DEFAULT_INQUISITION_MAX_NODES,
        DEFAULT_INQUISITION_MAX_EDGES,
        snapshot.sqlite_revision.query_only_enforced,
    );

    let receipt = finalize_inquisition_receipt(
        InquisitionKind::Coverage,
        query,
        &result,
        &snapshot,
        graph.revision_anchor,
        result.denominators.observed,
        Some(graph.nodes.len()),
        graph.truncated_nodes || graph.truncated_edges || graph.source_truncated,
        telemetry,
        blind_spots,
        abstentions,
    )?;

    Ok((receipt, result))
}

pub(crate) fn evaluate_coverage_on_graph(
    graph: &CausalGraph,
    query: &CoverageInquisitionQuery,
) -> (
    CoverageInquisitionResult,
    Vec<InquisitionBlindSpot>,
    Vec<InquisitionAbstention>,
) {
    let expected_commit = query
        .target_commit
        .as_deref()
        .or(graph.revision_anchor.commit_sha.as_deref());

    // Index verification & refutation edges per node
    let mut verified_by_edges: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut refuted_by_edges: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for edge in &graph.edges {
        match edge.edge_kind {
            CausalEdgeKind::VerifiedBy => {
                verified_by_edges
                    .entry(edge.from_node_id.as_str())
                    .or_default()
                    .push(edge.to_node_id.as_str());
            }
            CausalEdgeKind::Refutes => {
                refuted_by_edges
                    .entry(edge.from_node_id.as_str())
                    .or_default()
                    .push(edge.to_node_id.as_str());
            }
            _ => {}
        }
    }

    let node_by_id: BTreeMap<&str, _> = graph
        .nodes
        .iter()
        .map(|n| (n.node_id.as_str(), n))
        .collect();

    let scope_filters: Vec<String> = query
        .scope_paths
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    let mut buckets = CoverageBuckets::default();
    let mut totals = CoverageDenominators::default();
    let mut per_stratum: BTreeMap<String, CoverageDenominators> = CausalStratum::ALL
        .iter()
        .map(|s| (s.as_str().to_string(), CoverageDenominators::default()))
        .collect();

    let mut observed_strata = BTreeSet::new();

    for node in &graph.nodes {
        if !scope_filters.is_empty()
            && !scope_filters
                .iter()
                .any(|p| node.entity_id.contains(p) || node.title.contains(p))
        {
            continue;
        }

        let stratum_key = node.stratum.as_str().to_string();
        observed_strata.insert(node.stratum);
        totals.observed += 1;
        let s_denom = per_stratum.entry(stratum_key).or_default();
        s_denom.observed += 1;

        let status_lc = node.status.to_ascii_lowercase();
        let has_refutation = refuted_by_edges.contains_key(node.node_id.as_str())
            || node.entity_kind == SemanticEntityKind::Counterexample
            || matches!(
                status_lc.as_str(),
                "failed" | "fail" | "refuted" | "contradicted" | "disputed" | "drifted"
            );

        let verifying_nodes = verified_by_edges
            .get(node.node_id.as_str())
            .cloned()
            .unwrap_or_default();
        let has_current_proof_edge = verifying_nodes.iter().any(|vnid| {
            node_by_id.get(vnid).is_some_and(|vn| {
                let vst = vn.status.to_ascii_lowercase();
                let passed = matches!(vst.as_str(), "pass" | "passed" | "verified" | "met" | "ok");
                let same_sha = match (expected_commit, vn.revision_anchor.commit_sha.as_deref()) {
                    (Some(exp), Some(got)) => exp == got,
                    _ => false,
                };
                passed && same_sha
            })
        });
        let has_stale_proof_edge = !verifying_nodes.is_empty() && !has_current_proof_edge;

        let commit_mismatch = match (expected_commit, node.revision_anchor.commit_sha.as_deref()) {
            (Some(exp), Some(got)) if node.entity_kind == SemanticEntityKind::ProofEvent => {
                exp != got
            }
            _ => false,
        };

        let make_item = |reason: &str| CoverageTargetItem {
            node_id: node.node_id.clone(),
            entity_kind: node.entity_kind,
            stratum: node.stratum,
            entity_id: node.entity_id.clone(),
            title: node.title.clone(),
            reason: reason.to_string(),
            anchored_commit_sha: node.revision_anchor.commit_sha.clone(),
        };

        if !node.revision_anchor.is_anchored() {
            buckets
                .abstained_or_inaccessible
                .push(make_item("unanchored_sha: commit provenance unavailable"));
            totals.abstained += 1;
            s_denom.abstained += 1;
        } else if has_refutation {
            buckets.contradicted_or_counterexampled.push(make_item(
                "refuted, failed, or counterexampled in current snapshot",
            ));
            totals.contradicted += 1;
            s_denom.contradicted += 1;
        } else if commit_mismatch
            || has_stale_proof_edge
            || matches!(status_lc.as_str(), "stale" | "expired" | "superseded")
        {
            buckets.stale_or_drifted.push(make_item(
                "evidence bound to older revision or marked stale/superseded",
            ));
            totals.stale += 1;
            s_denom.stale += 1;
        } else if has_current_proof_edge
            || (node.entity_kind == SemanticEntityKind::ProofEvent
                && matches!(
                    status_lc.as_str(),
                    "pass" | "passed" | "verified" | "met" | "ok"
                )
                && !commit_mismatch)
            || matches!(status_lc.as_str(), "verified" | "met" | "supported")
        {
            buckets.verified_current.push(make_item(
                "backed by current revision-matched proof evidence",
            ));
            totals.verified += 1;
            s_denom.verified += 1;
        } else if matches!(
            node.entity_kind,
            SemanticEntityKind::Requirement
                | SemanticEntityKind::SourceFile
                | SemanticEntityKind::Environment
                | SemanticEntityKind::IacUnit
        ) && verifying_nodes.is_empty()
        {
            buckets.zero_evidence_blind_spots.push(make_item(
                "declared target has zero linked proof or verification evidence",
            ));
            totals.missing += 1;
            totals.unobserved += 1;
            s_denom.missing += 1;
            s_denom.unobserved += 1;
        } else {
            buckets.asserted_unproven.push(make_item(
                "recorded assertion or work item without current revision proof",
            ));
            totals.asserted_unproven += 1;
            s_denom.asserted_unproven += 1;
        }
    }

    // Track strata that had ZERO observed entities as explicit unobserved strata
    let mut unobserved_strata = Vec::new();
    let requested_strata: Vec<CausalStratum> = if query.strata.is_empty() {
        CausalStratum::ALL.to_vec()
    } else {
        query.strata.clone()
    };
    for stratum in requested_strata {
        if !observed_strata.contains(&stratum) {
            unobserved_strata.push(stratum.as_str().to_string());
            totals.unobserved += 1;
            if let Some(sd) = per_stratum.get_mut(stratum.as_str()) {
                sd.unobserved += 1;
            }
        }
    }

    buckets.verified_current.sort();
    buckets.asserted_unproven.sort();
    buckets.stale_or_drifted.sort();
    buckets.contradicted_or_counterexampled.sort();
    buckets.abstained_or_inaccessible.sort();
    buckets.zero_evidence_blind_spots.sort();

    let mut blind_spots = Vec::new();
    let mut abstentions = Vec::new();

    if !unobserved_strata.is_empty() {
        blind_spots.push(InquisitionBlindSpot {
            code: "UNOBSERVED_CAUSAL_STRATA".to_string(),
            scope: "strata".to_string(),
            detail: format!(
                "{} causal stratum(s) have zero observed entities: {}",
                unobserved_strata.len(),
                unobserved_strata.join(", ")
            ),
        });
    }
    if totals.observed == 0 || totals.unobserved > 0 {
        abstentions.push(InquisitionAbstention {
            code: "COVERAGE_DENOMINATOR_ZERO_OR_UNOBSERVED".to_string(),
            subject: if totals.observed == 0 {
                "all_targets".to_string()
            } else {
                unobserved_strata.join(", ")
            },
            reason: format!(
                "Observed denominator is {} with {} unobserved item(s)/strata; synthetic summary percentages are withheld.",
                totals.observed, totals.unobserved
            ),
            recommended_verification_step:
                "Record claims, proofs, or ingest SDLC observations before claiming cross-stratum coverage."
                    .to_string(),
        });
    }

    let result = CoverageInquisitionResult {
        synthetic_percentages_omitted: true,
        denominators: totals,
        per_stratum_denominators: per_stratum,
        buckets,
        unobserved_strata,
    };

    (result, blind_spots, abstentions)
}
