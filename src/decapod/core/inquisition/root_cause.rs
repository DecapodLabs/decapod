//! `inquisition.root_cause`: Domain-agnostic SDLC causal attribution engine
//! correlating baseline `A` to failure/alert/incident `B` across commits,
//! SBOM/dependency diffs, IaC diffs, rollouts/flags, and broken recorded
//! assumptions (`DecapodLabs/decapod#2447`, generalizing `#2024`).
//!
//! Epistemic zero-fabrication invariant:
//! - Enforces all 4 `#2024` invariants (temporal feasibility, scope/metric
//!   separation, traceable case-specific warrants, counterfactual humility).
//! - Emits ranked competing hypotheses with supporting & contradicting evidence.
//! - MUST emit `AttributionVerdictKind::CauseUnknown` and explicit abstention
//!   whenever evidence is missing, unanchored, or contradictory rather than
//!   fabricating a root cause.

use crate::core::causal_attribution::{
    AttributionVerdictKind, CausalFindingCode, ExplanationStatus, MissingObservation,
    ObservationWindow, SdlcAttributionMetric, SdlcAttributionScope, SdlcCausalAttributionRequest,
    SdlcCausalEventRef, SdlcCausalWarrant, SdlcCompetingExplanation, TimestampProvenance,
    WarrantKind, evaluate_sdlc_causal_attribution,
};
use crate::core::causal_graph::{
    CausalGraphQuery, project_causal_graph_readonly, validate_commit_sha,
};
use crate::core::error::DecapodError;
use crate::core::evidence_query::SemanticEntityKind;
use crate::core::inquisition::{
    DEFAULT_INQUISITION_MAX_EDGES, DEFAULT_INQUISITION_MAX_NODES, InquisitionAbstention,
    InquisitionBlindSpot, InquisitionKind, InquisitionReceipt, SnapshotBudgetTelemetry,
    finalize_inquisition_receipt,
};
use crate::core::observability_projections::snapshot::run_git_stdout_trimmed;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Instant;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum HypothesisCategory {
    CommitChange,
    DependencyOrSbomDiff,
    IacDiff,
    RolloutOrFlagChange,
    BrokenAssumption,
    ExternalRuntimeSignal,
}

/// Optional structured candidate hypothesis supplied by the caller or test harness.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CandidateHypothesisInput {
    pub hypothesis_id: String,
    pub cause_key: String,
    pub entity_ref: String,
    pub category: HypothesisCategory,
    pub summary: String,
    pub cause_epoch: i64,
    #[serde(default = "default_scope_commit")]
    pub scope: SdlcAttributionScope,
    #[serde(default = "default_metric_error_rate")]
    pub metric: SdlcAttributionMetric,
    #[serde(default)]
    pub supporting_evidence_refs: Vec<String>,
    #[serde(default)]
    pub contradicting_evidence_refs: Vec<String>,
    #[serde(default)]
    pub independently_verified: bool,
    #[serde(default)]
    pub warrants: Vec<SdlcCausalWarrant>,
}

fn default_scope_commit() -> SdlcAttributionScope {
    SdlcAttributionScope::Commit
}

fn default_metric_error_rate() -> SdlcAttributionMetric {
    SdlcAttributionMetric::ErrorRate
}

/// Optional counterevidence retracting/refuting a specific candidate cause_key.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CounterevidenceInputSpec {
    pub counterevidence_id: String,
    pub refutes_cause_key: String,
    pub observed_at_epoch: i64,
    pub receipt_ref: String,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RootCauseInquisitionQuery {
    /// Known-good baseline commit/ref `A`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_ref: Option<String>,
    /// Observed failure/alert/incident commit/subject `B`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_ref: Option<String>,
    /// Failure/incident subject identifier (service, test, alert ID, etc.).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_subject: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_epoch: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_epoch: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evaluation_now_epoch: Option<i64>,
    #[serde(default = "default_scope_service")]
    pub claimed_scope: SdlcAttributionScope,
    #[serde(default = "default_metric_error_rate")]
    pub claimed_metric: SdlcAttributionMetric,
    #[serde(default)]
    pub candidate_hypotheses: Vec<CandidateHypothesisInput>,
    #[serde(default)]
    pub counterevidence: Vec<CounterevidenceInputSpec>,
    #[serde(default)]
    pub missing_observations: Vec<MissingObservation>,
}

fn default_scope_service() -> SdlcAttributionScope {
    SdlcAttributionScope::Service
}

impl Default for RootCauseInquisitionQuery {
    fn default() -> Self {
        Self {
            baseline_ref: None,
            failure_ref: None,
            failure_subject: None,
            baseline_epoch: None,
            failure_epoch: None,
            evaluation_now_epoch: None,
            claimed_scope: SdlcAttributionScope::Service,
            claimed_metric: SdlcAttributionMetric::ErrorRate,
            candidate_hypotheses: Vec::new(),
            counterevidence: Vec::new(),
            missing_observations: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RootCauseHypothesis {
    pub rank: usize,
    pub hypothesis_id: String,
    pub cause_key: String,
    pub entity_ref: String,
    pub category: HypothesisCategory,
    pub summary: String,
    pub verdict: AttributionVerdictKind,
    pub temporal_feasible: bool,
    pub retracted: bool,
    pub supporting_evidence_refs: Vec<String>,
    pub contradicting_evidence_refs: Vec<String>,
    pub findings: Vec<CausalFindingCode>,
    pub provenance_digest: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RootCauseInquisitionResult {
    pub baseline_ref: Option<String>,
    pub failure_ref: Option<String>,
    pub failure_subject: String,
    pub overall_verdict: AttributionVerdictKind,
    pub cause_unknown_abstained: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abstention_reason: Option<String>,
    pub ranked_hypotheses: Vec<RootCauseHypothesis>,
    pub competing_unresolved_count: usize,
    pub retracted_cause_keys: Vec<String>,
    pub decisive_missing_observations: Vec<MissingObservation>,
    pub recommended_next_verification_steps: Vec<String>,
}

fn rank_priority(verdict: AttributionVerdictKind) -> u8 {
    match verdict {
        AttributionVerdictKind::SupportedCausalClaim => 0,
        AttributionVerdictKind::QualifiedHypothesis => 1,
        AttributionVerdictKind::CauseUnknown => 2,
        AttributionVerdictKind::RetractedOrNarrowed => 3,
        AttributionVerdictKind::RefutedScopeEscalation => 4,
        AttributionVerdictKind::RefutedMetricConflation => 5,
        AttributionVerdictKind::RefutedTemporalViolation => 6,
    }
}

pub fn run_root_cause_inquisition(
    repo_root: &Path,
    query: &RootCauseInquisitionQuery,
) -> Result<(InquisitionReceipt, RootCauseInquisitionResult), DecapodError> {
    let started = Instant::now();

    // Validate explicit commit-prefixed baseline/failure refs fail-closed if malformed
    for maybe_ref in [query.baseline_ref.as_deref(), query.failure_ref.as_deref()]
        .into_iter()
        .flatten()
    {
        if let Some(sha) = maybe_ref.strip_prefix("commit:") {
            validate_commit_sha(sha, None)?;
        }
    }

    let (snapshot, graph) = project_causal_graph_readonly(
        repo_root,
        &CausalGraphQuery {
            max_nodes: DEFAULT_INQUISITION_MAX_NODES,
            max_edges: DEFAULT_INQUISITION_MAX_EDGES,
            ..Default::default()
        },
    )?;

    let now_epoch = query.evaluation_now_epoch.unwrap_or_else(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(1_700_000_000)
    });
    let failure_epoch = query.failure_epoch.unwrap_or(now_epoch);
    let baseline_epoch = query
        .baseline_epoch
        .unwrap_or_else(|| failure_epoch.saturating_sub(3_600));
    let failure_subject = query
        .failure_subject
        .clone()
        .or_else(|| query.failure_ref.clone())
        .or_else(|| graph.revision_anchor.commit_sha.clone())
        .unwrap_or_else(|| "unanchored_failure_subject".to_string());

    // Build superseded/retracted cause map from counterevidence
    let mut superseded_causes: BTreeMap<String, i64> = BTreeMap::new();
    let mut counterevidence_by_cause: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for ce in &query.counterevidence {
        let entry = superseded_causes
            .entry(ce.refutes_cause_key.clone())
            .or_insert(ce.observed_at_epoch);
        if ce.observed_at_epoch > *entry {
            *entry = ce.observed_at_epoch;
        }
        counterevidence_by_cause
            .entry(ce.refutes_cause_key.clone())
            .or_default()
            .push(format!("{}:{}", ce.counterevidence_id, ce.receipt_ref));
    }

    // Assemble candidate hypotheses from BOTH caller inputs AND real Causal Graph / Git A..B state
    let mut candidates: Vec<CandidateHypothesisInput> = query.candidate_hypotheses.clone();

    // 1. Commits between baseline_ref..failure_ref (read-only git log)
    if let Some(base) = query.baseline_ref.as_deref() {
        let base_clean = base.strip_prefix("commit:").unwrap_or(base);
        let head_clean = query
            .failure_ref
            .as_deref()
            .map(|r| r.strip_prefix("commit:").unwrap_or(r))
            .unwrap_or("HEAD");
        let range = format!("{base_clean}..{head_clean}");
        if let Some(log_out) = run_git_stdout_trimmed(
            repo_root,
            &["log", "-n16", "--format=%H%x1f%ct%x1f%s", &range],
        ) {
            for line in log_out.lines() {
                let parts: Vec<&str> = line.split('\u{1f}').collect();
                if parts.len() < 3 {
                    continue;
                }
                let sha = parts[0].trim();
                let ct = parts[1].trim().parse::<i64>().unwrap_or(baseline_epoch);
                let subj = parts[2].trim();
                if !candidates
                    .iter()
                    .any(|c| c.cause_key == format!("commit:{sha}"))
                {
                    candidates.push(CandidateHypothesisInput {
                        hypothesis_id: format!("hyp_commit_{}", &sha[..sha.len().min(12)]),
                        cause_key: format!("commit:{sha}"),
                        entity_ref: format!("commit:{sha}"),
                        category: HypothesisCategory::CommitChange,
                        summary: format!(
                            "Commit {} in range {range}: {subj}",
                            &sha[..sha.len().min(12)]
                        ),
                        cause_epoch: ct,
                        scope: SdlcAttributionScope::Commit,
                        metric: query.claimed_metric.clone(),
                        supporting_evidence_refs: Vec::new(),
                        contradicting_evidence_refs: Vec::new(),
                        independently_verified: false,
                        warrants: Vec::new(),
                    });
                }
            }
        }
    }

    // 2. Graph-projected BuildArtifact / IacUnit / Rollout / Incident / broken Decision assumptions
    for node in &graph.nodes {
        match node.entity_kind {
            SemanticEntityKind::BuildArtifact => {
                let key = format!("artifact:{}", node.entity_id);
                if !candidates.iter().any(|c| c.cause_key == key) {
                    candidates.push(CandidateHypothesisInput {
                        hypothesis_id: format!("hyp_artifact_{}", node.entity_id),
                        cause_key: key,
                        entity_ref: node.node_id.clone(),
                        category: HypothesisCategory::DependencyOrSbomDiff,
                        summary: format!("Build/SBOM artifact observed: {}", node.title),
                        cause_epoch: baseline_epoch,
                        scope: SdlcAttributionScope::Service,
                        metric: query.claimed_metric.clone(),
                        supporting_evidence_refs: Vec::new(),
                        contradicting_evidence_refs: Vec::new(),
                        independently_verified: false,
                        warrants: Vec::new(),
                    });
                }
            }
            SemanticEntityKind::IacUnit => {
                let key = format!("iac:{}", node.entity_id);
                if !candidates.iter().any(|c| c.cause_key == key) {
                    candidates.push(CandidateHypothesisInput {
                        hypothesis_id: format!("hyp_iac_{}", node.entity_id),
                        cause_key: key,
                        entity_ref: node.node_id.clone(),
                        category: HypothesisCategory::IacDiff,
                        summary: format!("IaC unit change/drift observed: {}", node.title),
                        cause_epoch: baseline_epoch,
                        scope: SdlcAttributionScope::IacStack,
                        metric: query.claimed_metric.clone(),
                        supporting_evidence_refs: Vec::new(),
                        contradicting_evidence_refs: Vec::new(),
                        independently_verified: false,
                        warrants: Vec::new(),
                    });
                }
            }
            SemanticEntityKind::Rollout => {
                let key = format!("rollout:{}", node.entity_id);
                if !candidates.iter().any(|c| c.cause_key == key) {
                    candidates.push(CandidateHypothesisInput {
                        hypothesis_id: format!("hyp_rollout_{}", node.entity_id),
                        cause_key: key,
                        entity_ref: node.node_id.clone(),
                        category: HypothesisCategory::RolloutOrFlagChange,
                        summary: format!("Rollout/flag transition observed: {}", node.title),
                        cause_epoch: baseline_epoch,
                        scope: SdlcAttributionScope::Environment,
                        metric: query.claimed_metric.clone(),
                        supporting_evidence_refs: Vec::new(),
                        contradicting_evidence_refs: Vec::new(),
                        independently_verified: false,
                        warrants: Vec::new(),
                    });
                }
            }
            SemanticEntityKind::Decision => {
                if let Some(assumptions) = node
                    .attributes
                    .get("assumptions")
                    .and_then(|v| v.as_array())
                {
                    for (idx, a) in assumptions.iter().enumerate() {
                        let verified = a.get("verified").and_then(|v| v.as_bool()).unwrap_or(false);
                        if !verified {
                            let stmt = a
                                .get("statement")
                                .and_then(|v| v.as_str())
                                .unwrap_or("unverified decision assumption");
                            let key = format!("assumption:{}:{idx}", node.entity_id);
                            if !candidates.iter().any(|c| c.cause_key == key) {
                                candidates.push(CandidateHypothesisInput {
                                    hypothesis_id: format!(
                                        "hyp_assumption_{}_{idx}",
                                        node.entity_id
                                    ),
                                    cause_key: key,
                                    entity_ref: node.node_id.clone(),
                                    category: HypothesisCategory::BrokenAssumption,
                                    summary: format!("Unverified decision assumption: {stmt}"),
                                    cause_epoch: baseline_epoch,
                                    scope: query.claimed_scope,
                                    metric: query.claimed_metric.clone(),
                                    supporting_evidence_refs: Vec::new(),
                                    contradicting_evidence_refs: Vec::new(),
                                    independently_verified: false,
                                    warrants: Vec::new(),
                                });
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    // Evaluate each hypothesis deterministically through the generalized #2024 engine
    let mut evaluated: Vec<RootCauseHypothesis> = Vec::new();
    let mut blind_spots = Vec::new();
    let mut abstentions = Vec::new();
    let mut all_missing = query.missing_observations.clone();
    let mut all_next_steps = BTreeSet::new();

    if !graph.revision_anchor.is_anchored() {
        blind_spots.push(InquisitionBlindSpot {
            code: "UNANCHORED_SHA".to_string(),
            scope: "git_head".to_string(),
            detail: "Repository HEAD lacks verified commit SHA provenance; root-cause attribution must abstain."
                .to_string(),
        });
    }

    for (idx, cand) in candidates.iter().enumerate() {
        let mut warrants = cand.warrants.clone();
        // If caller supplied verified supporting_evidence_refs without explicit warrants, construct traceable warrants.
        if warrants.is_empty() && cand.independently_verified {
            for (w_idx, ev_ref) in cand.supporting_evidence_refs.iter().enumerate() {
                warrants.push(SdlcCausalWarrant {
                    warrant_id: format!("w_{}_{w_idx}", cand.hypothesis_id),
                    kind: WarrantKind::DirectObservation,
                    receipt_ref: ev_ref.clone(),
                    observed_at_epoch: cand.cause_epoch,
                    fresh_until_epoch: now_epoch.saturating_add(3_600),
                    subject_id: Some(failure_subject.clone()),
                    scope: cand.scope,
                    metric: cand.metric.clone(),
                    independently_verified: true,
                    retroactive_applies_back_to_epoch: None,
                    summary: cand.summary.clone(),
                });
            }
        }

        // Competing explanations = all OTHER temporally feasible, non-retracted candidates
        let competing: Vec<SdlcCompetingExplanation> = candidates
            .iter()
            .enumerate()
            .filter(|(other_idx, other)| {
                *other_idx != idx
                    && other.cause_epoch <= failure_epoch
                    && !superseded_causes.contains_key(&other.cause_key)
                    && other.contradicting_evidence_refs.is_empty()
            })
            .map(|(_, other)| SdlcCompetingExplanation {
                explanation_id: other.hypothesis_id.clone(),
                description: other.summary.clone(),
                scope: other.scope,
                metric: other.metric.clone(),
                status: ExplanationStatus::PlausibleUnresolved,
            })
            .collect();

        // Merge contradicting evidence refs from both hypothesis and counterevidence list
        let mut contradicting = cand.contradicting_evidence_refs.clone();
        if let Some(ce_refs) = counterevidence_by_cause.get(&cand.cause_key) {
            contradicting.extend(ce_refs.iter().cloned());
        }
        contradicting.sort();
        contradicting.dedup();

        let mut local_superseded = superseded_causes.clone();
        if !contradicting.is_empty() {
            local_superseded
                .entry(cand.cause_key.clone())
                .or_insert(failure_epoch);
        }

        let attr_req = SdlcCausalAttributionRequest {
            claim_id: cand.hypothesis_id.clone(),
            cause_key: cand.cause_key.clone(),
            evaluation_now_epoch: now_epoch,
            cause: SdlcCausalEventRef {
                event_id: cand.hypothesis_id.clone(),
                subject_id: cand.entity_ref.clone(),
                scope: cand.scope,
                metric: cand.metric.clone(),
                window: ObservationWindow::point(cand.cause_epoch),
                timestamp_provenance: TimestampProvenance::SourceVerified,
                verified_source_epoch: Some(cand.cause_epoch),
            },
            effect: SdlcCausalEventRef {
                event_id: format!("effect:{failure_subject}"),
                subject_id: failure_subject.clone(),
                scope: cand.scope,
                metric: cand.metric.clone(),
                window: ObservationWindow::point(failure_epoch),
                timestamp_provenance: TimestampProvenance::CanonicalObserved,
                verified_source_epoch: Some(failure_epoch),
            },
            claimed_conclusion_scope: query.claimed_scope,
            claimed_conclusion_metric: query.claimed_metric.clone(),
            warrants,
            competing_explanations: competing,
            missing_observations: query.missing_observations.clone(),
            superseded_causes: local_superseded,
        };

        let verdict = evaluate_sdlc_causal_attribution(&attr_req);
        let temporal_feasible = !verdict
            .findings
            .contains(&CausalFindingCode::LaterCauseCannotExplainEarlierEffect)
            && !verdict
                .findings
                .contains(&CausalFindingCode::TamperedOrReorderedTimestamp);
        let retracted = verdict.verdict == AttributionVerdictKind::RetractedOrNarrowed
            || !contradicting.is_empty();

        for step in &verdict.recommended_next_verification_steps {
            all_next_steps.insert(step.clone());
        }

        let mut supporting = cand.supporting_evidence_refs.clone();
        supporting.sort();
        supporting.dedup();

        evaluated.push(RootCauseHypothesis {
            rank: 0,
            hypothesis_id: cand.hypothesis_id.clone(),
            cause_key: cand.cause_key.clone(),
            entity_ref: cand.entity_ref.clone(),
            category: cand.category,
            summary: cand.summary.clone(),
            verdict: if !contradicting.is_empty() {
                AttributionVerdictKind::RetractedOrNarrowed
            } else {
                verdict.verdict
            },
            temporal_feasible,
            retracted,
            supporting_evidence_refs: supporting,
            contradicting_evidence_refs: contradicting,
            findings: verdict.findings,
            provenance_digest: verdict.provenance_digest,
        });
    }

    // Deterministic ranking: Supported > Qualified > CauseUnknown > Retracted > Refuted, then supporting count desc, then hypothesis_id asc
    evaluated.sort_by(|a, b| {
        rank_priority(a.verdict)
            .cmp(&rank_priority(b.verdict))
            .then_with(|| {
                b.supporting_evidence_refs
                    .len()
                    .cmp(&a.supporting_evidence_refs.len())
            })
            .then_with(|| {
                a.contradicting_evidence_refs
                    .len()
                    .cmp(&b.contradicting_evidence_refs.len())
            })
            .then_with(|| a.hypothesis_id.cmp(&b.hypothesis_id))
    });
    for (idx, h) in evaluated.iter_mut().enumerate() {
        h.rank = idx + 1;
    }

    let supported_count = evaluated
        .iter()
        .filter(|h| h.verdict == AttributionVerdictKind::SupportedCausalClaim)
        .count();
    let competing_unresolved_count = evaluated
        .iter()
        .filter(|h| {
            matches!(
                h.verdict,
                AttributionVerdictKind::CauseUnknown | AttributionVerdictKind::QualifiedHypothesis
            ) && !h.retracted
                && h.temporal_feasible
        })
        .count();

    let (overall_verdict, abstention_reason) = if !graph.revision_anchor.is_anchored() {
        (
            AttributionVerdictKind::CauseUnknown,
            Some("unanchored_sha: repository HEAD lacks verified commit provenance".to_string()),
        )
    } else if evaluated.is_empty() {
        all_missing.push(MissingObservation {
            observation_id: "missing_causal_candidates".to_string(),
            description: "No candidate commits, IaC diffs, rollouts, SBOM changes, or broken assumptions observed between baseline and failure."
                .to_string(),
            falsifiable_verification_step:
                "Supply baseline_ref..failure_ref or ingest runtime/IaC/SBOM observations via `decapod observe ingest`."
                    .to_string(),
            decisive: true,
        });
        (
            AttributionVerdictKind::CauseUnknown,
            Some("No candidate causal hypotheses or supporting evidence observed".to_string()),
        )
    } else if supported_count == 1
        && evaluated[0].contradicting_evidence_refs.is_empty()
        && all_missing.iter().all(|m| !m.decisive)
    {
        (AttributionVerdictKind::SupportedCausalClaim, None)
    } else {
        let reason = if evaluated
            .iter()
            .all(|h| h.retracted || !h.contradicting_evidence_refs.is_empty())
        {
            "All candidate hypotheses are contradicted or retracted by counterevidence; abstaining as CauseUnknown without guessing a replacement."
                .to_string()
        } else if evaluated.iter().all(|h| !h.temporal_feasible) {
            "All candidate hypotheses fail temporal feasibility (occurred after failure window); abstaining as CauseUnknown."
                .to_string()
        } else if competing_unresolved_count > 1 {
            format!(
                "{competing_unresolved_count} competing plausible hypotheses remain unresolved without decisive separating evidence; abstaining as CauseUnknown."
            )
        } else {
            "Insufficient case-specific, scope-matched, non-contradicted proof warrants to attribute root cause; abstaining as CauseUnknown."
                .to_string()
        };
        (AttributionVerdictKind::CauseUnknown, Some(reason))
    };

    let cause_unknown_abstained = overall_verdict == AttributionVerdictKind::CauseUnknown;
    if cause_unknown_abstained {
        let reason = abstention_reason
            .clone()
            .unwrap_or_else(|| "CauseUnknown".to_string());
        abstentions.push(InquisitionAbstention {
            code: "CAUSE_UNKNOWN".to_string(),
            subject: failure_subject.clone(),
            reason,
            recommended_verification_step: all_next_steps
                .iter()
                .next()
                .cloned()
                .unwrap_or_else(|| {
                    "Collect controlled bisect, deployment diff, or dated case-specific telemetry warrant."
                        .to_string()
                }),
        });
    }

    let retracted_cause_keys: Vec<String> = superseded_causes.into_keys().collect();
    let decisive_missing: Vec<MissingObservation> =
        all_missing.into_iter().filter(|m| m.decisive).collect();

    let result = RootCauseInquisitionResult {
        baseline_ref: query.baseline_ref.clone(),
        failure_ref: query.failure_ref.clone(),
        failure_subject,
        overall_verdict,
        cause_unknown_abstained,
        abstention_reason,
        ranked_hypotheses: evaluated,
        competing_unresolved_count,
        retracted_cause_keys,
        decisive_missing_observations: decisive_missing,
        recommended_next_verification_steps: all_next_steps.into_iter().collect(),
    };

    let bytes_read = serde_json::to_vec(&result).map(|v| v.len()).unwrap_or(0);
    let telemetry = SnapshotBudgetTelemetry::build(
        started,
        graph.nodes.len(),
        graph.edges.len(),
        graph.nodes.len() + result.ranked_hypotheses.len(),
        bytes_read,
        DEFAULT_INQUISITION_MAX_NODES,
        DEFAULT_INQUISITION_MAX_EDGES,
        snapshot.sqlite_revision.query_only_enforced,
    );

    let receipt = finalize_inquisition_receipt(
        InquisitionKind::RootCause,
        query,
        &result,
        &snapshot,
        graph.revision_anchor,
        result.ranked_hypotheses.len(),
        Some(result.ranked_hypotheses.len()),
        graph.truncated_nodes || graph.truncated_edges,
        telemetry,
        blind_spots,
        abstentions,
    )?;

    Ok((receipt, result))
}
