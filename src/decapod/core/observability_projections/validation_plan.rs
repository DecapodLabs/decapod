//! Read-only validation-plan, requirement coverage, joint/integration checks,
//! and global constraint-relation consistency projection (#1730).

use crate::core::detector_qualification::{
    CandidateBinding, DetectorEvidenceRecord, DetectorExecutionOutcome, EvidenceClass,
};
use crate::core::error::DecapodError;
use crate::core::governance_document::{self, GOVERNANCE_PATH};
use crate::core::observability_projections::qualification::{
    BoundedCoverage, EndpointSemantics, EvidenceDispositions, ExactReceiptBinding,
    QualificationEvalInput, TypedRelationshipEdge, apply_remote_task_read_outcome,
    evaluate_validation_plan_qualification, load_qualification_db_state_readonly,
    resolve_and_validate_backend_profile, validate_requested_schema_version,
};
use crate::core::observability_projections::snapshot::{
    OBSERVE_SCHEMA_VERSION, ObservationSnapshot, capture_observation_with,
    enumerate_live_workspace_inventory, is_cloud_backend, load_raw_governance_json_readonly,
    read_tasks_readonly_for_backend,
};
use crate::core::observability_projections::specs::{
    extract_intent_lineage, inspect_validation_receipt_value,
};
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

    // 2. Requirement coverage, predeclared criteria, and challenge accountability (#1730 / #1768 / #2036)
    let mut requirement_coverage = Vec::new();
    let mut mandatory_uncovered_obligations: BTreeSet<String> = BTreeSet::new();
    let mut open_claim_challenges: Vec<String> = Vec::new();
    let mut assumption_changes: Vec<String> = Vec::new();
    let zero_assertions = query.observed_assertion_count == Some(0);
    if zero_assertions {
        blockers.push("ZERO_ASSERTION_SUITE".to_string());
    }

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

    let mut mapped_ids: BTreeSet<String> = BTreeSet::new();
    if let Some(ref doc) = doc {
        for (claim_id, claim) in &doc.claims {
            mapped_ids.insert(claim_id.clone());
            let missing_criteria = claim.falsifier.trim().is_empty();
            if missing_criteria {
                blockers.push(format!("MISSING_ACCEPTANCE_CRITERIA:{claim_id}"));
            }
            for rev in &claim.criteria_revisions {
                assumption_changes.push(format!(
                    "claim:{claim_id}@v{} ({}): {}",
                    rev.version, rev.authority, rev.impact
                ));
            }
            let open_challenges = claim.open_challenge_ids();
            for ch_id in &open_challenges {
                let tag = format!("OPEN_CLAIM_CHALLENGE:{claim_id}:{ch_id}");
                open_claim_challenges.push(tag.clone());
                blockers.push(tag);
            }
            let invalidated_refs = claim.all_invalidated_proof_refs();
            let has_stale_invalidated_proof = claim
                .proof_refs
                .iter()
                .any(|r| invalidated_refs.contains(r));
            let has_proof = !claim.proof_refs.is_empty() && !has_stale_invalidated_proof;
            let criterion_revised_without_fresh_proof =
                !claim.criteria_revisions.is_empty() && !has_proof;
            if criterion_revised_without_fresh_proof || has_stale_invalidated_proof {
                blockers.push(format!("CRITERION_REVISED_PROOF_STALE:{claim_id}"));
            }

            let status = if !open_challenges.is_empty() {
                "challenged_blocked"
            } else if criterion_revised_without_fresh_proof || has_stale_invalidated_proof {
                "stale"
            } else if zero_assertions || missing_criteria {
                "not_proven"
            } else if !has_proof {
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
            requirement_coverage.push(RequirementCoverageEntry {
                requirement_id: claim_id.clone(),
                source_revision: lineage.instruction_revision.clone(),
                derived_claim: Some(claim.statement.clone()),
                delegated_owner: plan_opt.as_ref().and_then(|p| p.todo_ids.first().cloned()),
                required_checks: plan_opt
                    .as_ref()
                    .map(|p| p.proof_hooks.clone())
                    .unwrap_or_default(),
                proof_refs: claim.proof_refs.clone(),
                status: status.to_string(),
                missing_mapping: false,
                missing_acceptance_criteria: missing_criteria,
                zero_assertion_warning: zero_assertions,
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
            });
        }
    }

    // Explicitly surface accepted requirements dropped during decomposition (e.g. R3)!
    for req_id in &query.accepted_requirements {
        let covered = mapped_ids
            .iter()
            .any(|cid| cid.eq_ignore_ascii_case(req_id) || cid.contains(req_id.as_str()));
        if !covered {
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
    }

    if requirement_coverage.is_empty() {
        blockers.push("MISSING_ACCEPTANCE_CRITERIA:no_claims_recorded".to_string());
    }

    // 3. Local checks vs Joint/Integration checks + non-coverage disclosures (#1730 / #2036)
    let mut disclosure_by_check: BTreeMap<String, ExecutedCheckCoverageDisclosure> =
        BTreeMap::new();
    if let Some(ref doc) = doc
        && let Some(traj_val) = doc.sections.get("trajectory")
        && let Ok(traj) =
            serde_json::from_value::<crate::core::trajectory::TrajectoryArtifact>(traj_val.clone())
    {
        for disc in traj.check_disclosures {
            disclosure_by_check.insert(
                disc.check_name.clone(),
                ExecutedCheckCoverageDisclosure {
                    check_id: disc.check_name,
                    supports_obligations: disc.supports,
                    does_not_establish: disc.does_not_establish,
                    unverified_environmental_assumptions: disc.environmental_assumptions,
                    out_of_scope_properties: disc.out_of_scope,
                    evidence_producer: disc.evidence_producer,
                    command_ref: None,
                    artifact_ref: None,
                },
            );
        }
    }
    for disc in &query.executed_check_disclosures {
        disclosure_by_check.insert(disc.check_id.clone(), disc.clone());
    }

    let mut explicitly_out_of_scope_properties: BTreeSet<String> = BTreeSet::new();
    let mut environmental_assumptions_unverified: BTreeSet<String> = BTreeSet::new();
    environmental_assumptions_unverified.insert("unstated_human_semantic_preferences".to_string());
    let mut coverage_limitations: BTreeSet<String> = BTreeSet::new();

    let mut local_checks = Vec::new();
    let hooks = plan_opt
        .as_ref()
        .map(|p| p.proof_hooks.clone())
        .unwrap_or_else(|| vec!["decapod validate".to_string()]);
    for hook in hooks {
        let status = if zero_assertions {
            "not_proven"
        } else {
            match receipt_verdict {
                RuleVerdict::Pass => "passed",
                RuleVerdict::Fail => "failed",
                RuleVerdict::Stale => "stale",
                RuleVerdict::Unverifiable => "unrun",
            }
        };
        let disc = disclosure_by_check.get(&hook);
        let supports_obligations = disc
            .map(|d| d.supports_obligations.clone())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| vec![format!("declared_hook:{hook}")]);
        let mut does_not_establish: BTreeSet<String> = disc
            .map(|d| d.does_not_establish.iter().cloned().collect())
            .unwrap_or_default();
        does_not_establish.insert("unstated_human_semantic_intent".to_string());
        for uncovered in &mandatory_uncovered_obligations {
            if !supports_obligations.contains(uncovered) {
                does_not_establish.insert(format!("uncovered_obligation:{uncovered}"));
            }
        }
        let mut unverified_env: BTreeSet<String> = disc
            .map(|d| {
                d.unverified_environmental_assumptions
                    .iter()
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        unverified_env.insert("unobserved_runtime_environment_assumptions".to_string());
        let out_of_scope: Vec<String> = disc
            .map(|d| d.out_of_scope_properties.clone())
            .unwrap_or_default();
        for prop in &out_of_scope {
            explicitly_out_of_scope_properties.insert(prop.clone());
        }
        for env in &unverified_env {
            environmental_assumptions_unverified.insert(env.clone());
        }
        for lim in &does_not_establish {
            coverage_limitations.insert(format!("{hook} does not establish {lim}"));
        }
        local_checks.push(PlannedCheckProjection {
            check_id: hook.clone(),
            category: "local_proof_hook".to_string(),
            scope: "single_worktree".to_string(),
            status: status.to_string(),
            exact_candidate_match: receipt_verdict == RuleVerdict::Pass,
            freshness: receipt_freshness,
            receipt_ref: disc
                .and_then(|d| d.artifact_ref.clone())
                .or_else(|| receipt.receipt_hash.clone()),
            supports_obligations,
            does_not_establish: does_not_establish.into_iter().collect(),
            unverified_environmental_assumptions: unverified_env.into_iter().collect(),
            out_of_scope_properties: out_of_scope,
            evidence_producer: disc.and_then(|d| d.evidence_producer.clone()),
            command_ref: disc.and_then(|d| d.command_ref.clone()).or(Some(hook)),
        });
    }
    // Also surface any extra executed check disclosures not already listed in plan proof_hooks.
    for (check_id, disc) in &disclosure_by_check {
        if local_checks.iter().any(|c| &c.check_id == check_id) {
            continue;
        }
        for prop in &disc.out_of_scope_properties {
            explicitly_out_of_scope_properties.insert(prop.clone());
        }
        for env in &disc.unverified_environmental_assumptions {
            environmental_assumptions_unverified.insert(env.clone());
        }
        for lim in &disc.does_not_establish {
            coverage_limitations.insert(format!("{check_id} does not establish {lim}"));
        }
        local_checks.push(PlannedCheckProjection {
            check_id: check_id.clone(),
            category: "declared_executed_check".to_string(),
            scope: "declared_check_scope".to_string(),
            status: if zero_assertions {
                "not_proven".to_string()
            } else {
                "observed".to_string()
            },
            exact_candidate_match: receipt_verdict == RuleVerdict::Pass,
            freshness: receipt_freshness,
            receipt_ref: disc.artifact_ref.clone(),
            supports_obligations: disc.supports_obligations.clone(),
            does_not_establish: disc.does_not_establish.clone(),
            unverified_environmental_assumptions: disc.unverified_environmental_assumptions.clone(),
            out_of_scope_properties: disc.out_of_scope_properties.clone(),
            evidence_producer: disc.evidence_producer.clone(),
            command_ref: disc.command_ref.clone(),
        });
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
            participating_tasks: jc.participating_tasks.clone(),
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
            || b.contains("NOT_PROVEN")
            || b.contains("UNPROVEN")
            || b.contains("ZERO_ASSERTION")
            || b.contains("MISSING")
            || b.contains("UNRUN")
            || b.contains("AUTHORIZATION_WITHOUT_EXECUTION")
            || b.contains("OBLIGATION_UNMET")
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
