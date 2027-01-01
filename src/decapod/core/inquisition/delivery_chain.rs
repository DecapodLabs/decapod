//! `inquisition.delivery_chain`: Traces the 8-link end-to-end custody chain
//! (`Intent -> Decision/Approval -> Living Spec -> Commit/Branch/Tag ->
//! Validation/Proof -> CI/SLSA/SBOM -> IaC Plan/Drift -> Deployed Env/Rollout/SLO`),
//! grading every link independently and deterministically pinning
//! `first_broken_link` whenever any link is missing, stale, unanchored, or
//! mismatched (`DecapodLabs/decapod#2447`).

use crate::core::causal_graph::{
    CausalGraph, CausalGraphQuery, project_causal_graph_readonly, validate_commit_sha,
};
use crate::core::error::DecapodError;
use crate::core::evidence_query::SemanticEntityKind;
use crate::core::inquisition::{
    DEFAULT_INQUISITION_MAX_EDGES, DEFAULT_INQUISITION_MAX_NODES, InquisitionAbstention,
    InquisitionBlindSpot, InquisitionKind, InquisitionReceipt, SnapshotBudgetTelemetry,
    finalize_inquisition_receipt,
};
use crate::core::observability_projections::snapshot::load_raw_governance_json_readonly;
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use std::path::Path;
use std::time::Instant;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeliveryChainInquisitionQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryLinkKind {
    Intent,
    DecisionApproval,
    LivingSpec,
    CommitAnchor,
    ValidationProof,
    CiProvenance,
    IacState,
    DeployedRuntime,
}

impl DeliveryLinkKind {
    pub const ALL_ORDERED: [Self; 8] = [
        Self::Intent,
        Self::DecisionApproval,
        Self::LivingSpec,
        Self::CommitAnchor,
        Self::ValidationProof,
        Self::CiProvenance,
        Self::IacState,
        Self::DeployedRuntime,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Intent => "intent",
            Self::DecisionApproval => "decision_approval",
            Self::LivingSpec => "living_spec",
            Self::CommitAnchor => "commit_anchor",
            Self::ValidationProof => "validation_proof",
            Self::CiProvenance => "ci_provenance",
            Self::IacState => "iac_state",
            Self::DeployedRuntime => "deployed_runtime",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryLinkStatus {
    VerifiedCurrent,
    PresentUnverified,
    StaleOrMismatched,
    Missing,
    FailedOrDrifted,
    UnanchoredSha,
}

impl DeliveryLinkStatus {
    pub fn is_intact(self) -> bool {
        self == Self::VerifiedCurrent
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeliveryLinkGrade {
    pub link_index: usize,
    pub link_kind: DeliveryLinkKind,
    pub status: DeliveryLinkStatus,
    pub evidence_refs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_anchor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_anchor: Option<String>,
    pub detail: String,
    pub remediation_hint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BrokenLinkPin {
    pub link_index: usize,
    pub link_kind: DeliveryLinkKind,
    pub status: DeliveryLinkStatus,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_anchor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_anchor: Option<String>,
    pub remediation_hint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeliveryChainInquisitionResult {
    pub target_commit: Option<String>,
    pub chain_intact: bool,
    pub synthetic_percentages_omitted: bool,
    pub total_links: usize,
    pub verified_links: usize,
    pub broken_links: usize,
    pub missing_links: usize,
    pub links: Vec<DeliveryLinkGrade>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_broken_link: Option<BrokenLinkPin>,
}

pub fn run_delivery_chain_inquisition(
    repo_root: &Path,
    query: &DeliveryChainInquisitionQuery,
) -> Result<(InquisitionReceipt, DeliveryChainInquisitionResult), DecapodError> {
    let started = Instant::now();
    let validated_target_sha = match query.target_commit.as_deref() {
        Some(raw) => Some(validate_commit_sha(raw, None)?.0),
        None => None,
    };

    let (snapshot, graph) = project_causal_graph_readonly(
        repo_root,
        &CausalGraphQuery {
            target_commit: validated_target_sha.clone(),
            max_nodes: DEFAULT_INQUISITION_MAX_NODES,
            max_edges: DEFAULT_INQUISITION_MAX_EDGES,
            focus_task_id: query.task_id.clone(),
            ..Default::default()
        },
    )?;

    let gov = load_raw_governance_json_readonly(repo_root);
    let (result, blind_spots, abstentions) = evaluate_delivery_chain_on_graph(
        repo_root,
        &graph,
        gov.as_ref(),
        query,
        validated_target_sha,
    );

    let bytes_read = serde_json::to_vec(&result).map(|v| v.len()).unwrap_or(0);
    let telemetry = SnapshotBudgetTelemetry::build(
        started,
        graph.nodes.len(),
        graph.edges.len(),
        graph.nodes.len() + 8,
        bytes_read,
        DEFAULT_INQUISITION_MAX_NODES,
        DEFAULT_INQUISITION_MAX_EDGES,
        snapshot.sqlite_revision.query_only_enforced,
    );

    let receipt = finalize_inquisition_receipt(
        InquisitionKind::DeliveryChain,
        query,
        &result,
        &snapshot,
        graph.revision_anchor,
        result.links.len(),
        Some(DeliveryLinkKind::ALL_ORDERED.len()),
        graph.truncated_nodes || graph.truncated_edges || graph.source_truncated,
        telemetry,
        blind_spots,
        abstentions,
    )?;

    Ok((receipt, result))
}

pub(crate) fn evaluate_delivery_chain_on_graph(
    repo_root: &Path,
    graph: &CausalGraph,
    gov: Option<&JsonValue>,
    query: &DeliveryChainInquisitionQuery,
    validated_target_sha: Option<String>,
) -> (
    DeliveryChainInquisitionResult,
    Vec<InquisitionBlindSpot>,
    Vec<InquisitionAbstention>,
) {
    let expected_sha = validated_target_sha.or_else(|| graph.revision_anchor.commit_sha.clone());

    let mut links = Vec::with_capacity(8);

    // Link 1: Intent (governance intent + optional task_id binding)
    let intent_nodes: Vec<_> = graph
        .nodes
        .iter()
        .filter(|n| n.entity_kind == SemanticEntityKind::Intent)
        .collect();
    let task_nodes: Vec<_> = graph
        .nodes
        .iter()
        .filter(|n| n.entity_kind == SemanticEntityKind::Task)
        .filter(|n| {
            query
                .task_id
                .as_deref()
                .is_none_or(|tid| n.entity_id == tid)
        })
        .collect();
    let link1 = if !intent_nodes.is_empty() && (query.task_id.is_none() || !task_nodes.is_empty()) {
        let mut refs: Vec<String> = intent_nodes.iter().map(|n| n.node_id.clone()).collect();
        refs.extend(task_nodes.iter().take(4).map(|n| n.node_id.clone()));
        DeliveryLinkGrade {
            link_index: 1,
            link_kind: DeliveryLinkKind::Intent,
            status: DeliveryLinkStatus::VerifiedCurrent,
            evidence_refs: refs,
            expected_anchor: expected_sha.clone(),
            observed_anchor: expected_sha.clone(),
            detail: format!(
                "{} intent record(s) and {} matching task custody record(s) observed.",
                intent_nodes.len(),
                task_nodes.len()
            ),
            remediation_hint: "None".to_string(),
        }
    } else {
        DeliveryLinkGrade {
            link_index: 1,
            link_kind: DeliveryLinkKind::Intent,
            status: DeliveryLinkStatus::Missing,
            evidence_refs: Vec::new(),
            expected_anchor: expected_sha.clone(),
            observed_anchor: None,
            detail: "Missing governed intent record or requested task custody binding.".to_string(),
            remediation_hint:
                "Claim a Decapod todo and initialize governed intent in `.decapod/governance.json`."
                    .to_string(),
        }
    };
    links.push(link1);

    // Link 2: Decision / Approval (approved plan state or recorded material decisions)
    let plan_state = gov
        .as_ref()
        .and_then(|g| g.pointer("/sections/plan/state"))
        .and_then(JsonValue::as_str);
    let decision_nodes: Vec<_> = graph
        .nodes
        .iter()
        .filter(|n| n.entity_kind == SemanticEntityKind::Decision)
        .collect();
    let link2 = match plan_state {
        Some("APPROVED" | "EXECUTING" | "DONE") => {
            let mut refs = vec![format!(
                ".decapod/governance.json#/sections/plan ({})",
                plan_state.unwrap_or_default()
            )];
            refs.extend(decision_nodes.iter().take(4).map(|n| n.node_id.clone()));
            DeliveryLinkGrade {
                link_index: 2,
                link_kind: DeliveryLinkKind::DecisionApproval,
                status: DeliveryLinkStatus::VerifiedCurrent,
                evidence_refs: refs,
                expected_anchor: expected_sha.clone(),
                observed_anchor: expected_sha.clone(),
                detail: format!(
                    "Governed plan state is {} with {} recorded decision(s).",
                    plan_state.unwrap_or_default(),
                    decision_nodes.len()
                ),
                remediation_hint: "None".to_string(),
            }
        }
        Some(other) => DeliveryLinkGrade {
            link_index: 2,
            link_kind: DeliveryLinkKind::DecisionApproval,
            status: DeliveryLinkStatus::PresentUnverified,
            evidence_refs: vec![format!(".decapod/governance.json#/sections/plan ({other})")],
            expected_anchor: expected_sha.clone(),
            observed_anchor: expected_sha.clone(),
            detail: format!("Governed plan is in '{other}' state (not yet APPROVED)."),
            remediation_hint: "Review plan and run `decapod govern plan approve`.".to_string(),
        },
        None if !decision_nodes.is_empty() => DeliveryLinkGrade {
            link_index: 2,
            link_kind: DeliveryLinkKind::DecisionApproval,
            status: DeliveryLinkStatus::PresentUnverified,
            evidence_refs: decision_nodes
                .iter()
                .take(4)
                .map(|n| n.node_id.clone())
                .collect(),
            expected_anchor: expected_sha.clone(),
            observed_anchor: expected_sha.clone(),
            detail: "Decisions exist, but governed plan approval state is absent.".to_string(),
            remediation_hint: "Initialize and approve `.decapod/governance.json` plan section."
                .to_string(),
        },
        None => DeliveryLinkGrade {
            link_index: 2,
            link_kind: DeliveryLinkKind::DecisionApproval,
            status: DeliveryLinkStatus::Missing,
            evidence_refs: Vec::new(),
            expected_anchor: expected_sha.clone(),
            observed_anchor: None,
            detail: "Neither governed plan approval nor recorded decisions are present."
                .to_string(),
            remediation_hint: "Run `decapod govern plan approve` or record ADR decisions."
                .to_string(),
        },
    };
    links.push(link2);

    // Link 3: Living Specs (`.decapod/managed/specs/*.md` + `.decapod/managed/.manifest.json`)
    let spec_nodes: Vec<_> = graph
        .nodes
        .iter()
        .filter(|n| n.entity_kind == SemanticEntityKind::SpecDocument)
        .collect();
    let manifest_present = repo_root.join(".decapod/managed/.manifest.json").is_file();
    let link3 = if !spec_nodes.is_empty() && manifest_present {
        DeliveryLinkGrade {
            link_index: 3,
            link_kind: DeliveryLinkKind::LivingSpec,
            status: DeliveryLinkStatus::VerifiedCurrent,
            evidence_refs: spec_nodes
                .iter()
                .take(8)
                .map(|n| n.entity_id.clone())
                .collect(),
            expected_anchor: expected_sha.clone(),
            observed_anchor: expected_sha.clone(),
            detail: format!(
                "{} living spec document(s) and managed manifest present.",
                spec_nodes.len()
            ),
            remediation_hint: "None".to_string(),
        }
    } else if !spec_nodes.is_empty() {
        DeliveryLinkGrade {
            link_index: 3,
            link_kind: DeliveryLinkKind::LivingSpec,
            status: DeliveryLinkStatus::PresentUnverified,
            evidence_refs: spec_nodes
                .iter()
                .take(8)
                .map(|n| n.entity_id.clone())
                .collect(),
            expected_anchor: expected_sha.clone(),
            observed_anchor: expected_sha.clone(),
            detail: "Living specs exist, but `.decapod/managed/.manifest.json` is missing."
                .to_string(),
            remediation_hint: "Run `decapod rpc --op specs.refresh` to refresh spec manifest."
                .to_string(),
        }
    } else {
        DeliveryLinkGrade {
            link_index: 3,
            link_kind: DeliveryLinkKind::LivingSpec,
            status: DeliveryLinkStatus::Missing,
            evidence_refs: Vec::new(),
            expected_anchor: expected_sha.clone(),
            observed_anchor: None,
            detail: "No living spec documents found under `.decapod/managed/specs/`.".to_string(),
            remediation_hint: "Author material living specs under `.decapod/managed/specs/`."
                .to_string(),
        }
    };
    links.push(link3);

    // Link 4: Commit / Branch / Tag Anchor + checkpoint presence
    let checkpoints_count = gov
        .as_ref()
        .and_then(|g| {
            g.pointer("/checkpoints")
                .or_else(|| g.pointer("/change/checkpoints"))
        })
        .and_then(JsonValue::as_array)
        .map(|a| a.len())
        .unwrap_or(0);
    let link4 = if let Some(sha) = expected_sha.as_deref() {
        let matched_commit = graph
            .nodes
            .iter()
            .find(|n| n.entity_kind == SemanticEntityKind::Commit && n.entity_id == sha);
        if matched_commit.is_some() {
            DeliveryLinkGrade {
                link_index: 4,
                link_kind: DeliveryLinkKind::CommitAnchor,
                status: DeliveryLinkStatus::VerifiedCurrent,
                evidence_refs: vec![
                    format!("commit:{sha}"),
                    format!("checkpoints:{checkpoints_count}"),
                ],
                expected_anchor: Some(sha.to_string()),
                observed_anchor: Some(sha.to_string()),
                detail: format!(
                    "Commit {} anchored ({:?}) on branch {:?} with {} governance checkpoint(s).",
                    &sha[..sha.len().min(12)],
                    graph.revision_anchor.hash_alg,
                    graph.revision_anchor.branch,
                    checkpoints_count
                ),
                remediation_hint: "None".to_string(),
            }
        } else {
            DeliveryLinkGrade {
                link_index: 4,
                link_kind: DeliveryLinkKind::CommitAnchor,
                status: DeliveryLinkStatus::StaleOrMismatched,
                evidence_refs: Vec::new(),
                expected_anchor: Some(sha.to_string()),
                observed_anchor: graph.revision_anchor.commit_sha.clone(),
                detail: format!(
                    "Target commit {sha} was not found in the projected repository commit window."
                ),
                remediation_hint: "Fetch or checkout the exact target commit before re-evaluating."
                    .to_string(),
            }
        }
    } else {
        DeliveryLinkGrade {
            link_index: 4,
            link_kind: DeliveryLinkKind::CommitAnchor,
            status: DeliveryLinkStatus::UnanchoredSha,
            evidence_refs: Vec::new(),
            expected_anchor: None,
            observed_anchor: None,
            detail: "unanchored_sha: no verified SHA-1 or SHA-256 commit anchor available."
                .to_string(),
            remediation_hint:
                "Commit changes in an isolated worktree to establish an immutable commit anchor."
                    .to_string(),
        }
    };
    links.push(link4);

    // Link 5: Validation / Proof (exact commit-bound validation receipt or passed proof event)
    let val_section = gov.as_ref().and_then(|g| g.pointer("/sections/validation"));
    let proof_nodes: Vec<_> = graph
        .nodes
        .iter()
        .filter(|n| n.entity_kind == SemanticEntityKind::ProofEvent)
        .collect();
    let link5 = if let Some(val) = val_section {
        let val_status = val
            .get("status")
            .and_then(JsonValue::as_str)
            .unwrap_or("unknown");
        let val_sha = val
            .get("git_revision")
            .or_else(|| val.get("commit_sha"))
            .or_else(|| val.get("candidate_sha"))
            .and_then(JsonValue::as_str)
            .map(str::to_string);
        let pub_ready = val
            .get("publication_ready")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false);
        if (val_status.eq_ignore_ascii_case("pass")
            || val_status.eq_ignore_ascii_case("passed")
            || val_status.eq_ignore_ascii_case("ok")
            || pub_ready)
            && expected_sha.is_some()
            && val_sha == expected_sha
        {
            DeliveryLinkGrade {
                link_index: 5,
                link_kind: DeliveryLinkKind::ValidationProof,
                status: DeliveryLinkStatus::VerifiedCurrent,
                evidence_refs: vec![".decapod/governance.json#/sections/validation".to_string()],
                expected_anchor: expected_sha.clone(),
                observed_anchor: val_sha,
                detail: format!(
                    "Validation receipt passed for exact commit anchor ({val_status})."
                ),
                remediation_hint: "None".to_string(),
            }
        } else if val_status.eq_ignore_ascii_case("fail")
            || val_status.eq_ignore_ascii_case("failed")
        {
            DeliveryLinkGrade {
                link_index: 5,
                link_kind: DeliveryLinkKind::ValidationProof,
                status: DeliveryLinkStatus::FailedOrDrifted,
                evidence_refs: vec![".decapod/governance.json#/sections/validation".to_string()],
                expected_anchor: expected_sha.clone(),
                observed_anchor: val_sha,
                detail: format!("Validation receipt recorded failure status '{val_status}'."),
                remediation_hint: "Repair validation failures and rerun `decapod validate`."
                    .to_string(),
            }
        } else if val_sha.is_some() && val_sha != expected_sha {
            DeliveryLinkGrade {
                link_index: 5,
                link_kind: DeliveryLinkKind::ValidationProof,
                status: DeliveryLinkStatus::StaleOrMismatched,
                evidence_refs: vec![".decapod/governance.json#/sections/validation".to_string()],
                expected_anchor: expected_sha.clone(),
                observed_anchor: val_sha,
                detail: "Validation receipt is bound to a different commit SHA than target HEAD."
                    .to_string(),
                remediation_hint: "Rerun `decapod validate` on the exact current commit."
                    .to_string(),
            }
        } else {
            DeliveryLinkGrade {
                link_index: 5,
                link_kind: DeliveryLinkKind::ValidationProof,
                status: DeliveryLinkStatus::PresentUnverified,
                evidence_refs: vec![".decapod/governance.json#/sections/validation".to_string()],
                expected_anchor: expected_sha.clone(),
                observed_anchor: val_sha,
                detail: format!(
                    "Validation section status is '{val_status}'; current commit proof is unverified."
                ),
                remediation_hint: "Run `decapod validate` to produce commit-bound proof."
                    .to_string(),
            }
        }
    } else if let Some(passed_proof) = proof_nodes.iter().find(|n| {
        matches!(
            n.status.to_ascii_lowercase().as_str(),
            "pass" | "passed" | "verified" | "ok"
        ) && expected_sha.is_some()
            && n.revision_anchor.commit_sha == expected_sha
    }) {
        DeliveryLinkGrade {
            link_index: 5,
            link_kind: DeliveryLinkKind::ValidationProof,
            status: DeliveryLinkStatus::VerifiedCurrent,
            evidence_refs: vec![passed_proof.node_id.clone()],
            expected_anchor: expected_sha.clone(),
            observed_anchor: passed_proof.revision_anchor.commit_sha.clone(),
            detail: "Current revision-matched proof event verified.".to_string(),
            remediation_hint: "None".to_string(),
        }
    } else {
        DeliveryLinkGrade {
            link_index: 5,
            link_kind: DeliveryLinkKind::ValidationProof,
            status: DeliveryLinkStatus::Missing,
            evidence_refs: Vec::new(),
            expected_anchor: expected_sha.clone(),
            observed_anchor: None,
            detail: "No commit-bound validation receipt or proof event observed.".to_string(),
            remediation_hint: "Run `decapod validate` against the committed candidate.".to_string(),
        }
    };
    links.push(link5);

    // Helper for external-observation links (Links 6, 7, 8)
    let grade_external_link = |link_index: usize,
                               link_kind: DeliveryLinkKind,
                               kinds: &[SemanticEntityKind],
                               missing_detail: &str,
                               hint: &str|
     -> DeliveryLinkGrade {
        let matching: Vec<_> = graph
            .nodes
            .iter()
            .filter(|n| kinds.contains(&n.entity_kind))
            .filter(|n| {
                if let Some(env_filter) = query.environment.as_deref()
                    && link_kind == DeliveryLinkKind::DeployedRuntime
                {
                    n.entity_id.contains(env_filter)
                        || n.attributes
                            .get("payload")
                            .and_then(|p| p.get("environment"))
                            .and_then(JsonValue::as_str)
                            == Some(env_filter)
                } else {
                    true
                }
            })
            .collect();

        if matching.is_empty() {
            return DeliveryLinkGrade {
                link_index,
                link_kind,
                status: DeliveryLinkStatus::Missing,
                evidence_refs: Vec::new(),
                expected_anchor: expected_sha.clone(),
                observed_anchor: None,
                detail: missing_detail.to_string(),
                remediation_hint: hint.to_string(),
            };
        }

        let refs: Vec<String> = matching.iter().take(6).map(|n| n.node_id.clone()).collect();
        if let Some(failed) = matching.iter().find(|n| {
            matches!(
                n.status.to_ascii_lowercase().as_str(),
                "failed" | "fail" | "drifted" | "unhealthy" | "breached" | "firing" | "degraded"
            )
        }) {
            return DeliveryLinkGrade {
                link_index,
                link_kind,
                status: DeliveryLinkStatus::FailedOrDrifted,
                evidence_refs: refs,
                expected_anchor: expected_sha.clone(),
                observed_anchor: failed.revision_anchor.commit_sha.clone(),
                detail: format!(
                    "Observed adverse status '{}' on '{}'.",
                    failed.status, failed.title
                ),
                remediation_hint: hint.to_string(),
            };
        }
        if matching.iter().all(|n| !n.revision_anchor.is_anchored()) {
            return DeliveryLinkGrade {
                link_index,
                link_kind,
                status: DeliveryLinkStatus::UnanchoredSha,
                evidence_refs: refs,
                expected_anchor: expected_sha.clone(),
                observed_anchor: None,
                detail:
                    "unanchored_sha: observed external records lack verified commit SHA anchoring."
                        .to_string(),
                remediation_hint: hint.to_string(),
            };
        }
        let anchored_matches_target = matching
            .iter()
            .any(|n| expected_sha.is_some() && n.revision_anchor.commit_sha == expected_sha);
        let first_obs_sha = matching
            .iter()
            .find_map(|n| n.revision_anchor.commit_sha.clone());
        if !anchored_matches_target {
            return DeliveryLinkGrade {
                link_index,
                link_kind,
                status: DeliveryLinkStatus::StaleOrMismatched,
                evidence_refs: refs,
                expected_anchor: expected_sha.clone(),
                observed_anchor: first_obs_sha,
                detail:
                    "Observed external records are anchored to a different commit SHA than target."
                        .to_string(),
                remediation_hint: hint.to_string(),
            };
        }
        let all_verified = matching.iter().any(|n| {
            expected_sha.is_some()
                && n.revision_anchor.commit_sha == expected_sha
                && matches!(
                    n.status.to_ascii_lowercase().as_str(),
                    "passed"
                        | "pass"
                        | "verified"
                        | "clean"
                        | "healthy"
                        | "succeeded"
                        | "applied"
                        | "ok"
                )
        });
        DeliveryLinkGrade {
            link_index,
            link_kind,
            status: if all_verified {
                DeliveryLinkStatus::VerifiedCurrent
            } else {
                DeliveryLinkStatus::PresentUnverified
            },
            evidence_refs: refs,
            expected_anchor: expected_sha.clone(),
            observed_anchor: expected_sha.clone(),
            detail: format!(
                "{} revision-matched observation(s) recorded for {}.",
                matching.len(),
                link_kind.as_str()
            ),
            remediation_hint: if all_verified {
                "None".to_string()
            } else {
                hint.to_string()
            },
        }
    };

    // Link 6: CI / SLSA / SBOM provenance
    links.push(grade_external_link(
        6,
        DeliveryLinkKind::CiProvenance,
        &[SemanticEntityKind::CiRun, SemanticEntityKind::BuildArtifact],
        "No CI run or SLSA/SBOM build artifact observations ingested for target commit.",
        "Ingest CI run and SBOM/SLSA build artifact provenance via `decapod observe ingest`.",
    ));

    // Link 7: IaC Plan / Drift
    links.push(grade_external_link(
        7,
        DeliveryLinkKind::IacState,
        &[SemanticEntityKind::IacUnit],
        "No IaC stack/module plan or drift observations ingested for target commit.",
        "Ingest IaC plan/apply/drift observations via `decapod observe ingest`.",
    ));

    // Link 8: Deployed Environment / Rollout / Runtime SLO
    links.push(grade_external_link(
        8,
        DeliveryLinkKind::DeployedRuntime,
        &[
            SemanticEntityKind::Environment,
            SemanticEntityKind::Rollout,
            SemanticEntityKind::RuntimeSignal,
            SemanticEntityKind::Incident,
        ],
        "No deployed environment, rollout, or runtime SLO observations ingested for target commit.",
        "Ingest rollout and runtime SLO observations anchored to the deployed commit SHA.",
    ));

    let verified_links = links.iter().filter(|l| l.status.is_intact()).count();
    let missing_links = links
        .iter()
        .filter(|l| l.status == DeliveryLinkStatus::Missing)
        .count();
    let broken_links = links.len() - verified_links;

    let first_broken_link = links
        .iter()
        .find(|l| !l.status.is_intact())
        .map(|l| BrokenLinkPin {
            link_index: l.link_index,
            link_kind: l.link_kind,
            status: l.status,
            reason: l.detail.clone(),
            expected_anchor: l.expected_anchor.clone(),
            observed_anchor: l.observed_anchor.clone(),
            remediation_hint: l.remediation_hint.clone(),
        });

    let chain_intact = first_broken_link.is_none();

    let mut blind_spots = Vec::new();
    let mut abstentions = Vec::new();
    if let Some(pin) = &first_broken_link {
        if pin.status == DeliveryLinkStatus::Missing {
            blind_spots.push(InquisitionBlindSpot {
                code: "DELIVERY_CHAIN_LINK_MISSING".to_string(),
                scope: pin.link_kind.as_str().to_string(),
                detail: pin.reason.clone(),
            });
        }
        abstentions.push(InquisitionAbstention {
            code: "DELIVERY_CHAIN_BROKEN".to_string(),
            subject: pin.link_kind.as_str().to_string(),
            reason: format!(
                "First broken custody link at index {} ({}): {:?} — {}",
                pin.link_index,
                pin.link_kind.as_str(),
                pin.status,
                pin.reason
            ),
            recommended_verification_step: pin.remediation_hint.clone(),
        });
    }

    let result = DeliveryChainInquisitionResult {
        target_commit: expected_sha,
        chain_intact,
        synthetic_percentages_omitted: true,
        total_links: DeliveryLinkKind::ALL_ORDERED.len(),
        verified_links,
        broken_links,
        missing_links,
        links,
        first_broken_link,
    };

    (result, blind_spots, abstentions)
}
