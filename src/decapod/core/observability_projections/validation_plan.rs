//! Read-only validation-plan, requirement coverage, joint/integration checks,
//! and global constraint-relation consistency projection (#1730).

use crate::core::detector_qualification::{
    CandidateBinding, DetectorEvidenceRecord, DetectorExecutionOutcome, EvidenceClass,
};
use crate::core::error::DecapodError;
use crate::core::governance_document::{self, GOVERNANCE_PATH};
use crate::core::observability_projections::qualification::{
    BoundedCoverage, EndpointSemantics, EvidenceDispositions, ExactReceiptBinding,
    QualificationEvalInput, RequirementMatchOutcome, TypedRelationshipEdge,
    apply_remote_task_read_outcome, canonical_exact_requirement_id,
    evaluate_validation_plan_qualification, load_qualification_db_state_readonly,
    obligation_has_current_proof, resolve_and_validate_backend_profile,
    resolve_requirement_mapping, strip_legacy_requirement_prefix,
    validate_requested_schema_version,
};
use crate::core::observability_projections::snapshot::{
    OBSERVE_SCHEMA_VERSION, ObservationSnapshot, capture_observation_with,
    enumerate_live_workspace_inventory, is_cloud_backend, load_raw_governance_json_readonly,
    read_tasks_readonly_for_backend,
};
use crate::core::observability_projections::specs::{
    extract_intent_lineage, inspect_validation_receipt_value,
};
use crate::core::trajectory::{TrajectoryArtifact, TrajectoryCheckStatus};
use crate::core::validate::ValidationReceipt;
use crate::core::validation_rules::{
    EvaluationPhase, RuleAuthority, RuleId, RuleRemediation, RuleSeverity, RuleVerdict,
};
use crate::plan_governance::GovernedPlan;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Caller-supplied coverage, non-coverage, and environmental assumption disclosure
/// for an executed check projected into `ValidationPlanProjection` (#2036).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExecutedCheckCoverageDisclosure {
    pub check_id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub supports_obligations: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub does_not_establish: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unverified_environmental_assumptions: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub out_of_scope_properties: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_producer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_ref: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ValidationPlanQuery {
    /// Optional declared accepted requirement IDs (e.g. `["R1", "R2", "R3"]`)
    /// to verify decomposition coverage (#1730 / #1768).
    #[serde(default)]
    pub accepted_requirements: Vec<String>,
    /// Optional declared joint/integration check specifications (#1730).
    #[serde(default)]
    pub joint_checks: Vec<JointCheckSpec>,
    /// Optional accepted equality/inequality constraints for global relation
    /// consistency verification (#1730 / #1770).
    #[serde(default)]
    pub constraint_relations: Vec<ConstraintRelation>,
    /// Optional assertion count reported by test evidence (0 triggers
    /// `ZERO_ASSERTION_SUITE` so empty tests never imply readiness!).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_assertion_count: Option<usize>,
    /// Optional minimum required assertion count. An unknown (`None`)
    /// `observed_assertion_count` supplies no evidence for this requirement (#2952).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_min_assertion_count: Option<usize>,
    /// Optional explicit requirement-to-claim mappings (`requirement_id -> [claim_id...]`)
    /// resolved strictly against existing recorded claims (#2952).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub explicit_requirement_mappings: BTreeMap<String, Vec<String>>,
    /// Optional explicit justified check exclusions (`check_id -> non-empty reason`)
    /// distinguishing justified exclusions from failed, unobserved, and stale checks (#2952).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub justified_check_exclusions: BTreeMap<String, String>,
    /// Optional explicit per-check coverage, non-coverage, and environmental
    /// assumption disclosures merged with persisted trajectory disclosures (#2036).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub executed_check_disclosures: Vec<ExecutedCheckCoverageDisclosure>,
    /// Optional schema version negotiation; unsupported versions fail closed (#2239).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_schema_version: Option<String>,
    /// Optional explicit backend profile (`"local"` or `"cloud"`); mismatches fail closed (#2239).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend_profile: Option<String>,
    /// Optional expected repository scope ID; mismatches fail closed (#2239).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_repo_id: Option<String>,
    /// Optional expected task scope ID (#2239).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_task_id: Option<String>,
    /// Optional expected policy revision or validation profile (#2239).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_policy_revision: Option<String>,
    /// Optional expected active custody holder (#2239).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_custody_holder: Option<String>,
    /// Optional expected custody lease generation (#2239).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_lease_generation: Option<i64>,
    /// Optional expected approval/grant reference (#2239).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_grant_ref: Option<String>,
    /// Optional immutable historical commit SHA to inspect preserved historical
    /// evidence independently of current HEAD applicability (#2239).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject_sha: Option<String>,
    /// Optional deterministic UTC epoch seconds for SLA/expiry evaluation in tests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evaluation_time_epoch_s: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct JointCheckSpec {
    pub check_id: String,
    pub participating_tasks: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub producer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_head: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_base: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConstraintRelationKind {
    Equal,
    NotEqual,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConstraintRelation {
    pub lhs: String,
    pub rhs: String,
    pub kind: ConstraintRelationKind,
    pub source_ref: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConstraintContradiction {
    pub lhs: String,
    pub rhs: String,
    pub detail: String,
    pub source_refs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConstraintConsistencyReport {
    pub status: String,
    pub total_constraints: usize,
    pub pairwise_feasible_does_not_imply_global: bool,
    pub contradictions: Vec<ConstraintContradiction>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OverallReadinessVerdict {
    Ready,
    NotReady,
    NotProven,
    Stale,
    Blocked,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceFreshness {
    Fresh,
    Stale,
    Missing,
    Tampered,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CandidateIdentity {
    pub head_commit: Option<String>,
    pub base_commit: Option<String>,
    pub working_tree_dirty: bool,
    pub governance_doc_sha256: Option<String>,
    pub plan_revision: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ApplicableRuleProjection {
    pub rule_id: RuleId,
    pub description: String,
    pub authority: RuleAuthority,
    pub phase: EvaluationPhase,
    pub severity: RuleSeverity,
    pub verdict: RuleVerdict,
    pub freshness: EvidenceFreshness,
    pub exact_candidate_match: bool,
    pub evidence_source: String,
    pub remediation: RuleRemediation,
}

/// Prior-revision proof observation retained under its original criterion revision (#2952).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct HistoricalRevisionObservation {
    pub criterion_version: u32,
    pub proof_ref: String,
    pub status: String,
}

/// Distinct check observation retained without allowing later attempts or caller
/// descriptions to silently overwrite persisted trajectory observations (#2952).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct RetainedCheckObservation {
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub supports_obligations: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub does_not_establish: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub out_of_scope_properties: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_producer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_ref: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RequirementCoverageEntry {
    pub requirement_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derived_claim: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegated_owner: Option<String>,
    pub required_checks: Vec<String>,
    pub proof_refs: Vec<String>,
    pub status: String,
    pub missing_mapping: bool,
    pub missing_acceptance_criteria: bool,
    pub zero_assertion_warning: bool,
    /// Explicit mapping status separating "was this requirement mapped?" from check
    /// coverage and current evidence satisfaction (`mapped | unmapped | ambiguous_alias`) (#2952).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping_status: Option<String>,
    /// Claim IDs explicitly mapped to this requirement (supports 1-to-many) (#2952).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mapped_claim_ids: Vec<String>,
    /// Checks whose exact coverage declarations cover this requirement (#2952).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub covering_checks: Vec<String>,
    /// Explicit evidence satisfaction status (`satisfied | failed | stale | unobserved | not_proven | met_without_current_proof | ambiguous_alias`) (#2952).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_status: Option<String>,
    /// Proof references remaining applicable to the current criterion revision (#2952).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub applicable_proof_refs: Vec<String>,
    /// Prior-revision proof observations retained under their original criterion revision (#2952).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub historical_observations: Vec<HistoricalRevisionObservation>,
    /// Human-sourced accepted outcome kept distinct from agent interpretation (#2036).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_user_outcome: Option<String>,
    /// Derived professional duties bound to this requirement/claim (#2036).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub derived_duties: Vec<String>,
    /// Agent candidate interpretation distinct from accepted user outcome (#2036).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_interpretation: Option<String>,
    /// Predeclared acceptance criteria for this claim (#2036).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub acceptance_criteria: Vec<String>,
    /// Admissible falsifiers for this claim (#2036).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub admissible_falsifiers: Vec<String>,
    /// Evidence producer provenance (#2036).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_producer: Option<String>,
    /// Current version of predeclared acceptance criteria (#2036).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub criterion_version: Option<u32>,
    /// Open/unresolved challenge IDs currently blocking support (#2036).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open_challenge_ids: Vec<String>,
    /// Recorded correction IDs addressing earlier challenges (#2036).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub correction_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlannedCheckProjection {
    pub check_id: String,
    pub category: String,
    pub scope: String,
    pub status: String,
    pub exact_candidate_match: bool,
    pub freshness: EvidenceFreshness,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt_ref: Option<String>,
    /// Material obligations this executed check actually supports (#2036).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub supports_obligations: Vec<String>,
    /// Material obligations this check does NOT establish (#2036).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub does_not_establish: Vec<String>,
    /// Environmental assumptions left unverified by this check (#2036).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unverified_environmental_assumptions: Vec<String>,
    /// Explicitly out-of-scope / unmeasured properties (neither failure nor proof) (#2036).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub out_of_scope_properties: Vec<String>,
    /// Provenance of the evidence producer for this check (#2036).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_producer: Option<String>,
    /// Exact command reference where available (#2036).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command_ref: Option<String>,
    /// Distinct retained observations across persisted attempts and caller disclosures (#2952).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retained_observations: Vec<RetainedCheckObservation>,
    /// True when persisted and/or caller disclosures contradict each other for this check (#2952).
    #[serde(default)]
    pub contradictory_disclosures: bool,
    /// Non-empty justification when this check is explicitly excluded (`status == "excluded"`) (#2952).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclusion_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct JointCheckProjection {
    pub check_id: String,
    pub participating_tasks: Vec<String>,
    pub combined_head: Option<String>,
    pub combined_base: Option<String>,
    pub producer: String,
    pub status: String,
    pub exact_candidate_match: bool,
    /// A clean Git merge never infers a passed joint check (#1730).
    pub clean_merge_does_not_prove: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DetectorCoverageProjection {
    pub detector_id: String,
    pub required: bool,
    pub safety_critical: bool,
    pub evidence_class: EvidenceClass,
    pub status: String,
    pub qualified: bool,
    pub exact_candidate_match: bool,
    pub observed_unit_count: usize,
    pub unchecked_unit_count: usize,
    pub excluded_unit_count: usize,
    pub unknown_unit_count: usize,
    pub genuinely_empty_subject: bool,
    pub permits_clean_readiness: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blockers: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ValidationPlanProjection {
    pub schema_version: String,
    pub read_only: bool,
    pub authoritative: bool,
    #[serde(default)]
    pub endpoint_semantics: EndpointSemantics,
    #[serde(default)]
    pub coverage: BoundedCoverage,
    pub snapshot: ObservationSnapshot,
    pub overall_readiness: OverallReadinessVerdict,
    #[serde(default)]
    pub dispositions: EvidenceDispositions,
    #[serde(default)]
    pub applicable_receipt: ExactReceiptBinding,
    #[serde(default)]
    pub historical_receipts: Vec<ExactReceiptBinding>,
    #[serde(default)]
    pub relationship_paths: Vec<TypedRelationshipEdge>,
    pub individual_check_pass_implies_readiness: bool,
    pub semantic_assurance_status: String,
    pub candidate_identity: CandidateIdentity,
    pub applicable_rules: Vec<ApplicableRuleProjection>,
    pub requirement_coverage: Vec<RequirementCoverageEntry>,
    pub local_checks: Vec<PlannedCheckProjection>,
    pub joint_integration_checks: Vec<JointCheckProjection>,
    pub relation_consistency: ConstraintConsistencyReport,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub detector_coverage: Vec<DetectorCoverageProjection>,
    pub unresolved_decisions: Vec<String>,
    pub blockers: Vec<String>,
    /// Mandatory uncovered or stale obligations that block applicable completion (#2036).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mandatory_uncovered_obligations: Vec<String>,
    /// Explicitly out-of-scope / unmeasured properties (does not imply failure or proof) (#2036).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub explicitly_out_of_scope_properties: Vec<String>,
    /// Environmental assumptions not established by executed checks (#2036).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub environmental_assumptions_unverified: Vec<String>,
    /// Concise coverage limitations surfaced alongside readiness summary (#2036).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub coverage_limitations: Vec<String>,
    /// Open/unresolved claim challenges blocking readiness (#2036).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open_claim_challenges: Vec<String>,
    /// Versioned criterion revisions and assumption changes with authority and impact (#2036).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assumption_changes: Vec<String>,
}

/// Evaluate global satisfiability of equality/inequality constraint relations
/// using union-find equivalence classes. Detects cyclic unsatisfiable systems
/// such as `A = B, B = C, A != C` even though every pair is individually
/// feasible (#1730 / #1770).
pub fn evaluate_constraint_relations(
    constraints: &[ConstraintRelation],
) -> ConstraintConsistencyReport {
    if constraints.is_empty() {
        return ConstraintConsistencyReport {
            status: "not_applicable".to_string(),
            total_constraints: 0,
            pairwise_feasible_does_not_imply_global: true,
            contradictions: Vec::new(),
        };
    }

    let mut parent: BTreeMap<String, String> = BTreeMap::new();
    let mut eq_sources: Vec<String> = Vec::new();

    fn find(parent: &mut BTreeMap<String, String>, x: &str) -> String {
        let p = parent
            .entry(x.to_string())
            .or_insert_with(|| x.to_string())
            .clone();
        if p == x {
            return p;
        }
        let root = find(parent, &p);
        parent.insert(x.to_string(), root.clone());
        root
    }

    for rel in constraints {
        if rel.kind == ConstraintRelationKind::Equal {
            let ra = find(&mut parent, &rel.lhs);
            let rb = find(&mut parent, &rel.rhs);
            if ra != rb {
                parent.insert(ra, rb);
            }
            eq_sources.push(rel.source_ref.clone());
        }
    }

    let mut contradictions = Vec::new();
    for rel in constraints {
        if rel.kind == ConstraintRelationKind::NotEqual {
            let ra = find(&mut parent, &rel.lhs);
            let rb = find(&mut parent, &rel.rhs);
            if ra == rb {
                let mut sources = eq_sources.clone();
                sources.push(rel.source_ref.clone());
                sources.sort();
                sources.dedup();
                contradictions.push(ConstraintContradiction {
                    lhs: rel.lhs.clone(),
                    rhs: rel.rhs.clone(),
                    detail: format!(
                        "global contradiction: '{}' and '{}' are forced equal by accepted equality chain yet constrained not-equal",
                        rel.lhs, rel.rhs
                    ),
                    source_refs: sources,
                });
            }
        }
    }

    ConstraintConsistencyReport {
        status: if contradictions.is_empty() {
            "passed".to_string()
        } else {
            "failed".to_string()
        },
        total_constraints: constraints.len(),
        pairwise_feasible_does_not_imply_global: true,
        contradictions,
    }
}

fn make_remediation(
    code: &str,
    desc: &str,
    expected: &str,
    observed: &str,
    path: &str,
) -> RuleRemediation {
    RuleRemediation {
        error_code: code.to_string(),
        violation_description: desc.to_string(),
        expected_condition: expected.to_string(),
        observed_condition: observed.to_string(),
        affected_paths: vec![path.to_string()],
        required_steps: vec![format!("Resolve {code} and rerun `decapod validate`")],
        autonomous_remediation_permitted: true,
        human_authorization_required: false,
        evidence_for_revalidation: vec!["Fresh validation receipt matching HEAD".to_string()],
        related_rules: Vec::new(),
    }
}

/// Project applicable validation rules, requirement coverage, local vs joint
/// checks, relation consistency, and honest readiness verdict (#1730).
pub fn project_validation_plan(
    repo_root: &Path,
    query: &ValidationPlanQuery,
) -> Result<ValidationPlanProjection, DecapodError> {
    project_validation_plan_with_detectors(repo_root, query, &[])
}

/// Project validation plan alongside candidate-bound required-detector
/// qualification and observed-coverage evidence (#2147).
pub fn project_validation_plan_with_detectors(
    repo_root: &Path,
    query: &ValidationPlanQuery,
    detector_evidence: &[DetectorEvidenceRecord],
) -> Result<ValidationPlanProjection, DecapodError> {
    validate_requested_schema_version(query.expected_schema_version.as_deref())?;
    resolve_and_validate_backend_profile(repo_root, query.backend_profile.as_deref())?;
    let is_cloud = is_cloud_backend(repo_root);
    let now_epoch_s = query.evaluation_time_epoch_s.unwrap_or_else(|| {
        crate::core::time::now_epoch_z()
            .trim_end_matches('Z')
            .parse::<u64>()
            .unwrap_or(0)
    });

    let (snapshot, (doc, raw_gov, tasks_outcome, db_state)) =
        capture_observation_with(repo_root, |root, data_root| {
            let doc = governance_document::load(root).ok().flatten();
            let raw_gov = load_raw_governance_json_readonly(root);
            let tasks_outcome = read_tasks_readonly_for_backend(root, data_root, is_cloud, 256);
            let db_state = load_qualification_db_state_readonly(
                data_root,
                is_cloud,
                tasks_outcome.tasks.clone(),
                now_epoch_s,
            );
            Ok((doc, raw_gov, tasks_outcome, db_state))
        })?;

    let inventory = enumerate_live_workspace_inventory(repo_root, &snapshot.snapshot_id, 0, 256);
    let working_tree_dirty = inventory.total_observed > 0;
    let plan_opt: Option<GovernedPlan> = doc
        .as_ref()
        .and_then(|d| d.sections.get("plan"))
        .and_then(|v| serde_json::from_value(v.clone()).ok());
    let lineage = extract_intent_lineage(doc.as_ref(), plan_opt.as_ref());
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

    let candidate_identity = CandidateIdentity {
        head_commit: snapshot.worktree.head_commit.clone(),
        base_commit: snapshot.baseline.pinned_commit.clone(),
        working_tree_dirty,
        governance_doc_sha256: snapshot.governance_doc_sha256.clone(),
        plan_revision: lineage.instruction_revision.clone(),
    };

    let mut blockers = Vec::new();
    let mut unresolved_decisions = Vec::new();
    unresolved_decisions.extend(lineage.unresolved_questions.clone());
    unresolved_decisions.extend(lineage.unresolved_contradictions.clone());
    if let Some(ref plan) = plan_opt {
        for r in &plan.spec_reviews {
            let disp = format!("{:?}", r.disposition).to_ascii_lowercase();
            if disp.contains("block") || disp.contains("unresolved") || disp.contains("reject") {
                unresolved_decisions.push(format!("spec_review:{}:{}", r.path, disp));
            }
        }
    }

    // 1. Applicable rules spanning all 4 authorities & phases (beyond tests!)
    let mut applicable_rules = Vec::new();

    // Kernel invariant: clean committed candidate & worktree isolation
    let isolation_ok = snapshot.worktree.worktree_present
        && snapshot
            .worktree
            .branch
            .as_deref()
            .map(|b| b != "main" && b != "master")
            .unwrap_or(true);
    applicable_rules.push(ApplicableRuleProjection {
        rule_id: RuleId::new("kernel.inv_root_isolation"),
        description: "Execution must occur on a non-protected isolated branch/worktree".to_string(),
        authority: RuleAuthority::KernelInvariant,
        phase: EvaluationPhase::PreExecution,
        severity: RuleSeverity::Critical,
        verdict: if isolation_ok {
            RuleVerdict::Pass
        } else {
            RuleVerdict::Fail
        },
        freshness: EvidenceFreshness::Fresh,
        exact_candidate_match: true,
        evidence_source: "git:symbolic-ref".to_string(),
        remediation: make_remediation(
            "INV_ROOT_ISOLATION",
            "Protected branch detected",
            "Isolated feature/agent branch",
            snapshot.worktree.branch.as_deref().unwrap_or("detached"),
            ".git/HEAD",
        ),
    });

    // Constitution: exact validation receipt bound to clean HEAD
    let (receipt_verdict, receipt_freshness) = if !receipt.present {
        blockers.push("MISSING_VALIDATION_RECEIPT".to_string());
        (RuleVerdict::Unverifiable, EvidenceFreshness::Missing)
    } else if receipt.forged_or_tampered {
        blockers.push("FORGED_VALIDATION_RECEIPT".to_string());
        (RuleVerdict::Fail, EvidenceFreshness::Tampered)
    } else if receipt.fail_count > 0 {
        blockers.push("VALIDATION_RECEIPT_FAILED".to_string());
        (RuleVerdict::Fail, EvidenceFreshness::Fresh)
    } else if receipt.stale_vs_head {
        blockers.push("STALE_RECEIPT_HEAD_MISMATCH".to_string());
        (RuleVerdict::Stale, EvidenceFreshness::Stale)
    } else if working_tree_dirty {
        blockers.push("DIRTY_WORKTREE_INVALIDATES_RECEIPT".to_string());
        (RuleVerdict::Stale, EvidenceFreshness::Stale)
    } else {
        (RuleVerdict::Pass, EvidenceFreshness::Fresh)
    };
    applicable_rules.push(ApplicableRuleProjection {
        rule_id: RuleId::new("constitution.exact_candidate_validation"),
        description: "Validation receipt must verify exact current clean HEAD without tampering"
            .to_string(),
        authority: RuleAuthority::Constitution,
        phase: EvaluationPhase::Validation,
        severity: RuleSeverity::Error,
        verdict: receipt_verdict.clone(),
        freshness: receipt_freshness,
        exact_candidate_match: receipt.integrity_valid
            && !receipt.stale_vs_head
            && !working_tree_dirty,
        evidence_source: format!("{GOVERNANCE_PATH}#/sections/validation"),
        remediation: make_remediation(
            "VALIDATION_RECEIPT_REQUIRED",
            "Missing, stale, or invalid validation receipt for current candidate",
            "Fresh untampered receipt matching clean HEAD",
            if working_tree_dirty {
                "uncommitted working tree edits present"
            } else {
                receipt.status.as_deref().unwrap_or("absent")
            },
            GOVERNANCE_PATH,
        ),
    });

    // Task constraints: intent clarity & unresolved decisions
    let intent_clear = unresolved_decisions.is_empty() && lineage.original_intent.is_some();
    if !unresolved_decisions.is_empty() {
        blockers.push("UNRESOLVED_INTENT_OR_SPEC_DECISIONS".to_string());
    }
    applicable_rules.push(ApplicableRuleProjection {
        rule_id: RuleId::new("task.recorded_instruction_clarity"),
        description: "Recorded intent must have no unresolved human questions or contradictions"
            .to_string(),
        authority: RuleAuthority::TaskConstraints,
        phase: EvaluationPhase::DuringExecution,
        severity: RuleSeverity::Error,
        verdict: if intent_clear {
            RuleVerdict::Pass
        } else if lineage.original_intent.is_none() {
            RuleVerdict::Unverifiable
        } else {
            RuleVerdict::Fail
        },
        freshness: EvidenceFreshness::Fresh,
        exact_candidate_match: true,
        evidence_source: format!("{GOVERNANCE_PATH}#/sections/plan"),
        remediation: make_remediation(
            "UNRESOLVED_DECISIONS",
            "Unresolved intent questions or contradictions remain open",
            "All human questions and contradictions resolved",
            &format!("{} unresolved item(s)", unresolved_decisions.len()),
            GOVERNANCE_PATH,
        ),
    });

    // Project override: publication correspondence & baseline freshness
    let baseline_fresh = !snapshot.baseline.baseline_moved_vs_change_base;
    if !baseline_fresh {
        blockers.push("TARGET_BASELINE_MOVED".to_string());
    }
    applicable_rules.push(ApplicableRuleProjection {
        rule_id: RuleId::new("project.publication_baseline_freshness"),
        description: "Candidate change base must match accepted target baseline before publication"
            .to_string(),
        authority: RuleAuthority::ProjectOverride,
        phase: EvaluationPhase::Publication,
        severity: RuleSeverity::Error,
        verdict: if baseline_fresh {
            RuleVerdict::Pass
        } else {
            RuleVerdict::Stale
        },
        freshness: if baseline_fresh {
            EvidenceFreshness::Fresh
        } else {
            EvidenceFreshness::Stale
        },
        exact_candidate_match: baseline_fresh,
        evidence_source: format!("{GOVERNANCE_PATH}#/change"),
        remediation: make_remediation(
            "BASELINE_MOVED",
            "Accepted base branch advanced beyond recorded change.base_commit",
            "Rebased/reconciled against current accepted target",
            "baseline_moved_vs_change_base=true",
            GOVERNANCE_PATH,
        ),
    });

    // 2. Assertion-count honesty, check disclosures, and verified suite inventory (#1730 / #2036 / #2952)
    let mut requirement_coverage = Vec::new();
    let mut mandatory_uncovered_obligations: BTreeSet<String> = BTreeSet::new();
    let mut open_claim_challenges: Vec<String> = Vec::new();
    let mut assumption_changes: Vec<String> = Vec::new();
    let zero_assertions = query.observed_assertion_count == Some(0);
    if zero_assertions {
        blockers.push("ZERO_ASSERTION_SUITE".to_string());
    }
    let unknown_assertion_count = query
        .required_min_assertion_count
        .is_some_and(|min| min > 0)
        && query.observed_assertion_count.is_none();
    if unknown_assertion_count {
        blockers.push("UNKNOWN_ASSERTION_COUNT".to_string());
    }
    let insufficient_assertion_count = query
        .required_min_assertion_count
        .zip(query.observed_assertion_count)
        .is_some_and(|(min, obs)| obs < min);
    if insufficient_assertion_count {
        blockers.push("INSUFFICIENT_ASSERTION_COUNT".to_string());
    }
    let assertion_count_unsatisfied =
        zero_assertions || unknown_assertion_count || insufficient_assertion_count;

    // Parse trajectory artifact & verified validation receipt once so check coverage and
    // requirement coverage share the exact same observed inventory.
    let traj_opt: Option<TrajectoryArtifact> = doc
        .as_ref()
        .and_then(|d| d.sections.get("trajectory"))
        .and_then(|v| serde_json::from_value::<TrajectoryArtifact>(v.clone()).ok());
    let parsed_receipt_opt: Option<ValidationReceipt> = raw_val_section
        .and_then(|v| serde_json::from_value::<ValidationReceipt>(v.clone()).ok())
        .filter(|_| receipt.integrity_valid);
    let receipt_gate_names: BTreeSet<String> = parsed_receipt_opt
        .as_ref()
        .and_then(|r| r.gate_timings.as_ref())
        .map(|timings| {
            timings
                .iter()
                .map(|t| t.name.trim().to_string())
                .filter(|n| !n.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let receipt_failures: Vec<String> = parsed_receipt_opt
        .as_ref()
        .and_then(|r| r.failures.as_ref())
        .cloned()
        .unwrap_or_default();

    // Collect persisted trajectory check attempts & disclosures without ever overwriting them
    // with repeated attempts or caller-supplied disclosures (#2952).
    let mut persisted_check_statuses: BTreeMap<String, Vec<TrajectoryCheckStatus>> =
        BTreeMap::new();
    let mut persisted_disclosures: BTreeMap<String, BTreeSet<RetainedCheckObservation>> =
        BTreeMap::new();
    let mut persisted_env_assumptions: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    if let Some(ref traj) = traj_opt {
        for chk in &traj.checks {
            let name = chk.name.trim().to_string();
            if name.is_empty() {
                continue;
            }
            persisted_check_statuses
                .entry(name.clone())
                .or_default()
                .push(chk.status.clone());
            let status_str = match chk.status {
                TrajectoryCheckStatus::Passed => "passed",
                TrajectoryCheckStatus::Failed => "failed",
                TrajectoryCheckStatus::Partial => "partial",
                TrajectoryCheckStatus::Unavailable => "unavailable",
            };
            persisted_disclosures
                .entry(name)
                .or_default()
                .insert(RetainedCheckObservation {
                    source: "persisted_trajectory_check".to_string(),
                    status: Some(status_str.to_string()),
                    supports_obligations: Vec::new(),
                    does_not_establish: Vec::new(),
                    out_of_scope_properties: Vec::new(),
                    evidence_producer: None,
                    artifact_ref: None,
                });
        }
        for disc in &traj.check_disclosures {
            let check_id = disc.check_name.trim().to_string();
            if check_id.is_empty() {
                continue;
            }
            let mut supports: Vec<String> = disc
                .supports
                .iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            supports.sort();
            supports.dedup();
            let mut does_not: Vec<String> = disc
                .does_not_establish
                .iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            does_not.sort();
            does_not.dedup();
            let mut oos: Vec<String> = disc
                .out_of_scope
                .iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            oos.sort();
            oos.dedup();
            for env in &disc.environmental_assumptions {
                if !env.trim().is_empty() {
                    persisted_env_assumptions
                        .entry(check_id.clone())
                        .or_default()
                        .insert(env.trim().to_string());
                }
            }
            persisted_disclosures
                .entry(check_id)
                .or_default()
                .insert(RetainedCheckObservation {
                    source: "persisted_trajectory".to_string(),
                    status: None,
                    supports_obligations: supports,
                    does_not_establish: does_not,
                    out_of_scope_properties: oos,
                    evidence_producer: disc.evidence_producer.clone(),
                    artifact_ref: None,
                });
        }
    }

    let mut caller_disclosures: BTreeMap<String, BTreeSet<RetainedCheckObservation>> =
        BTreeMap::new();
    let mut caller_env_assumptions: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut caller_command_refs: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for disc in &query.executed_check_disclosures {
        let check_id = disc.check_id.trim().to_string();
        if check_id.is_empty() {
            continue;
        }
        let mut supports: Vec<String> = disc
            .supports_obligations
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        supports.sort();
        supports.dedup();
        let mut does_not: Vec<String> = disc
            .does_not_establish
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        does_not.sort();
        does_not.dedup();
        let mut oos: Vec<String> = disc
            .out_of_scope_properties
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        oos.sort();
        oos.dedup();
        for env in &disc.unverified_environmental_assumptions {
            if !env.trim().is_empty() {
                caller_env_assumptions
                    .entry(check_id.clone())
                    .or_default()
                    .insert(env.trim().to_string());
            }
        }
        if let Some(cmd) = disc
            .command_ref
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            caller_command_refs
                .entry(check_id.clone())
                .or_default()
                .insert(cmd.to_string());
        }
        caller_disclosures
            .entry(check_id)
            .or_default()
            .insert(RetainedCheckObservation {
                source: "caller_query".to_string(),
                status: None,
                supports_obligations: supports,
                does_not_establish: does_not,
                out_of_scope_properties: oos,
                evidence_producer: disc.evidence_producer.clone(),
                artifact_ref: disc.artifact_ref.clone(),
            });
    }

    // Build check-to-requirement exact coverage index (`canonical_req_id -> check_ids`)
    // and check failure index before projecting requirements (#2952).
    let mut explicitly_out_of_scope_properties: BTreeSet<String> = BTreeSet::new();
    let mut environmental_assumptions_unverified: BTreeSet<String> = BTreeSet::new();
    environmental_assumptions_unverified.insert("unstated_human_semantic_preferences".to_string());
    let mut coverage_limitations: BTreeSet<String> = BTreeSet::new();

    let raw_hooks = plan_opt
        .as_ref()
        .map(|p| p.proof_hooks.clone())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| vec!["decapod validate".to_string()]);
    let hooks: Vec<String> = raw_hooks
        .into_iter()
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();

    let mut local_checks = Vec::new();
    let mut covering_checks_by_req_key: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut failed_checks_by_req_key: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    for hook in &hooks {
        let mut retained: BTreeSet<RetainedCheckObservation> = BTreeSet::new();
        let persisted_obs = persisted_disclosures.get(hook);
        let caller_obs = caller_disclosures.get(hook);
        if let Some(p) = persisted_obs {
            retained.extend(p.iter().cloned());
        }
        if let Some(c) = caller_obs {
            retained.extend(c.iter().cloned());
        }

        // Separate persisted trajectory disclosures from caller-supplied descriptions.
        let persisted_disc_only: Vec<&RetainedCheckObservation> = persisted_obs
            .map(|s| {
                s.iter()
                    .filter(|o| o.source == "persisted_trajectory")
                    .collect()
            })
            .unwrap_or_default();
        let caller_disc_only: Vec<&RetainedCheckObservation> =
            caller_obs.map(|s| s.iter().collect()).unwrap_or_default();

        // Detect contradictory disclosures or conflicting attempt statuses without overwriting.
        let all_supported_keys: BTreeSet<String> = retained
            .iter()
            .flat_map(|o| o.supports_obligations.iter())
            .filter_map(|s| canonical_exact_requirement_id(s))
            .collect();
        let all_does_not_keys: BTreeSet<String> = retained
            .iter()
            .flat_map(|o| o.does_not_establish.iter())
            .filter_map(|s| canonical_exact_requirement_id(s))
            .collect();
        let mut contradictory = !all_supported_keys.is_disjoint(&all_does_not_keys);

        if persisted_disc_only.len() > 1 || caller_disc_only.len() > 1 {
            let distinct_supports: BTreeSet<&Vec<String>> = persisted_disc_only
                .iter()
                .chain(caller_disc_only.iter())
                .map(|o| &o.supports_obligations)
                .collect();
            let distinct_producers: BTreeSet<&Option<String>> = persisted_disc_only
                .iter()
                .chain(caller_disc_only.iter())
                .filter(|o| o.evidence_producer.is_some())
                .map(|o| &o.evidence_producer)
                .collect();
            if distinct_supports.len() > 1 || distinct_producers.len() > 1 {
                contradictory = true;
            }
        }
        if !persisted_disc_only.is_empty() && !caller_disc_only.is_empty() {
            let persisted_supports: BTreeSet<&str> = persisted_disc_only
                .iter()
                .flat_map(|o| o.supports_obligations.iter().map(String::as_str))
                .collect();
            let caller_supports: BTreeSet<&str> = caller_disc_only
                .iter()
                .flat_map(|o| o.supports_obligations.iter().map(String::as_str))
                .collect();
            let persisted_producers: BTreeSet<&str> = persisted_disc_only
                .iter()
                .filter_map(|o| o.evidence_producer.as_deref())
                .collect();
            let caller_producers: BTreeSet<&str> = caller_disc_only
                .iter()
                .filter_map(|o| o.evidence_producer.as_deref())
                .collect();
            if persisted_supports != caller_supports
                || (!persisted_producers.is_empty()
                    && !caller_producers.is_empty()
                    && persisted_producers != caller_producers)
            {
                contradictory = true;
            }
        }

        let attempt_statuses = persisted_check_statuses.get(hook);
        let has_attempt_fail = attempt_statuses.is_some_and(|s| {
            s.iter()
                .any(|st| matches!(st, TrajectoryCheckStatus::Failed))
        });
        let has_attempt_pass = attempt_statuses.is_some_and(|s| {
            s.iter()
                .any(|st| matches!(st, TrajectoryCheckStatus::Passed))
        });
        let has_attempt_partial = attempt_statuses.is_some_and(|s| {
            s.iter()
                .any(|st| matches!(st, TrajectoryCheckStatus::Partial))
        });
        let has_attempt_unavailable = attempt_statuses.is_some_and(|s| {
            s.iter()
                .any(|st| matches!(st, TrajectoryCheckStatus::Unavailable))
        });
        if has_attempt_fail && has_attempt_pass {
            contradictory = true;
        }
        if contradictory {
            blockers.push(format!("CONTRADICTORY_CHECK_DISCLOSURE:{hook}"));
        }

        let exclusion_reason = query
            .justified_check_exclusions
            .get(hook)
            .map(|r| r.trim().to_string())
            .filter(|r| !r.is_empty());

        // A complete validated suite covers a declared hook only when its verified gate inventory
        // establishes that hook, or the hook IS `decapod validate`, or a legacy single-hook
        // fixture without per-check records or gate_timings is being evaluated (#2952).
        let receipt_mentions_hook_failure = receipt_failures
            .iter()
            .any(|f| f.trim().eq_ignore_ascii_case(hook) || f.starts_with(&format!("{hook}:")));
        let suite_inventory_covers_hook = receipt_gate_names.contains(hook)
            || hook.eq_ignore_ascii_case("decapod validate")
            || (hooks.len() == 1
                && persisted_check_statuses.is_empty()
                && receipt_gate_names.is_empty()
                && receipt.present);

        let (status, exact_match_for_hook) = if has_attempt_fail || receipt_mentions_hook_failure {
            ("failed", false)
        } else if exclusion_reason.is_some() {
            ("excluded", false)
        } else if attempt_statuses.is_some() {
            if has_attempt_unavailable {
                ("unavailable", false)
            } else if has_attempt_partial {
                ("partial", false)
            } else if assertion_count_unsatisfied {
                ("not_proven", false)
            } else if working_tree_dirty || receipt.stale_vs_head || receipt.forged_or_tampered {
                ("stale", false)
            } else if receipt_verdict == RuleVerdict::Fail && suite_inventory_covers_hook {
                ("failed", false)
            } else {
                ("passed", true)
            }
        } else if suite_inventory_covers_hook {
            if assertion_count_unsatisfied {
                ("not_proven", false)
            } else {
                match receipt_verdict {
                    RuleVerdict::Pass => ("passed", true),
                    RuleVerdict::Fail => ("failed", false),
                    RuleVerdict::Stale => ("stale", false),
                    RuleVerdict::Unverifiable => ("unobserved", false),
                }
            }
        } else {
            // Multiple declared checks with no bound result or verified suite inventory for this
            // hook remain explicitly unobserved rather than inheriting another check's pass.
            blockers.push(format!("UNOBSERVED_DECLARED_CHECK:{hook}"));
            mandatory_uncovered_obligations.insert(format!("declared_check:{hook}"));
            ("unobserved", false)
        };

        // Persisted trajectory disclosures take precedence over caller descriptions; when no
        // persisted disclosure exists, project caller disclosures without granting execution pass.
        let effective_supports: Vec<String> = if !persisted_disc_only.is_empty() {
            persisted_disc_only
                .iter()
                .flat_map(|o| o.supports_obligations.iter().cloned())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect()
        } else {
            caller_disc_only
                .iter()
                .flat_map(|o| o.supports_obligations.iter().cloned())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect()
        };
        let supports_obligations = if effective_supports.is_empty() {
            vec![format!("declared_hook:{hook}")]
        } else {
            effective_supports
        };

        for obl in &supports_obligations {
            if let Some(key) = canonical_exact_requirement_id(obl) {
                covering_checks_by_req_key
                    .entry(key.clone())
                    .or_default()
                    .insert(hook.clone());
                if status == "failed" {
                    failed_checks_by_req_key
                        .entry(key)
                        .or_default()
                        .insert(hook.clone());
                }
            }
            if let Some(legacy) = strip_legacy_requirement_prefix(obl) {
                covering_checks_by_req_key
                    .entry(legacy.clone())
                    .or_default()
                    .insert(hook.clone());
                if status == "failed" {
                    failed_checks_by_req_key
                        .entry(legacy)
                        .or_default()
                        .insert(hook.clone());
                }
            }
        }

        let mut does_not_establish: BTreeSet<String> = retained
            .iter()
            .flat_map(|o| o.does_not_establish.iter().cloned())
            .collect();
        does_not_establish.insert("unstated_human_semantic_intent".to_string());

        let mut unverified_env: BTreeSet<String> = BTreeSet::new();
        if let Some(envs) = persisted_env_assumptions.get(hook) {
            unverified_env.extend(envs.iter().cloned());
        }
        if let Some(envs) = caller_env_assumptions.get(hook) {
            unverified_env.extend(envs.iter().cloned());
        }
        unverified_env.insert("unobserved_runtime_environment_assumptions".to_string());

        let out_of_scope: Vec<String> = retained
            .iter()
            .flat_map(|o| o.out_of_scope_properties.iter().cloned())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        for prop in &out_of_scope {
            explicitly_out_of_scope_properties.insert(prop.clone());
        }
        for env in &unverified_env {
            environmental_assumptions_unverified.insert(env.clone());
        }
        for lim in &does_not_establish {
            coverage_limitations.insert(format!("{hook} does not establish {lim}"));
        }

        let evidence_producer = persisted_disc_only
            .iter()
            .filter_map(|o| o.evidence_producer.clone())
            .next()
            .or_else(|| {
                caller_disc_only
                    .iter()
                    .filter_map(|o| o.evidence_producer.clone())
                    .next()
            });
        let receipt_ref = caller_disc_only
            .iter()
            .filter_map(|o| o.artifact_ref.clone())
            .next()
            .or_else(|| {
                if suite_inventory_covers_hook {
                    receipt.receipt_hash.clone()
                } else {
                    None
                }
            });
        let command_ref = caller_command_refs
            .get(hook)
            .and_then(|s| s.iter().next().cloned())
            .or_else(|| Some(hook.clone()));

        local_checks.push(PlannedCheckProjection {
            check_id: hook.clone(),
            category: "local_proof_hook".to_string(),
            scope: "single_worktree".to_string(),
            status: status.to_string(),
            exact_candidate_match: exact_match_for_hook,
            freshness: if status == "unobserved" {
                EvidenceFreshness::Missing
            } else {
                receipt_freshness
            },
            receipt_ref,
            supports_obligations,
            does_not_establish: does_not_establish.into_iter().collect(),
            unverified_environmental_assumptions: unverified_env.into_iter().collect(),
            out_of_scope_properties: out_of_scope,
            evidence_producer,
            command_ref,
            retained_observations: retained.into_iter().collect(),
            contradictory_disclosures: contradictory,
            exclusion_reason,
        });
    }

    // Surface extra checks observed in persisted trajectory or caller disclosures that are
    // not listed in `plan.proof_hooks`, keeping order deterministic and never replacing
    // persisted trajectory observations with caller-supplied descriptions (#2952).
    let extra_check_ids: BTreeSet<String> = persisted_disclosures
        .keys()
        .chain(caller_disclosures.keys())
        .filter(|cid| !hooks.iter().any(|h| h == *cid))
        .cloned()
        .collect();
    for check_id in extra_check_ids {
        let mut retained: BTreeSet<RetainedCheckObservation> = BTreeSet::new();
        let persisted_obs = persisted_disclosures.get(&check_id);
        let caller_obs = caller_disclosures.get(&check_id);
        if let Some(p) = persisted_obs {
            retained.extend(p.iter().cloned());
        }
        if let Some(c) = caller_obs {
            retained.extend(c.iter().cloned());
        }
        let persisted_disc_only: Vec<&RetainedCheckObservation> = persisted_obs
            .map(|s| {
                s.iter()
                    .filter(|o| o.source == "persisted_trajectory")
                    .collect()
            })
            .unwrap_or_default();
        let caller_disc_only: Vec<&RetainedCheckObservation> =
            caller_obs.map(|s| s.iter().collect()).unwrap_or_default();

        let all_supported_keys: BTreeSet<String> = retained
            .iter()
            .flat_map(|o| o.supports_obligations.iter())
            .filter_map(|s| canonical_exact_requirement_id(s))
            .collect();
        let all_does_not_keys: BTreeSet<String> = retained
            .iter()
            .flat_map(|o| o.does_not_establish.iter())
            .filter_map(|s| canonical_exact_requirement_id(s))
            .collect();
        let attempt_statuses = persisted_check_statuses.get(&check_id);
        let has_fail = attempt_statuses.is_some_and(|s| {
            s.iter()
                .any(|st| matches!(st, TrajectoryCheckStatus::Failed))
        });
        let has_pass = attempt_statuses.is_some_and(|s| {
            s.iter()
                .any(|st| matches!(st, TrajectoryCheckStatus::Passed))
        });
        let contradictory = !all_supported_keys.is_disjoint(&all_does_not_keys)
            || (has_fail && has_pass)
            || (!persisted_disc_only.is_empty()
                && !caller_disc_only.is_empty()
                && persisted_disc_only
                    .iter()
                    .flat_map(|o| o.supports_obligations.iter())
                    .collect::<BTreeSet<_>>()
                    != caller_disc_only
                        .iter()
                        .flat_map(|o| o.supports_obligations.iter())
                        .collect::<BTreeSet<_>>());
        if contradictory {
            blockers.push(format!("CONTRADICTORY_CHECK_DISCLOSURE:{check_id}"));
        }

        let status = if has_fail {
            "failed"
        } else if assertion_count_unsatisfied {
            "not_proven"
        } else if has_pass {
            if working_tree_dirty || receipt.stale_vs_head || receipt.forged_or_tampered {
                "stale"
            } else {
                "passed"
            }
        } else {
            "observed"
        };

        let supports_obligations: Vec<String> = if !persisted_disc_only.is_empty() {
            persisted_disc_only
                .iter()
                .flat_map(|o| o.supports_obligations.iter().cloned())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect()
        } else {
            caller_disc_only
                .iter()
                .flat_map(|o| o.supports_obligations.iter().cloned())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect()
        };
        for obl in &supports_obligations {
            if let Some(key) = canonical_exact_requirement_id(obl) {
                covering_checks_by_req_key
                    .entry(key.clone())
                    .or_default()
                    .insert(check_id.clone());
                if status == "failed" {
                    failed_checks_by_req_key
                        .entry(key)
                        .or_default()
                        .insert(check_id.clone());
                }
            }
            if let Some(legacy) = strip_legacy_requirement_prefix(obl) {
                covering_checks_by_req_key
                    .entry(legacy.clone())
                    .or_default()
                    .insert(check_id.clone());
                if status == "failed" {
                    failed_checks_by_req_key
                        .entry(legacy)
                        .or_default()
                        .insert(check_id.clone());
                }
            }
        }

        let does_not: Vec<String> = retained
            .iter()
            .flat_map(|o| o.does_not_establish.iter().cloned())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let oos: Vec<String> = retained
            .iter()
            .flat_map(|o| o.out_of_scope_properties.iter().cloned())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut envs: BTreeSet<String> = BTreeSet::new();
        if let Some(e) = persisted_env_assumptions.get(&check_id) {
            envs.extend(e.iter().cloned());
        }
        if let Some(e) = caller_env_assumptions.get(&check_id) {
            envs.extend(e.iter().cloned());
        }
        for prop in &oos {
            explicitly_out_of_scope_properties.insert(prop.clone());
        }
        for env in &envs {
            environmental_assumptions_unverified.insert(env.clone());
        }
        for lim in &does_not {
            coverage_limitations.insert(format!("{check_id} does not establish {lim}"));
        }
        local_checks.push(PlannedCheckProjection {
            check_id: check_id.clone(),
            category: "declared_executed_check".to_string(),
            scope: "declared_check_scope".to_string(),
            status: status.to_string(),
            exact_candidate_match: status == "passed" && receipt_verdict == RuleVerdict::Pass,
            freshness: receipt_freshness,
            receipt_ref: caller_disc_only
                .iter()
                .filter_map(|o| o.artifact_ref.clone())
                .next(),
            supports_obligations,
            does_not_establish: does_not,
            unverified_environmental_assumptions: envs.into_iter().collect(),
            out_of_scope_properties: oos,
            evidence_producer: persisted_disc_only
                .iter()
                .filter_map(|o| o.evidence_producer.clone())
                .next()
                .or_else(|| {
                    caller_disc_only
                        .iter()
                        .filter_map(|o| o.evidence_producer.clone())
                        .next()
                }),
            command_ref: caller_command_refs
                .get(&check_id)
                .and_then(|s| s.iter().next().cloned()),
            retained_observations: retained.into_iter().collect(),
            contradictory_disclosures: contradictory,
            exclusion_reason: None,
        });
    }

    // 3. Requirement coverage, predeclared criteria, and challenge accountability (#1730 / #1768 / #2036 / #2952)
    // Never infer delegated_owner from list order when multiple distinct todo_ids exist.
    let unambiguous_delegated_owner: Option<String> = query
        .expected_task_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            plan_opt.as_ref().and_then(|p| {
                let unique: BTreeSet<String> = p
                    .todo_ids
                    .iter()
                    .map(|t| t.trim().to_string())
                    .filter(|t| !t.is_empty())
                    .collect();
                if unique.len() == 1 {
                    unique.into_iter().next()
                } else {
                    None
                }
            })
        });

    if let Some(ref plan) = plan_opt {
        for criterion in &plan.acceptance_criteria {
            for rev in &criterion.revision_history {
                assumption_changes.push(format!(
                    "plan_criterion:{}@v{} ({:?}): {}",
                    criterion.criterion_id, rev.version, rev.authority, rev.impact
                ));
            }
            let fresh_for_version = criterion.proven_version == Some(criterion.version)
                && !criterion.current_proof_refs.is_empty();
            if !fresh_for_version {
                mandatory_uncovered_obligations
                    .insert(format!("plan_criterion:{}", criterion.criterion_id));
                if !criterion.revision_history.is_empty() {
                    blockers.push(format!(
                        "CRITERION_REVISED_PROOF_STALE:{}",
                        criterion.criterion_id
                    ));
                } else {
                    blockers.push(format!("CRITERION_UNPROVEN:{}", criterion.criterion_id));
                }
            }
        }
    }

    let mut claim_rows_by_id: BTreeMap<String, RequirementCoverageEntry> = BTreeMap::new();
    if let Some(ref doc) = doc {
        for (claim_id, claim) in &doc.claims {
            let missing_criteria = claim.falsifier.trim().is_empty();
            if missing_criteria {
                blockers.push(format!("MISSING_ACCEPTANCE_CRITERIA:{claim_id}"));
            }
            let mut historical_observations: Vec<HistoricalRevisionObservation> = Vec::new();
            for rev in &claim.criteria_revisions {
                assumption_changes.push(format!(
                    "claim:{claim_id}@v{} ({}): {}",
                    rev.version, rev.authority, rev.impact
                ));
                let prior_version = rev.version.saturating_sub(1).max(1);
                for old_ref in &rev.invalidated_proof_refs {
                    if !old_ref.trim().is_empty() {
                        historical_observations.push(HistoricalRevisionObservation {
                            criterion_version: prior_version,
                            proof_ref: old_ref.clone(),
                            status: "historical_prior_revision".to_string(),
                        });
                    }
                }
            }
            historical_observations.sort();
            historical_observations.dedup();

            let open_challenges = claim.open_challenge_ids();
            for ch_id in &open_challenges {
                let tag = format!("OPEN_CLAIM_CHALLENGE:{claim_id}:{ch_id}");
                open_claim_challenges.push(tag.clone());
                blockers.push(tag);
            }
            let invalidated_refs = claim.all_invalidated_proof_refs();
            let applicable_proof_refs: Vec<String> = claim
                .proof_refs
                .iter()
                .filter(|r| !r.trim().is_empty() && !invalidated_refs.contains(*r))
                .cloned()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            let has_stale_invalidated_proof = claim
                .proof_refs
                .iter()
                .any(|r| invalidated_refs.contains(r));
            let has_applicable_proof = !applicable_proof_refs.is_empty();
            let criterion_revised_without_fresh_proof =
                !claim.criteria_revisions.is_empty() && !has_applicable_proof;
            if criterion_revised_without_fresh_proof || has_stale_invalidated_proof {
                blockers.push(format!("CRITERION_REVISED_PROOF_STALE:{claim_id}"));
            }

            let claim_key = canonical_exact_requirement_id(claim_id).unwrap_or_default();
            let covering_checks: Vec<String> = covering_checks_by_req_key
                .get(&claim_key)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .collect();
            let covering_check_failed = failed_checks_by_req_key
                .get(&claim_key)
                .is_some_and(|s| !s.is_empty());

            let status = if !open_challenges.is_empty() {
                "challenged_blocked"
            } else if covering_check_failed || receipt_verdict == RuleVerdict::Fail {
                "failed"
            } else if criterion_revised_without_fresh_proof || has_stale_invalidated_proof {
                "stale"
            } else if assertion_count_unsatisfied || missing_criteria {
                "not_proven"
            } else if !has_applicable_proof {
                "uncovered"
            } else if receipt_verdict == RuleVerdict::Pass
                && matches!(
                    claim.status.to_ascii_lowercase().as_str(),
                    "supported" | "verified" | "proven"
                )
            {
                "proven"
            } else if receipt_verdict == RuleVerdict::Stale {
                "stale"
            } else {
                "not_proven"
            };
            let evidence_status = match status {
                "proven" => "satisfied",
                "failed" => "failed",
                "stale" => "stale",
                "uncovered" => "unobserved",
                _ => "not_proven",
            };
            if status != "proven" {
                blockers.push(format!("REQUIREMENT_NOT_PROVEN:{claim_id}"));
                mandatory_uncovered_obligations.insert(claim_id.clone());
            }
            let admissible_falsifiers = if claim.admissible_falsifiers.is_empty() {
                if claim.falsifier.trim().is_empty() {
                    Vec::new()
                } else {
                    vec![claim.falsifier.clone()]
                }
            } else {
                claim.admissible_falsifiers.clone()
            };
            let correction_ids = claim
                .corrections
                .iter()
                .map(|c| c.correction_id.clone())
                .collect();
            let entry = RequirementCoverageEntry {
                requirement_id: claim_id.clone(),
                source_revision: lineage.instruction_revision.clone(),
                derived_claim: Some(claim.statement.clone()),
                delegated_owner: unambiguous_delegated_owner.clone(),
                required_checks: hooks.clone(),
                proof_refs: claim.proof_refs.clone(),
                status: status.to_string(),
                missing_mapping: false,
                missing_acceptance_criteria: missing_criteria,
                zero_assertion_warning: zero_assertions,
                mapping_status: Some("mapped".to_string()),
                mapped_claim_ids: vec![claim_id.clone()],
                covering_checks,
                evidence_status: Some(evidence_status.to_string()),
                applicable_proof_refs,
                historical_observations,
                accepted_user_outcome: claim.accepted_user_outcome.clone().or_else(|| {
                    plan_opt.as_ref().and_then(|p| {
                        p.accepted_user_outcome
                            .clone()
                            .or_else(|| p.original_request.clone())
                    })
                }),
                derived_duties: claim.derived_duties.clone(),
                candidate_interpretation: claim.candidate_interpretation.clone().or_else(|| {
                    plan_opt
                        .as_ref()
                        .and_then(|p| p.candidate_interpretation.clone())
                }),
                acceptance_criteria: claim.acceptance_criteria.clone(),
                admissible_falsifiers,
                evidence_producer: claim.evidence_producer.clone(),
                criterion_version: claim.criterion_version,
                open_challenge_ids: open_challenges,
                correction_ids,
            };
            claim_rows_by_id.insert(claim_id.clone(), entry.clone());
            requirement_coverage.push(entry);
        }
    }

    // Explicitly resolve every accepted requirement by exact identity & explicit mappings —
    // NEVER by substring matching (e.g., `R10` or `archive-R1` cannot cover `R1`) (#2952).
    // Include accepted plan criteria in the union so a caller query cannot narrow the accepted set.
    let mut canonical_accepted_reqs: BTreeSet<String> = query
        .accepted_requirements
        .iter()
        .map(|r| r.trim().to_string())
        .filter(|r| !r.is_empty())
        .collect();
    if let Some(ref plan) = plan_opt {
        for criterion in &plan.acceptance_criteria {
            let cid = criterion.criterion_id.trim();
            if !cid.is_empty() {
                canonical_accepted_reqs.insert(cid.to_string());
            }
        }
    }
    for req_id in &canonical_accepted_reqs {
        match resolve_requirement_mapping(
            req_id,
            doc.as_ref(),
            plan_opt.as_ref(),
            &db_state.obligations,
            &query.explicit_requirement_mappings,
        ) {
            RequirementMatchOutcome::Unmapped => {
                blockers.push(format!("UNCOVERED_ACCEPTED_REQUIREMENT:{req_id}"));
                mandatory_uncovered_obligations.insert(req_id.clone());
                requirement_coverage.push(RequirementCoverageEntry {
                    requirement_id: req_id.clone(),
                    source_revision: lineage.instruction_revision.clone(),
                    derived_claim: None,
                    delegated_owner: None,
                    required_checks: Vec::new(),
                    proof_refs: Vec::new(),
                    status: "uncovered".to_string(),
                    missing_mapping: true,
                    missing_acceptance_criteria: true,
                    zero_assertion_warning: zero_assertions,
                    mapping_status: Some("unmapped".to_string()),
                    mapped_claim_ids: Vec::new(),
                    covering_checks: Vec::new(),
                    evidence_status: Some("unobserved".to_string()),
                    applicable_proof_refs: Vec::new(),
                    historical_observations: Vec::new(),
                    accepted_user_outcome: plan_opt.as_ref().and_then(|p| {
                        p.accepted_user_outcome
                            .clone()
                            .or_else(|| p.original_request.clone())
                    }),
                    derived_duties: Vec::new(),
                    candidate_interpretation: None,
                    acceptance_criteria: Vec::new(),
                    admissible_falsifiers: Vec::new(),
                    evidence_producer: None,
                    criterion_version: None,
                    open_challenge_ids: Vec::new(),
                    correction_ids: Vec::new(),
                });
            }
            RequirementMatchOutcome::AmbiguousAlias { candidates, .. } => {
                blockers.push(format!("AMBIGUOUS_REQUIREMENT_ALIAS:{req_id}"));
                mandatory_uncovered_obligations.insert(req_id.clone());
                requirement_coverage.push(RequirementCoverageEntry {
                    requirement_id: req_id.clone(),
                    source_revision: lineage.instruction_revision.clone(),
                    derived_claim: None,
                    delegated_owner: None,
                    required_checks: Vec::new(),
                    proof_refs: Vec::new(),
                    status: "ambiguous_alias".to_string(),
                    missing_mapping: true,
                    missing_acceptance_criteria: true,
                    zero_assertion_warning: zero_assertions,
                    mapping_status: Some("ambiguous_alias".to_string()),
                    mapped_claim_ids: candidates,
                    covering_checks: Vec::new(),
                    evidence_status: Some("ambiguous_alias".to_string()),
                    applicable_proof_refs: Vec::new(),
                    historical_observations: Vec::new(),
                    accepted_user_outcome: plan_opt.as_ref().and_then(|p| {
                        p.accepted_user_outcome
                            .clone()
                            .or_else(|| p.original_request.clone())
                    }),
                    derived_duties: Vec::new(),
                    candidate_interpretation: None,
                    acceptance_criteria: Vec::new(),
                    admissible_falsifiers: Vec::new(),
                    evidence_producer: None,
                    criterion_version: None,
                    open_challenge_ids: Vec::new(),
                    correction_ids: Vec::new(),
                });
            }
            RequirementMatchOutcome::Mapped {
                matched_claim_ids,
                matched_obligation_ids,
                matched_plan_criteria,
                ..
            } => {
                let exact_existing_idx = requirement_coverage
                    .iter()
                    .position(|r| r.requirement_id == *req_id);
                let req_key = canonical_exact_requirement_id(req_id).unwrap_or_default();
                let mut agg_checks: BTreeSet<String> = covering_checks_by_req_key
                    .get(&req_key)
                    .cloned()
                    .unwrap_or_default();
                let mut agg_failed = failed_checks_by_req_key
                    .get(&req_key)
                    .is_some_and(|s| !s.is_empty());
                let mut agg_proof_refs: BTreeSet<String> = BTreeSet::new();
                let mut agg_applicable_refs: BTreeSet<String> = BTreeSet::new();
                let mut agg_historical: BTreeSet<HistoricalRevisionObservation> = BTreeSet::new();
                let mut agg_open_challenges: BTreeSet<String> = BTreeSet::new();
                let mut agg_corrections: BTreeSet<String> = BTreeSet::new();
                let mut any_claim_failed = false;
                let mut any_claim_stale = false;
                let mut any_claim_challenged = false;
                let mut any_claim_unproven = false;
                let mut all_claims_proven = !matched_claim_ids.is_empty();

                for cid in &matched_claim_ids {
                    if let Some(row) = claim_rows_by_id.get(cid) {
                        agg_checks.extend(row.covering_checks.iter().cloned());
                        agg_proof_refs.extend(row.proof_refs.iter().cloned());
                        agg_applicable_refs.extend(row.applicable_proof_refs.iter().cloned());
                        agg_historical.extend(row.historical_observations.iter().cloned());
                        agg_open_challenges.extend(row.open_challenge_ids.iter().cloned());
                        agg_corrections.extend(row.correction_ids.iter().cloned());
                        match row.status.as_str() {
                            "proven" => {}
                            "failed" => {
                                any_claim_failed = true;
                                all_claims_proven = false;
                            }
                            "stale" => {
                                any_claim_stale = true;
                                all_claims_proven = false;
                            }
                            "challenged_blocked" => {
                                any_claim_challenged = true;
                                all_claims_proven = false;
                            }
                            _ => {
                                any_claim_unproven = true;
                                all_claims_proven = false;
                            }
                        }
                    }
                    if let Some(ck) = canonical_exact_requirement_id(cid)
                        && failed_checks_by_req_key
                            .get(&ck)
                            .is_some_and(|s| !s.is_empty())
                    {
                        agg_failed = true;
                    }
                }

                // Include plan criterion proof/revision history when matched via plan criterion.
                let mut any_plan_crit_stale = false;
                let mut any_plan_crit_unproven = false;
                let mut all_plan_crit_proven = !matched_plan_criteria.is_empty();
                if let Some(ref plan) = plan_opt {
                    for crit_id in &matched_plan_criteria {
                        if let Some(crit) = plan
                            .acceptance_criteria
                            .iter()
                            .find(|c| c.criterion_id == *crit_id)
                        {
                            for rev in &crit.revision_history {
                                let prior_v = rev.version.saturating_sub(1).max(1);
                                for old_ref in &rev.invalidated_proof_refs {
                                    agg_historical.insert(HistoricalRevisionObservation {
                                        criterion_version: prior_v,
                                        proof_ref: old_ref.clone(),
                                        status: "historical_prior_revision".to_string(),
                                    });
                                }
                            }
                            if crit.proven_version == Some(crit.version)
                                && !crit.current_proof_refs.is_empty()
                            {
                                agg_proof_refs.extend(crit.current_proof_refs.iter().cloned());
                                agg_applicable_refs.extend(crit.current_proof_refs.iter().cloned());
                            } else {
                                all_plan_crit_proven = false;
                                if !crit.revision_history.is_empty() {
                                    any_plan_crit_stale = true;
                                } else {
                                    any_plan_crit_unproven = true;
                                }
                            }
                        }
                    }
                }

                // Check canonical obligation proof status (met without current proof stays unproven).
                let mut met_without_proof = false;
                let mut obl_proven = false;
                for oid in &matched_obligation_ids {
                    if let Some(obl) = db_state.obligations.iter().find(|o| o.id == *oid) {
                        if obl.status.eq_ignore_ascii_case("met") {
                            if obligation_has_current_proof(
                                obl,
                                doc.as_ref(),
                                snapshot.worktree.head_commit.as_deref(),
                            ) {
                                obl_proven = true;
                                agg_proof_refs.extend(obl.required_proofs.iter().cloned());
                                agg_applicable_refs.extend(obl.required_proofs.iter().cloned());
                            } else {
                                met_without_proof = true;
                            }
                        } else {
                            any_claim_unproven = true;
                        }
                    }
                }

                if let Some(idx) = exact_existing_idx {
                    let row = &mut requirement_coverage[idx];
                    row.mapped_claim_ids = if matched_claim_ids.is_empty() {
                        row.mapped_claim_ids.clone()
                    } else {
                        matched_claim_ids
                    };
                    row.covering_checks = agg_checks.into_iter().collect();
                    row.applicable_proof_refs = agg_applicable_refs.into_iter().collect();
                    row.historical_observations = agg_historical.into_iter().collect();
                    if (row.mapped_claim_ids.len() > 1 && !all_claims_proven)
                        || any_plan_crit_stale
                        || any_plan_crit_unproven
                        || agg_failed
                    {
                        row.status = if any_claim_challenged {
                            "challenged_blocked".to_string()
                        } else if any_claim_failed || agg_failed {
                            "failed".to_string()
                        } else if any_claim_stale || any_plan_crit_stale {
                            "stale".to_string()
                        } else {
                            "not_proven".to_string()
                        };
                        row.evidence_status = Some(if row.status == "challenged_blocked" {
                            "not_proven".to_string()
                        } else {
                            row.status.clone()
                        });
                        blockers.push(format!("REQUIREMENT_NOT_PROVEN:{req_id}"));
                        mandatory_uncovered_obligations.insert(req_id.clone());
                    }
                } else {
                    let (status, evidence_status) = if any_claim_challenged {
                        ("challenged_blocked", "not_proven")
                    } else if any_claim_failed || agg_failed || receipt_verdict == RuleVerdict::Fail
                    {
                        ("failed", "failed")
                    } else if any_claim_stale || any_plan_crit_stale {
                        ("stale", "stale")
                    } else if met_without_proof
                        && matched_claim_ids.is_empty()
                        && matched_plan_criteria.is_empty()
                    {
                        ("not_proven", "met_without_current_proof")
                    } else if assertion_count_unsatisfied {
                        ("not_proven", "not_proven")
                    } else if (all_claims_proven && !any_plan_crit_unproven)
                        || (matched_claim_ids.is_empty() && all_plan_crit_proven)
                        || (matched_claim_ids.is_empty()
                            && matched_plan_criteria.is_empty()
                            && obl_proven
                            && receipt_verdict == RuleVerdict::Pass)
                    {
                        ("proven", "satisfied")
                    } else if any_claim_unproven || any_plan_crit_unproven {
                        ("not_proven", "not_proven")
                    } else if receipt_verdict == RuleVerdict::Stale {
                        ("stale", "stale")
                    } else {
                        ("not_proven", "not_proven")
                    };
                    if status != "proven" {
                        blockers.push(format!("REQUIREMENT_NOT_PROVEN:{req_id}"));
                        mandatory_uncovered_obligations.insert(req_id.clone());
                    }
                    let primary_claim = matched_claim_ids
                        .first()
                        .and_then(|cid| claim_rows_by_id.get(cid));
                    requirement_coverage.push(RequirementCoverageEntry {
                        requirement_id: req_id.clone(),
                        source_revision: lineage.instruction_revision.clone(),
                        derived_claim: primary_claim.and_then(|r| r.derived_claim.clone()),
                        delegated_owner: unambiguous_delegated_owner.clone(),
                        required_checks: hooks.clone(),
                        proof_refs: agg_proof_refs.into_iter().collect(),
                        status: status.to_string(),
                        missing_mapping: false,
                        missing_acceptance_criteria: primary_claim
                            .map(|r| r.missing_acceptance_criteria)
                            .unwrap_or(false),
                        zero_assertion_warning: zero_assertions,
                        mapping_status: Some("mapped".to_string()),
                        mapped_claim_ids,
                        covering_checks: agg_checks.into_iter().collect(),
                        evidence_status: Some(evidence_status.to_string()),
                        applicable_proof_refs: agg_applicable_refs.into_iter().collect(),
                        historical_observations: agg_historical.into_iter().collect(),
                        accepted_user_outcome: primary_claim
                            .and_then(|r| r.accepted_user_outcome.clone())
                            .or_else(|| {
                                plan_opt.as_ref().and_then(|p| {
                                    p.accepted_user_outcome
                                        .clone()
                                        .or_else(|| p.original_request.clone())
                                })
                            }),
                        derived_duties: primary_claim
                            .map(|r| r.derived_duties.clone())
                            .unwrap_or_default(),
                        candidate_interpretation: primary_claim
                            .and_then(|r| r.candidate_interpretation.clone()),
                        acceptance_criteria: primary_claim
                            .map(|r| r.acceptance_criteria.clone())
                            .unwrap_or_default(),
                        admissible_falsifiers: primary_claim
                            .map(|r| r.admissible_falsifiers.clone())
                            .unwrap_or_default(),
                        evidence_producer: primary_claim.and_then(|r| r.evidence_producer.clone()),
                        criterion_version: primary_claim.and_then(|r| r.criterion_version),
                        open_challenge_ids: agg_open_challenges.into_iter().collect(),
                        correction_ids: agg_corrections.into_iter().collect(),
                    });
                }
            }
        }
    }

    // Backfill uncovered mandatory obligations into local checks' `does_not_establish`
    // and keep both collections canonically ordered (invariant to input reordering).
    for chk in &mut local_checks {
        if chk.category == "local_proof_hook" {
            let mut does_not: BTreeSet<String> = chk.does_not_establish.iter().cloned().collect();
            for uncovered in &mandatory_uncovered_obligations {
                let supported_exact = chk.supports_obligations.iter().any(|s| {
                    canonical_exact_requirement_id(s) == canonical_exact_requirement_id(uncovered)
                });
                if !supported_exact {
                    does_not.insert(format!("uncovered_obligation:{uncovered}"));
                }
            }
            for lim in &does_not {
                coverage_limitations.insert(format!("{} does not establish {lim}", chk.check_id));
            }
            chk.does_not_establish = does_not.into_iter().collect();
        }
    }
    requirement_coverage.sort_by(|a, b| a.requirement_id.cmp(&b.requirement_id));
    local_checks.sort_by(|a, b| a.check_id.cmp(&b.check_id));

    if requirement_coverage.is_empty() {
        blockers.push("MISSING_ACCEPTANCE_CRITERIA:no_claims_recorded".to_string());
    }

    let mut joint_integration_checks = Vec::new();
    for jc in &query.joint_checks {
        let head_match = jc
            .observed_head
            .as_deref()
            .zip(snapshot.worktree.head_commit.as_deref())
            .map(|(obs, cur)| obs == cur)
            .unwrap_or(false);
        let base_match = jc
            .observed_base
            .as_deref()
            .zip(snapshot.baseline.pinned_commit.as_deref())
            .map(|(obs, cur)| obs == cur)
            .unwrap_or(true);
        let exact_match = head_match && base_match && !working_tree_dirty;
        let raw_status = jc
            .observed_status
            .as_deref()
            .unwrap_or("unrun")
            .to_ascii_lowercase();
        let status = if raw_status == "passed" && !exact_match {
            "stale"
        } else if raw_status.is_empty() {
            "unrun"
        } else {
            raw_status.as_str()
        };
        if status != "passed" {
            blockers.push(format!(
                "JOINT_CHECK_{}:{}",
                status.to_ascii_uppercase(),
                jc.check_id
            ));
            mandatory_uncovered_obligations.insert(format!("joint_check:{}", jc.check_id));
        }
        joint_integration_checks.push(JointCheckProjection {
            check_id: jc.check_id.clone(),
            participating_tasks: {
                let mut tasks = jc.participating_tasks.clone();
                tasks.sort();
                tasks.dedup();
                tasks
            },
            combined_head: snapshot.worktree.head_commit.clone(),
            combined_base: snapshot.baseline.pinned_commit.clone(),
            producer: jc
                .producer
                .clone()
                .unwrap_or_else(|| "unassigned_joint_verifier".to_string()),
            status: status.to_string(),
            exact_candidate_match: exact_match,
            clean_merge_does_not_prove: true,
        });
    }
    joint_integration_checks.sort_by(|a, b| a.check_id.cmp(&b.check_id));

    // 4. Global constraint relation consistency (#1730 / #1770)
    let relation_consistency = evaluate_constraint_relations(&query.constraint_relations);
    if relation_consistency.status == "failed" {
        blockers.push("CONSTRAINT_RELATION_CONTRADICTION".to_string());
    }

    // 5. Required detector discovery & observed coverage projection (#2147)
    let mut detector_coverage = Vec::new();
    let mut seen_detectors = BTreeSet::new();
    let current_cfg_digest = std::fs::read(repo_root.join(".decapod/config.toml"))
        .map(|b| crate::core::detector_qualification::sha256_prefixed(&b))
        .unwrap_or_default();
    let current_head = snapshot.worktree.head_commit.clone().unwrap_or_default();
    let current_base = snapshot.baseline.pinned_commit.clone().unwrap_or_default();

    for rec in detector_evidence {
        seen_detectors.insert(rec.detector_id.clone());
        let expected_binding = CandidateBinding {
            repository: rec.candidate_binding.repository.clone(),
            base_revision: if rec.candidate_binding.base_revision.is_empty() {
                String::new()
            } else {
                current_base.clone()
            },
            head_revision: if rec.candidate_binding.head_revision.is_empty() {
                String::new()
            } else {
                current_head.clone()
            },
            tree_digest: rec.candidate_binding.tree_digest.clone(),
            configuration_digest: if rec.candidate_binding.configuration_digest.is_empty() {
                String::new()
            } else {
                current_cfg_digest.clone()
            },
        };
        let mut rec_blockers = rec.blockers.clone();
        let mut exact_match = !working_tree_dirty;
        if let Err(stale) = rec.verify_applicability(
            &expected_binding,
            &rec.detector_version,
            &rec.ruleset_digest,
        ) {
            match stale {
                crate::core::detector_qualification::DetectorStalenessReason::CandidateChanged {
                    field,
                    ..
                } => {
                    exact_match = false;
                    rec_blockers.push(format!(
                        "DETECTOR_STALE_CANDIDATE:{}:{field}",
                        rec.detector_id
                    ));
                }
                crate::core::detector_qualification::DetectorStalenessReason::DetectorVersionChanged { .. } => {
                    exact_match = false;
                    rec_blockers.push(format!("DETECTOR_STALE_VERSION:{}", rec.detector_id));
                }
                crate::core::detector_qualification::DetectorStalenessReason::RulesetChanged { .. } => {
                    exact_match = false;
                    rec_blockers.push(format!("DETECTOR_STALE_RULESET:{}", rec.detector_id));
                }
                crate::core::detector_qualification::DetectorStalenessReason::EvidenceClassNotDeterministic => {
                    exact_match = false;
                    rec_blockers.push(format!("DETECTOR_NON_DETERMINISTIC:{}", rec.detector_id));
                }
                crate::core::detector_qualification::DetectorStalenessReason::OutcomeDoesNotPermitCleanReadiness => {}
            }
        }
        if working_tree_dirty && rec.permits_clean_readiness {
            rec_blockers.push(format!("DETECTOR_STALE_DIRTY_WORKTREE:{}", rec.detector_id));
        }
        let status = match &rec.outcome {
            DetectorExecutionOutcome::Clean if exact_match && rec.permits_clean_readiness => {
                "clean"
            }
            DetectorExecutionOutcome::Clean => "stale",
            DetectorExecutionOutcome::ViolationDetected { .. } => "failed",
            DetectorExecutionOutcome::UnexpectedlyEmpty { .. } => "unexpectedly_empty",
            DetectorExecutionOutcome::IncompleteScope { .. } => "incomplete_scope",
            DetectorExecutionOutcome::QualificationFailed { .. } => "qualification_failed",
            DetectorExecutionOutcome::Interrupted { .. } => "interrupted",
            DetectorExecutionOutcome::Unavailable { .. } => "unavailable",
            DetectorExecutionOutcome::NotApplicable { .. } => "not_applicable",
        };
        let permits = rec.permits_clean_readiness && exact_match && rec_blockers.is_empty();
        if rec.required && !permits {
            for b in &rec_blockers {
                blockers.push(b.clone());
            }
            if rec_blockers.is_empty() {
                blockers.push(format!("DETECTOR_NOT_READY:{}", rec.detector_id));
            }
        }
        let qualified = rec
            .qualification
            .as_ref()
            .is_some_and(|q| q.positive_control_detected && q.clean_control_clean);
        detector_coverage.push(DetectorCoverageProjection {
            detector_id: rec.detector_id.clone(),
            required: rec.required,
            safety_critical: rec.safety_critical,
            evidence_class: rec.evidence_class,
            status: status.to_string(),
            qualified,
            exact_candidate_match: exact_match,
            observed_unit_count: rec.scope.observed_unit_count,
            unchecked_unit_count: rec.scope.unchecked_units.len(),
            excluded_unit_count: rec.scope.excluded_units.len(),
            unknown_unit_count: rec.scope.unknown_units.len(),
            genuinely_empty_subject: rec.scope.genuinely_empty_subject,
            permits_clean_readiness: permits,
            blockers: rec_blockers,
        });
    }

    // Automatically discover applicable required detectors so ordinary agents
    // see them without manual workflow selection.
    if !seen_detectors.contains(crate::core::gatekeeper::GATEKEEPER_DETECTOR_ID) {
        detector_coverage.push(DetectorCoverageProjection {
            detector_id: crate::core::gatekeeper::GATEKEEPER_DETECTOR_ID.to_string(),
            required: true,
            safety_critical: true,
            evidence_class: EvidenceClass::DeterministicDetector,
            status: "discovered_pending_execution".to_string(),
            qualified: false,
            exact_candidate_match: false,
            observed_unit_count: 0,
            unchecked_unit_count: 0,
            excluded_unit_count: 0,
            unknown_unit_count: 0,
            genuinely_empty_subject: false,
            permits_clean_readiness: false,
            blockers: Vec::new(),
        });
    }
    if !seen_detectors.contains("validation.publication_privacy") {
        let local_deny_present = crate::core::store::find_governance_root(repo_root)
            .join(".decapod/data/publication-deny.txt")
            .is_file();
        let config_deny_present = std::fs::read_to_string(repo_root.join(".decapod/config.toml"))
            .map(|s| s.contains("publication_deny_identifiers"))
            .unwrap_or(false);
        let applicable = local_deny_present || config_deny_present;
        detector_coverage.push(DetectorCoverageProjection {
            detector_id: "validation.publication_privacy".to_string(),
            required: true,
            safety_critical: true,
            evidence_class: EvidenceClass::DeterministicDetector,
            status: if applicable {
                "discovered_pending_execution".to_string()
            } else {
                "not_applicable".to_string()
            },
            qualified: false,
            exact_candidate_match: false,
            observed_unit_count: 0,
            unchecked_unit_count: 0,
            excluded_unit_count: 0,
            unknown_unit_count: 0,
            genuinely_empty_subject: !applicable,
            permits_clean_readiness: !applicable,
            blockers: Vec::new(),
        });
    }

    // 6. Canonical exact receipt binding, historical preservation, and current applicability (#2239)
    let mut qual = evaluate_validation_plan_qualification(&QualificationEvalInput {
        repo_root,
        snapshot: &snapshot,
        doc: doc.as_ref(),
        raw_gov: raw_gov.as_ref(),
        plan: plan_opt.as_ref(),
        receipt_summary: &receipt,
        db_state: &db_state,
        working_tree_dirty,
        accepted_requirements: &query.accepted_requirements,
        explicit_requirement_mappings: &query.explicit_requirement_mappings,
        expected_repo_id: query.expected_repo_id.as_deref(),
        expected_task_id: query.expected_task_id.as_deref(),
        expected_policy_revision: query.expected_policy_revision.as_deref(),
        expected_custody_holder: query.expected_custody_holder.as_deref(),
        expected_lease_generation: query.expected_lease_generation,
        expected_grant_ref: query.expected_grant_ref.as_deref(),
        subject_sha: query.subject_sha.as_deref(),
        evaluation_time_epoch_s: query.evaluation_time_epoch_s,
    });
    blockers.extend(qual.extra_blockers);

    blockers.sort();
    blockers.dedup();
    open_claim_challenges.sort();
    open_claim_challenges.dedup();
    assumption_changes.sort();
    assumption_changes.dedup();

    let overall_readiness = if blockers.is_empty() && snapshot.consistency.consistent {
        OverallReadinessVerdict::Ready
    } else if blockers.iter().any(|b| {
        b.contains("FORGED")
            || b.contains("FAILED")
            || b.contains("CONTRADICTION")
            || b.contains("CONTRADICTORY")
            || b.contains("CHALLENGE")
            || b.contains("WRONG_")
            || b.contains("UNVERIFIED_SUCCESS_STRING")
    }) {
        OverallReadinessVerdict::Blocked
    } else if blockers.iter().any(|b| {
        b.contains("STALE")
            || b.contains("DIRTY")
            || b.contains("MOVED")
            || b.contains("EXPIRED_")
            || b.contains("CUSTODY_")
            || b.contains("POLICY_REVISION_MISMATCH")
    }) {
        OverallReadinessVerdict::Stale
    } else if blockers.iter().any(|b| {
        b.contains("UNCOVERED")
            || b.contains("UNOBSERVED")
            || b.contains("UNKNOWN_ASSERTION")
            || b.contains("INSUFFICIENT_ASSERTION")
            || b.contains("AMBIGUOUS_REQUIREMENT")
            || b.contains("NOT_PROVEN")
            || b.contains("UNPROVEN")
            || b.contains("ZERO_ASSERTION")
            || b.contains("MISSING")
            || b.contains("UNRUN")
            || b.contains("AUTHORIZATION_WITHOUT_EXECUTION")
            || b.contains("OBLIGATION_UNMET")
            || b.contains("OBLIGATION_MET_WITHOUT_CURRENT_PROOF")
    }) {
        OverallReadinessVerdict::NotProven
    } else {
        OverallReadinessVerdict::NotReady
    };
    qual.dispositions.readiness = overall_readiness;
    apply_remote_task_read_outcome(
        &mut qual.coverage,
        &tasks_outcome,
        &snapshot.repository.repo_id,
    );

    Ok(ValidationPlanProjection {
        schema_version: OBSERVE_SCHEMA_VERSION.to_string(),
        read_only: true,
        authoritative: false,
        endpoint_semantics: qual.endpoint_semantics,
        coverage: qual.coverage,
        snapshot,
        overall_readiness,
        dispositions: qual.dispositions,
        applicable_receipt: qual.applicable_receipt,
        historical_receipts: qual.historical_receipts,
        relationship_paths: qual.relationship_paths,
        individual_check_pass_implies_readiness: false,
        semantic_assurance_status: "not_proven".to_string(),
        candidate_identity,
        applicable_rules,
        requirement_coverage,
        local_checks,
        joint_integration_checks,
        relation_consistency,
        detector_coverage,
        unresolved_decisions,
        blockers,
        mandatory_uncovered_obligations: mandatory_uncovered_obligations.into_iter().collect(),
        explicitly_out_of_scope_properties: explicitly_out_of_scope_properties
            .into_iter()
            .collect(),
        environmental_assumptions_unverified: environmental_assumptions_unverified
            .into_iter()
            .collect(),
        coverage_limitations: coverage_limitations.into_iter().collect(),
        open_claim_challenges,
        assumption_changes,
    })
}
