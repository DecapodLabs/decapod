//! `inquisition.impact`: Bounded multi-hop blast-radius interrogation across
//! specs, requirements, claims, proof gates, IaC stacks, environments, and SLOs
//! (`DecapodLabs/decapod#2447`).
//!
//! Epistemic honesty invariant:
//! - Never claims "zero impact" when changed files lack structural mappings
//!   (`unmapped_changed_paths`) or when external structural/IaC observations
//!   are absent (`STRUCTURAL_OBSERVATION_ABSENT`).

use crate::core::causal_graph::{
    CausalGraphQuery, CausalNode, project_causal_graph_readonly, validate_commit_sha,
};
use crate::core::error::DecapodError;
use crate::core::evidence_query::{CausalStratum, SemanticEntityKind};
use crate::core::inquisition::{
    DEFAULT_INQUISITION_MAX_EDGES, DEFAULT_INQUISITION_MAX_NODES, InquisitionAbstention,
    InquisitionBlindSpot, InquisitionKind, InquisitionReceipt, SnapshotBudgetTelemetry,
    finalize_inquisition_receipt,
};
use crate::core::observability_projections::snapshot::run_git_stdout_trimmed;
#[cfg(feature = "legacy-bundled-plugins")]
use crate::plugins::selective_test::map_path_to_selective_tests;

#[cfg(not(feature = "legacy-bundled-plugins"))]
fn map_path_to_selective_tests(path: &str) -> Vec<String> {
    match path {
        "src/decapod/core/todo.rs" => vec!["todo_enforcement".into(), "todo_rebuild_compat".into()],
        "src/decapod/core/validate.rs" | "src/decapod/core/gatekeeper.rs" => vec![
            "validate_termination".into(),
            "validate_optional_artifact_gates".into(),
        ],
        "src/decapod/core/workspace.rs" => vec!["workspace_interlock".into()],
        "src/decapod/core/workunit.rs" => {
            vec!["workunit_cli".into(), "workunit_publish_gate".into()]
        }
        "src/decapod/core/obligation.rs" => vec!["obligation".into()],
        "src/decapod/core/rpc.rs" => vec!["agent_rpc_suite".into()],
        "src/decapod/core/migration.rs" => vec!["core_tests".into()],
        "src/decapod/lib.rs" => vec![
            "entrypoint_correctness".into(),
            "init_config_behavior".into(),
        ],
        "src/decapod/cli.rs" => vec!["cli_contract_enforcement".into()],
        s if s.starts_with("src/decapod/plugins/") => s
            .strip_prefix("src/decapod/plugins/")
            .map(|rest| format!("plugins_{}_tests", rest.strip_suffix(".rs").unwrap_or(rest)))
            .into_iter()
            .collect(),
        s if s.ends_with(".sql") => vec!["core_tests".into()],
        _ => Vec::new(),
    }
}
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;
use std::time::Instant;

pub const DEFAULT_IMPACT_MAX_HOPS: usize = 2;
pub const HARD_IMPACT_MAX_HOPS: usize = 4;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImpactInquisitionQuery {
    /// Target commits, repository paths, symbols, components, IaC units, or entity IDs.
    #[serde(default)]
    pub targets: Vec<String>,
    /// Optional base Git ref/SHA for `base..head` diff expansion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_ref: Option<String>,
    /// Optional head Git ref/SHA for `base..head` diff expansion (defaults to `HEAD` when `base_ref` is given).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_ref: Option<String>,
    #[serde(default = "default_impact_max_hops")]
    pub max_hops: usize,
    #[serde(default = "default_max_nodes")]
    pub max_nodes: usize,
    #[serde(default = "default_max_edges")]
    pub max_edges: usize,
}

fn default_impact_max_hops() -> usize {
    DEFAULT_IMPACT_MAX_HOPS
}

fn default_max_nodes() -> usize {
    DEFAULT_INQUISITION_MAX_NODES
}

fn default_max_edges() -> usize {
    DEFAULT_INQUISITION_MAX_EDGES
}

impl Default for ImpactInquisitionQuery {
    fn default() -> Self {
        Self {
            targets: Vec::new(),
            base_ref: None,
            head_ref: None,
            max_hops: DEFAULT_IMPACT_MAX_HOPS,
            max_nodes: DEFAULT_INQUISITION_MAX_NODES,
            max_edges: DEFAULT_INQUISITION_MAX_EDGES,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct ImpactedEntity {
    pub node_id: String,
    pub entity_kind: SemanticEntityKind,
    pub stratum: CausalStratum,
    pub entity_id: String,
    pub title: String,
    pub hop_distance: usize,
    pub via_edge_kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BlastRadiusRing {
    pub ring_distance: usize,
    pub entities: Vec<ImpactedEntity>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImpactInquisitionResult {
    pub resolved_targets: Vec<String>,
    pub diff_changed_paths: Vec<String>,
    pub rings: Vec<BlastRadiusRing>,
    pub affected_specs: Vec<String>,
    pub affected_requirements: Vec<String>,
    pub affected_claims: Vec<String>,
    pub affected_proof_gates: Vec<String>,
    pub affected_iac_units: Vec<String>,
    pub affected_environments: Vec<String>,
    pub affected_slos: Vec<String>,
    /// Changed or requested paths with zero structural/spec/claim/test mappings.
    pub unmapped_changed_paths: Vec<String>,
    /// Strictly `false` whenever any path is unmapped or structural observations are absent.
    pub zero_impact_proven: bool,
    pub structural_observation_present: bool,
}

fn looks_like_repo_path(target: &str) -> bool {
    let t = target.trim();
    !t.is_empty()
        && (t.contains('/')
            || t.ends_with(".rs")
            || t.ends_with(".md")
            || t.ends_with(".toml")
            || t.ends_with(".tf")
            || t.ends_with(".yaml")
            || t.ends_with(".yml")
            || t.ends_with(".json"))
}

fn resolve_diff_paths_readonly(
    repo_root: &Path,
    base_ref: Option<&str>,
    head_ref: Option<&str>,
) -> Vec<String> {
    let Some(base) = base_ref.map(str::trim).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    let head = head_ref
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("HEAD");
    let range = format!("{base}..{head}");
    let Some(stdout) = run_git_stdout_trimmed(repo_root, &["diff", "--name-only", &range]) else {
        return Vec::new();
    };
    let mut paths: Vec<String> = stdout
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

pub fn run_impact_inquisition(
    repo_root: &Path,
    query: &ImpactInquisitionQuery,
) -> Result<(InquisitionReceipt, ImpactInquisitionResult), DecapodError> {
    let started = Instant::now();
    let max_hops = query.max_hops.clamp(1, HARD_IMPACT_MAX_HOPS);
    let max_nodes = query.max_nodes.clamp(1, 2_048);
    let max_edges = query.max_edges.clamp(1, 4_096);

    // Reject obviously malformed commit-like targets explicitly if passed as commit:<sha>
    for t in &query.targets {
        if let Some(raw_sha) = t.strip_prefix("commit:") {
            validate_commit_sha(raw_sha, None)?;
        }
    }

    let (snapshot, graph) = project_causal_graph_readonly(
        repo_root,
        &CausalGraphQuery {
            max_nodes,
            max_edges,
            ..Default::default()
        },
    )?;

    let diff_changed_paths = resolve_diff_paths_readonly(
        repo_root,
        query.base_ref.as_deref(),
        query.head_ref.as_deref(),
    );

    let mut target_set: BTreeSet<String> = query
        .targets
        .iter()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .collect();
    for p in &diff_changed_paths {
        target_set.insert(p.clone());
    }
    // If no explicit targets or diff were supplied, default to currently modified live workspace files or HEAD commit.
    if target_set.is_empty() {
        for node in &graph.nodes {
            if node.entity_kind == SemanticEntityKind::SourceFile {
                target_set.insert(node.entity_id.clone());
            }
        }
        if target_set.is_empty()
            && let Some(head_sha) = graph.revision_anchor.commit_sha.as_deref()
        {
            target_set.insert(head_sha.to_string());
        }
    }
    let resolved_targets: Vec<String> = target_set.iter().cloned().collect();

    let node_by_id: BTreeMap<&str, &CausalNode> = graph
        .nodes
        .iter()
        .map(|n| (n.node_id.as_str(), n))
        .collect();

    // Build undirected adjacency over directed causal edges for deterministic blast-radius traversal.
    let mut adj: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    for edge in &graph.edges {
        adj.entry(edge.from_node_id.as_str())
            .or_default()
            .push((edge.to_node_id.as_str(), edge.edge_kind.as_str()));
        adj.entry(edge.to_node_id.as_str())
            .or_default()
            .push((edge.from_node_id.as_str(), edge.edge_kind.as_str()));
    }
    for neighbors in adj.values_mut() {
        neighbors.sort();
        neighbors.dedup();
    }

    // Match seed nodes from targets
    let mut seed_node_ids: BTreeSet<String> = BTreeSet::new();
    let mut target_matched: BTreeMap<String, bool> = resolved_targets
        .iter()
        .map(|t| (t.clone(), false))
        .collect();

    for target in &resolved_targets {
        let stripped = target
            .strip_prefix("commit:")
            .or_else(|| target.strip_prefix("file:"))
            .or_else(|| target.strip_prefix("symbol:"))
            .or_else(|| target.strip_prefix("entity:"))
            .unwrap_or(target);
        for node in &graph.nodes {
            if node.node_id == *target
                || node.entity_id == *target
                || node.entity_id == stripped
                || (node.entity_kind == SemanticEntityKind::Component
                    && (node.entity_id.contains(stripped) || stripped.contains(&node.entity_id)))
            {
                seed_node_ids.insert(node.node_id.clone());
                target_matched.insert(target.clone(), true);
            }
        }
    }

    // Deterministic multi-hop BFS into blast-radius rings
    let mut visited: BTreeMap<String, (usize, String)> = BTreeMap::new();
    let mut queue: VecDeque<(String, usize)> = VecDeque::new();
    for seed in &seed_node_ids {
        visited.insert(seed.clone(), (0, "seed_target".to_string()));
        queue.push_back((seed.clone(), 0));
    }

    let mut edges_traversed = 0usize;
    while let Some((curr_id, depth)) = queue.pop_front() {
        if depth >= max_hops || visited.len() >= max_nodes {
            continue;
        }
        if let Some(neighbors) = adj.get(curr_id.as_str()) {
            for &(next_id, edge_kind) in neighbors {
                edges_traversed += 1;
                if edges_traversed > max_edges {
                    break;
                }
                if !visited.contains_key(next_id) && visited.len() < max_nodes {
                    visited.insert(next_id.to_string(), (depth + 1, edge_kind.to_string()));
                    queue.push_back((next_id.to_string(), depth + 1));
                }
            }
        }
    }

    let mut ring_map: BTreeMap<usize, Vec<ImpactedEntity>> = BTreeMap::new();
    let mut affected_specs = BTreeSet::new();
    let mut affected_requirements = BTreeSet::new();
    let mut affected_claims = BTreeSet::new();
    let mut affected_proof_gates = BTreeSet::new();
    let mut affected_iac_units = BTreeSet::new();
    let mut affected_environments = BTreeSet::new();
    let mut affected_slos = BTreeSet::new();

    for (nid, (dist, via)) in &visited {
        if let Some(node) = node_by_id.get(nid.as_str()) {
            let item = ImpactedEntity {
                node_id: node.node_id.clone(),
                entity_kind: node.entity_kind,
                stratum: node.stratum,
                entity_id: node.entity_id.clone(),
                title: node.title.clone(),
                hop_distance: *dist,
                via_edge_kind: via.clone(),
            };
            ring_map.entry(*dist).or_default().push(item);

            match node.entity_kind {
                SemanticEntityKind::SpecDocument => {
                    affected_specs.insert(node.entity_id.clone());
                }
                SemanticEntityKind::Requirement => {
                    affected_requirements.insert(node.entity_id.clone());
                }
                SemanticEntityKind::HealthClaim => {
                    affected_claims.insert(node.entity_id.clone());
                }
                SemanticEntityKind::ProofEvent => {
                    affected_proof_gates.insert(node.entity_id.clone());
                }
                SemanticEntityKind::IacUnit => {
                    affected_iac_units.insert(node.entity_id.clone());
                }
                SemanticEntityKind::Environment | SemanticEntityKind::Rollout => {
                    affected_environments.insert(node.entity_id.clone());
                }
                SemanticEntityKind::RuntimeSignal | SemanticEntityKind::Incident => {
                    affected_slos.insert(node.entity_id.clone());
                }
                _ => {}
            }
        }
    }

    // Selective-test proof-gate mapping for all path targets & diff paths
    let mut unmapped_changed_paths = BTreeSet::new();
    let mut path_candidates: BTreeSet<String> = diff_changed_paths.iter().cloned().collect();
    for t in &resolved_targets {
        if looks_like_repo_path(t) {
            path_candidates.insert(t.clone());
        }
    }
    for path in &path_candidates {
        let selective_tests = map_path_to_selective_tests(path);
        let has_selective = !selective_tests.is_empty();
        for test_target in selective_tests {
            affected_proof_gates.insert(format!("selective_test:{test_target}"));
        }
        let has_graph_edge = graph.nodes.iter().any(|n| {
            n.entity_kind == SemanticEntityKind::SourceFile
                && n.entity_id == *path
                && graph
                    .edges
                    .iter()
                    .any(|e| e.from_node_id == n.node_id || e.to_node_id == n.node_id)
        });
        if !has_selective && !has_graph_edge {
            unmapped_changed_paths.insert(path.clone());
        }
    }
    for (target, matched) in &target_matched {
        if !*matched && !looks_like_repo_path(target) {
            unmapped_changed_paths.insert(target.clone());
        }
    }

    let structural_observation_present = graph.nodes.iter().any(|n| {
        matches!(
            n.entity_kind,
            SemanticEntityKind::IacUnit
                | SemanticEntityKind::CiRun
                | SemanticEntityKind::BuildArtifact
                | SemanticEntityKind::Environment
                | SemanticEntityKind::Rollout
        ) || (n.entity_kind == SemanticEntityKind::Component
            && n.attributes.contains_key("extension_id"))
    });

    let mut blind_spots = Vec::new();
    let mut abstentions = Vec::new();

    if !structural_observation_present {
        blind_spots.push(InquisitionBlindSpot {
            code: "STRUCTURAL_OBSERVATION_ABSENT".to_string(),
            scope: "repository".to_string(),
            detail: "No external structural symbol/AST, IaC, or deployment-topology observations are ingested for this snapshot; cross-service and runtime blast radius is unobserved.".to_string(),
        });
    }
    if !unmapped_changed_paths.is_empty() {
        let joined: Vec<String> = unmapped_changed_paths.iter().cloned().collect();
        blind_spots.push(InquisitionBlindSpot {
            code: "UNMAPPED_CHANGED_PATHS".to_string(),
            scope: "paths".to_string(),
            detail: format!(
                "{} target/changed path(s) have no mapped spec, claim, structural, or selective-test edges: {}",
                joined.len(),
                joined.join(", ")
            ),
        });
        abstentions.push(InquisitionAbstention {
            code: "ZERO_IMPACT_NOT_PROVEN".to_string(),
            subject: joined.join(", "),
            reason: "Unmapped or structurally unobserved paths prevent certifying zero blast radius."
                .to_string(),
            recommended_verification_step:
                "Ingest structural/IaC observations via `decapod observe ingest` or bind path coverage in living specs and proof gates."
                    .to_string(),
        });
    }
    if !graph.revision_anchor.is_anchored() {
        blind_spots.push(InquisitionBlindSpot {
            code: "UNANCHORED_SHA".to_string(),
            scope: "git_head".to_string(),
            detail: "HEAD revision lacks a verified SHA-1 or SHA-256 commit anchor.".to_string(),
        });
    }

    for entities in ring_map.values_mut() {
        entities.sort();
    }
    let rings: Vec<BlastRadiusRing> = ring_map
        .into_iter()
        .map(|(ring_distance, entities)| BlastRadiusRing {
            ring_distance,
            entities,
        })
        .collect();

    let total_impacted: usize = rings.iter().map(|r| r.entities.len()).sum();
    let zero_impact_proven = false; // Read-only blast radius with finite observations never certifies absolute zero impact.

    let result = ImpactInquisitionResult {
        resolved_targets,
        diff_changed_paths,
        rings,
        affected_specs: affected_specs.into_iter().collect(),
        affected_requirements: affected_requirements.into_iter().collect(),
        affected_claims: affected_claims.into_iter().collect(),
        affected_proof_gates: affected_proof_gates.into_iter().collect(),
        affected_iac_units: affected_iac_units.into_iter().collect(),
        affected_environments: affected_environments.into_iter().collect(),
        affected_slos: affected_slos.into_iter().collect(),
        unmapped_changed_paths: unmapped_changed_paths.into_iter().collect(),
        zero_impact_proven,
        structural_observation_present,
    };

    let bytes_read = serde_json::to_vec(&result).map(|v| v.len()).unwrap_or(0);
    let telemetry = SnapshotBudgetTelemetry::build(
        started,
        visited.len(),
        edges_traversed,
        graph.nodes.len() + graph.edges.len(),
        bytes_read,
        max_nodes,
        max_edges,
        snapshot.sqlite_revision.query_only_enforced,
    );

    let receipt = finalize_inquisition_receipt(
        InquisitionKind::Impact,
        query,
        &result,
        &snapshot,
        graph.revision_anchor,
        total_impacted,
        Some(graph.nodes.len()),
        graph.truncated_nodes || graph.truncated_edges,
        telemetry,
        blind_spots,
        abstentions,
    )?;

    Ok((receipt, result))
}
