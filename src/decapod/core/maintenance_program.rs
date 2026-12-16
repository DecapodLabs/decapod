//! Policy-bounded autonomous maintenance programs (`decapod.maintenance-program.v1`, #2461).
//!
//! Defines the declarative contract and fail-closed policy evaluator for continuous
//! autonomous maintenance waves across all four program classes:
//! - `CveRemediation` (`cve_remediation`)
//! - `FlakyTestQuarantineAndFix` (`flaky_test_quarantine_and_fix`)
//! - `IacDriftReconciliation` (`iac_drift_reconciliation`)
//! - `PqCryptoMigration` (`pq_crypto_migration`)
//!
//! Hard anti-runaway and governance invariants:
//! - Exact integer budgets (`u64`/`u128`) with zero floating-point budget math.
//! - Canonical repository-relative path allowlists and protected-path deny lists; any
//!   traversal, root escape, or out-of-scope file fails closed.
//! - Monotonic retry ceilings per target, consecutive validation-failure circuit breakers,
//!   and stale-baseline circuit breakers that automatically pause execution.
//! - `auto_merged: false` hard invariant: autonomous maintenance programs NEVER auto-merge
//!   candidates; every candidate MUST pass `decapod validate` and carry complete causal
//!   lineage (`trigger_observation -> generated_todo -> candidate_branch/PR -> validation_receipt`).

use crate::core::error::DecapodError;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::{Component, Path};

/// Canonical versioned schema identifier for autonomous maintenance program contracts (#2461).
pub const MAINTENANCE_PROGRAM_SCHEMA: &str = "decapod.maintenance-program.v1";
/// Canonical versioned schema identifier for maintenance policy evaluation verdicts.
pub const MAINTENANCE_EVALUATION_SCHEMA: &str = "decapod.maintenance-evaluation.v1";
/// Mandatory proof lane that every maintenance program contract must enforce.
pub const MANDATORY_VALIDATE_PROOF_LANE: &str = "decapod_validate";

/// Four canonical autonomous maintenance program classes (#2461).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum MaintenanceProgramClass {
    CveRemediation,
    FlakyTestQuarantineAndFix,
    IacDriftReconciliation,
    PqCryptoMigration,
}

impl MaintenanceProgramClass {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CveRemediation => "cve_remediation",
            Self::FlakyTestQuarantineAndFix => "flaky_test_quarantine_and_fix",
            Self::IacDriftReconciliation => "iac_drift_reconciliation",
            Self::PqCryptoMigration => "pq_crypto_migration",
        }
    }
}

/// Declarative trigger predicates admitted for maintenance programs (#2461).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MaintenanceTriggerPredicate {
    CveReachable {
        cve_id: String,
        package: String,
        /// CVSS v3/v4 score scaled by 10 (exact integer `0..=100`, e.g. 98 = 9.8).
        min_cvss_tenths: u16,
        require_reachable_call_path: bool,
    },
    FlakeRateExceeded {
        test_pattern: String,
        /// Minimum flake rate threshold in basis points (`1..=10_000`).
        flake_rate_threshold_bps: u32,
        min_sample_runs: u64,
    },
    IacDrifted {
        stack_prefix: String,
        require_plan_digest: bool,
    },
    CbomClassicalCrypto {
        deprecated_algorithms: Vec<String>,
        target_pq_suite: String,
    },
    SpecStale {
        spec_paths: Vec<String>,
        max_stale_commits: u64,
    },
}

/// Mandatory human-escalation triggers.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum HumanEscalationCondition {
    ProtectedPathTouched,
    BreakingSchemaOrApiChange,
    SecurityOrCryptoPolicyChange,
    BudgetCeilingReached,
    CircuitBreakerTripped,
    StaleBaselineDetected,
    BlastRadiusExceeded,
}

/// Exact-integer execution, concurrency, blast-radius, retry, and circuit-breaker bounds.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MaintenanceBudget {
    pub max_tokens: u64,
    pub max_compute_ms: u64,
    pub max_cost_microcredits: u128,
    pub max_concurrent_worktrees: u32,
    pub max_concurrent_prs: u32,
    pub max_files_touched: u32,
    pub max_lines_changed: u64,
    /// Maximum permitted counterfactual blast radius in integer basis points (`0..=10_000`).
    pub max_blast_radius_bps: u32,
    /// Maximum monotonic retries per maintenance target.
    pub max_retries_per_target: u32,
    /// Consecutive validation failures that trip the automatic circuit breaker pause.
    pub max_consecutive_validation_failures: u32,
    /// Maximum age in seconds of the accepted baseline snapshot before stale-baseline pause.
    pub max_baseline_age_secs: u64,
}

/// Declarative maintenance program contract (`decapod.maintenance-program.v1`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MaintenanceProgramContract {
    pub schema: String,
    pub program_id: String,
    pub class: MaintenanceProgramClass,
    pub trigger: MaintenanceTriggerPredicate,
    /// Canonical repository-relative path prefixes this program may modify.
    pub allowed_path_prefixes: Vec<String>,
    /// Canonical repository-relative path prefixes explicitly denied (always overrides allowlist).
    #[serde(default)]
    pub forbidden_path_prefixes: Vec<String>,
    pub budget: MaintenanceBudget,
    /// Required proof lanes; MUST include `"decapod_validate"`.
    pub required_proof_lanes: BTreeSet<String>,
    /// Conditions requiring mandatory human escalation.
    pub escalation_conditions: BTreeSet<HumanEscalationCondition>,
    /// Hard invariant: MUST be `false`. Autonomous programs never auto-merge.
    pub auto_merged: bool,
    /// Hard invariant: MUST be `true`. Every candidate requires independent `decapod validate`.
    pub require_decapod_validate: bool,
}

/// Observed runtime accounting and circuit-breaker state for a maintenance program.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MaintenanceExecutionState {
    pub tokens_spent: u64,
    pub compute_ms_spent: u64,
    pub cost_microcredits_spent: u128,
    pub active_worktrees: u32,
    pub active_prs: u32,
    pub consecutive_validation_failures: u32,
    pub previous_attempt_number: u32,
    /// Accepted base commit SHA when this maintenance wave's baseline was captured.
    pub baseline_commit_sha: String,
    /// Current accepted base commit SHA on the repository target branch.
    pub current_accepted_base_sha: String,
    /// Unix epoch timestamp when the baseline was captured.
    pub baseline_captured_unix: u64,
    /// Current Unix epoch timestamp for deterministic stale-baseline evaluation.
    pub now_unix: u64,
}

/// Full causal lineage required for every autonomous maintenance candidate (#2461).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MaintenanceCausalLineage {
    pub trigger_observation_id: String,
    /// SHA-256 digest of the immutable trigger observation (`sha256:<64-hex>`).
    pub trigger_observation_sha256: String,
    pub generated_todo_id: String,
    pub candidate_branch: String,
    pub candidate_commit_sha: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_pr_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validation_receipt_sha256: Option<String>,
}

/// A concrete maintenance candidate evaluated against its program contract.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MaintenanceCandidateProposal {
    pub target_id: String,
    pub attempt_number: u32,
    pub proposed_paths: Vec<String>,
    pub estimated_tokens: u64,
    pub estimated_compute_ms: u64,
    pub estimated_cost_microcredits: u128,
    pub estimated_lines_changed: u64,
    pub estimated_blast_radius_bps: u32,
    /// Hard invariant: MUST be `false`.
    pub auto_merged: bool,
    /// Whether this candidate introduces breaking schema/API or security policy edits.
    #[serde(default)]
    pub breaking_schema_or_api_change: bool,
    #[serde(default)]
    pub security_or_crypto_policy_change: bool,
    /// Whether `decapod validate` has independently passed for this exact candidate.
    #[serde(default)]
    pub decapod_validate_passed: bool,
    pub lineage: MaintenanceCausalLineage,
}

/// Policy disposition for a maintenance candidate evaluation.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MaintenanceDecision {
    AdmitForCandidateExecution,
    PauseCircuitBreaker,
    EscalateToHuman,
    DenyPolicyViolation,
}

/// Deterministic machine-readable verdict for a maintenance candidate evaluation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MaintenancePolicyVerdict {
    pub schema: String,
    pub program_id: String,
    pub class: MaintenanceProgramClass,
    pub target_id: String,
    pub decision: MaintenanceDecision,
    pub circuit_breaker_tripped: bool,
    pub human_escalation_required: bool,
    pub auto_merged: bool,
    pub decapod_validate_required: bool,
    pub can_promote_to_pr: bool,
    pub violations: Vec<String>,
    pub escalation_reasons: Vec<String>,
    pub verdict_sha256: String,
}

/// Canonicalize a repository-relative path or prefix, failing closed on traversal or root escape.
pub fn canonicalize_repo_path(raw: &str) -> Result<String, DecapodError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains('\0')
        || trimmed.contains('\\')
        || trimmed.starts_with('/')
        || trimmed.contains('*')
    {
        return Err(DecapodError::ValidationError(format!(
            "MAINTENANCE_PATH_ESCAPE_DENIED: non-canonical or wildcard path '{raw}' rejected"
        )));
    }
    let mut segments = Vec::new();
    for comp in Path::new(trimmed).components() {
        match comp {
            Component::Normal(s) => {
                let text = s.to_string_lossy();
                if text.is_empty() {
                    return Err(DecapodError::ValidationError(format!(
                        "MAINTENANCE_PATH_ESCAPE_DENIED: empty segment in '{raw}'"
                    )));
                }
                segments.push(text.into_owned());
            }
            Component::CurDir
            | Component::ParentDir
            | Component::RootDir
            | Component::Prefix(_) => {
                return Err(DecapodError::ValidationError(format!(
                    "MAINTENANCE_PATH_ESCAPE_DENIED: traversal/root/dot component in '{raw}' rejected"
                )));
            }
        }
    }
    if segments.is_empty() {
        return Err(DecapodError::ValidationError(format!(
            "MAINTENANCE_PATH_ESCAPE_DENIED: empty canonical path from '{raw}'"
        )));
    }
    Ok(segments.join("/"))
}

fn path_matches_prefix(path: &str, prefix: &str) -> bool {
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn is_valid_sha256_prefixed(raw: &str) -> bool {
    raw.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

fn is_valid_commit_sha(raw: &str) -> bool {
    let len = raw.len();
    (len == 40 || len == 64) && raw.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Validate a `MaintenanceProgramContract` statically before any candidate is admitted.
pub fn validate_program_contract(contract: &MaintenanceProgramContract) -> Vec<String> {
    let mut violations = Vec::new();

    if contract.schema != MAINTENANCE_PROGRAM_SCHEMA {
        violations.push(format!(
            "MAINTENANCE_SCHEMA_INVALID: expected '{}', got '{}'",
            MAINTENANCE_PROGRAM_SCHEMA, contract.schema
        ));
    }
    if contract.program_id.trim().is_empty() {
        violations.push("MAINTENANCE_PROGRAM_ID_MISSING: program_id must be non-empty".to_string());
    }
    if contract.auto_merged {
        violations.push(
            "MAINTENANCE_AUTO_MERGE_FORBIDDEN: contract must enforce auto_merged=false".to_string(),
        );
    }
    if !contract.require_decapod_validate
        || !contract
            .required_proof_lanes
            .contains(MANDATORY_VALIDATE_PROOF_LANE)
    {
        violations.push(
            "MAINTENANCE_VALIDATE_GATE_MISSING: contract must require decapod_validate proof lane"
                .to_string(),
        );
    }
    if contract.allowed_path_prefixes.is_empty() {
        violations.push(
            "MAINTENANCE_EMPTY_ALLOWLIST: allowed_path_prefixes must explicitly bound scope"
                .to_string(),
        );
    }
    for prefix in &contract.allowed_path_prefixes {
        if let Err(err) = canonicalize_repo_path(prefix) {
            violations.push(err.to_string());
        }
    }
    for prefix in &contract.forbidden_path_prefixes {
        if let Err(err) = canonicalize_repo_path(prefix) {
            violations.push(err.to_string());
        }
    }

    let b = &contract.budget;
    if b.max_tokens == 0 || b.max_compute_ms == 0 || b.max_cost_microcredits == 0 {
        violations.push(
            "MAINTENANCE_ZERO_BUDGET_INVALID: exact integer token/compute/cost caps must be > 0"
                .to_string(),
        );
    }
    if b.max_concurrent_worktrees == 0 || b.max_concurrent_prs == 0 {
        violations.push(
            "MAINTENANCE_ZERO_CONCURRENCY_INVALID: concurrency caps must be >= 1".to_string(),
        );
    }
    if b.max_files_touched == 0 || b.max_lines_changed == 0 {
        violations.push(
            "MAINTENANCE_ZERO_SCOPE_CAP_INVALID: max_files_touched and max_lines_changed must be >= 1"
                .to_string(),
        );
    }
    if b.max_blast_radius_bps > 10_000 {
        violations.push(format!(
            "MAINTENANCE_INVALID_BLAST_RADIUS_CAP: {} exceeds 10000 bps",
            b.max_blast_radius_bps
        ));
    }
    if b.max_retries_per_target == 0 {
        violations.push(
            "MAINTENANCE_INVALID_RETRY_CEILING: max_retries_per_target must be >= 1".to_string(),
        );
    }
    if b.max_consecutive_validation_failures == 0 {
        violations.push(
            "MAINTENANCE_INVALID_CIRCUIT_BREAKER: max_consecutive_validation_failures must be >= 1"
                .to_string(),
        );
    }
    if b.max_baseline_age_secs == 0 {
        violations.push(
            "MAINTENANCE_INVALID_STALE_BASELINE_LIMIT: max_baseline_age_secs must be >= 1"
                .to_string(),
        );
    }

    // Validate class-specific trigger sanity.
    match &contract.trigger {
        MaintenanceTriggerPredicate::CveReachable {
            cve_id,
            package,
            min_cvss_tenths,
            ..
        } => {
            if !cve_id.starts_with("CVE-") || package.trim().is_empty() || *min_cvss_tenths > 100 {
                violations.push(
                    "MAINTENANCE_INVALID_CVE_TRIGGER: CVE trigger requires CVE-* id, package, and cvss_tenths <= 100".to_string(),
                );
            }
        }
        MaintenanceTriggerPredicate::FlakeRateExceeded {
            test_pattern,
            flake_rate_threshold_bps,
            min_sample_runs,
        } => {
            if test_pattern.trim().is_empty()
                || *flake_rate_threshold_bps == 0
                || *flake_rate_threshold_bps > 10_000
                || *min_sample_runs == 0
            {
                violations.push(
                    "MAINTENANCE_INVALID_FLAKE_TRIGGER: invalid flake rate trigger bounds"
                        .to_string(),
                );
            }
        }
        MaintenanceTriggerPredicate::IacDrifted { stack_prefix, .. } => {
            if canonicalize_repo_path(stack_prefix).is_err() {
                violations.push(
                    "MAINTENANCE_INVALID_IAC_TRIGGER: stack_prefix must be a canonical relative path".to_string(),
                );
            }
        }
        MaintenanceTriggerPredicate::CbomClassicalCrypto {
            deprecated_algorithms,
            target_pq_suite,
        } => {
            if deprecated_algorithms.is_empty() || target_pq_suite.trim().is_empty() {
                violations.push(
                    "MAINTENANCE_INVALID_PQ_TRIGGER: deprecated_algorithms and target_pq_suite must be non-empty".to_string(),
                );
            }
        }
        MaintenanceTriggerPredicate::SpecStale {
            spec_paths,
            max_stale_commits,
        } => {
            if spec_paths.is_empty() || *max_stale_commits == 0 {
                violations.push(
                    "MAINTENANCE_INVALID_SPEC_TRIGGER: spec_paths and max_stale_commits must be non-empty/positive".to_string(),
                );
            }
        }
    }

    violations
}

/// Evaluate a concrete maintenance candidate proposal against its contract and live state.
pub fn evaluate_maintenance_candidate(
    contract: &MaintenanceProgramContract,
    state: &MaintenanceExecutionState,
    candidate: &MaintenanceCandidateProposal,
) -> Result<MaintenancePolicyVerdict, DecapodError> {
    let mut violations = validate_program_contract(contract);
    let mut escalation_reasons = Vec::new();
    let mut circuit_breaker_tripped = false;

    // 1. Hard auto-merge refusal.
    if candidate.auto_merged {
        violations.push(
            "MAINTENANCE_AUTO_MERGE_FORBIDDEN: candidate requested auto_merged=true; autonomous maintenance cannot auto-merge".to_string(),
        );
    }

    // 2. Circuit breakers: consecutive validation failures & stale baseline.
    if state.consecutive_validation_failures >= contract.budget.max_consecutive_validation_failures
    {
        circuit_breaker_tripped = true;
        escalation_reasons.push(format!(
            "MAINTENANCE_CIRCUIT_BREAKER_TRIPPED: {} consecutive validation failures reached ceiling {}",
            state.consecutive_validation_failures,
            contract.budget.max_consecutive_validation_failures
        ));
    }

    let baseline_age_secs = state.now_unix.saturating_sub(state.baseline_captured_unix);
    if state.baseline_commit_sha != state.current_accepted_base_sha
        || baseline_age_secs > contract.budget.max_baseline_age_secs
    {
        circuit_breaker_tripped = true;
        escalation_reasons.push(format!(
            "MAINTENANCE_STALE_BASELINE_CIRCUIT_BREAKER: baseline {} (age {}s) diverged from accepted base {} or exceeded max_baseline_age_secs {}",
            state.baseline_commit_sha,
            baseline_age_secs,
            state.current_accepted_base_sha,
            contract.budget.max_baseline_age_secs
        ));
    }

    // 3. Monotonic retry ceiling.
    if candidate.attempt_number == 0
        || candidate.attempt_number <= state.previous_attempt_number
        || candidate.attempt_number > contract.budget.max_retries_per_target
    {
        violations.push(format!(
            "MAINTENANCE_RETRY_CEILING_EXCEEDED: attempt {} violates monotonic ceiling (prev={}, max={})",
            candidate.attempt_number,
            state.previous_attempt_number,
            contract.budget.max_retries_per_target
        ));
    }

    // 4. Canonical path allowlist & forbidden path checks.
    if candidate.proposed_paths.is_empty() {
        violations.push(
            "MAINTENANCE_EMPTY_CANDIDATE_PATHS: candidate must declare at least one canonical path"
                .to_string(),
        );
    }
    let canonical_allowed: Vec<String> = contract
        .allowed_path_prefixes
        .iter()
        .filter_map(|p| canonicalize_repo_path(p).ok())
        .collect();
    let canonical_forbidden: Vec<String> = contract
        .forbidden_path_prefixes
        .iter()
        .filter_map(|p| canonicalize_repo_path(p).ok())
        .collect();

    for raw_path in &candidate.proposed_paths {
        match canonicalize_repo_path(raw_path) {
            Err(err) => violations.push(err.to_string()),
            Ok(canon) => {
                if canonical_forbidden
                    .iter()
                    .any(|f| path_matches_prefix(&canon, f))
                {
                    violations.push(format!(
                        "MAINTENANCE_FORBIDDEN_PATH_DENIED: '{canon}' matches forbidden_path_prefixes"
                    ));
                    if contract
                        .escalation_conditions
                        .contains(&HumanEscalationCondition::ProtectedPathTouched)
                    {
                        escalation_reasons.push(format!(
                            "PROTECTED_PATH_TOUCHED: '{canon}' requires human review"
                        ));
                    }
                } else if !canonical_allowed
                    .iter()
                    .any(|a| path_matches_prefix(&canon, a))
                {
                    violations.push(format!(
                        "MAINTENANCE_PATH_ESCAPE_DENIED: '{canon}' is outside allowed_path_prefixes"
                    ));
                }
            }
        }
    }

    // 5. Exact integer budget, concurrency, and blast-radius ceilings.
    let b = &contract.budget;
    if state
        .tokens_spent
        .saturating_add(candidate.estimated_tokens)
        > b.max_tokens
    {
        violations.push(format!(
            "MAINTENANCE_BUDGET_EXCEEDED: tokens {} + {} > max_tokens {}",
            state.tokens_spent, candidate.estimated_tokens, b.max_tokens
        ));
    }
    if state
        .compute_ms_spent
        .saturating_add(candidate.estimated_compute_ms)
        > b.max_compute_ms
    {
        violations.push(format!(
            "MAINTENANCE_BUDGET_EXCEEDED: compute_ms {} + {} > max_compute_ms {}",
            state.compute_ms_spent, candidate.estimated_compute_ms, b.max_compute_ms
        ));
    }
    if state
        .cost_microcredits_spent
        .saturating_add(candidate.estimated_cost_microcredits)
        > b.max_cost_microcredits
    {
        violations.push(format!(
            "MAINTENANCE_BUDGET_EXCEEDED: cost_microcredits {} + {} > max_cost_microcredits {}",
            state.cost_microcredits_spent,
            candidate.estimated_cost_microcredits,
            b.max_cost_microcredits
        ));
    }
    if state.active_worktrees >= b.max_concurrent_worktrees {
        violations.push(format!(
            "MAINTENANCE_CONCURRENCY_EXCEEDED: active_worktrees {} >= max_concurrent_worktrees {}",
            state.active_worktrees, b.max_concurrent_worktrees
        ));
    }
    if state.active_prs >= b.max_concurrent_prs {
        violations.push(format!(
            "MAINTENANCE_CONCURRENCY_EXCEEDED: active_prs {} >= max_concurrent_prs {}",
            state.active_prs, b.max_concurrent_prs
        ));
    }
    if candidate.proposed_paths.len() > b.max_files_touched as usize {
        violations.push(format!(
            "MAINTENANCE_SCOPE_EXCEEDED: {} files > max_files_touched {}",
            candidate.proposed_paths.len(),
            b.max_files_touched
        ));
    }
    if candidate.estimated_lines_changed > b.max_lines_changed {
        violations.push(format!(
            "MAINTENANCE_SCOPE_EXCEEDED: {} lines > max_lines_changed {}",
            candidate.estimated_lines_changed, b.max_lines_changed
        ));
    }
    if candidate.estimated_blast_radius_bps > b.max_blast_radius_bps {
        violations.push(format!(
            "MAINTENANCE_BLAST_RADIUS_EXCEEDED: {} bps > max_blast_radius_bps {} bps",
            candidate.estimated_blast_radius_bps, b.max_blast_radius_bps
        ));
        if contract
            .escalation_conditions
            .contains(&HumanEscalationCondition::BlastRadiusExceeded)
        {
            escalation_reasons.push(format!(
                "BLAST_RADIUS_EXCEEDED: {} bps exceeds {}",
                candidate.estimated_blast_radius_bps, b.max_blast_radius_bps
            ));
        }
    }

    // 6. Causal lineage integrity.
    let lin = &candidate.lineage;
    if lin.trigger_observation_id.trim().is_empty()
        || !is_valid_sha256_prefixed(&lin.trigger_observation_sha256)
        || lin.generated_todo_id.trim().is_empty()
        || lin.candidate_branch.trim().is_empty()
        || !lin.candidate_branch.contains(lin.generated_todo_id.trim())
        || !is_valid_commit_sha(&lin.candidate_commit_sha)
    {
        violations.push(
            "MAINTENANCE_LINEAGE_INCOMPLETE: candidate lineage must link trigger_observation(id+sha256) -> todo_id -> todo-bound branch -> commit_sha".to_string(),
        );
    }

    // 7. Human escalation triggers.
    if candidate.breaking_schema_or_api_change
        && contract
            .escalation_conditions
            .contains(&HumanEscalationCondition::BreakingSchemaOrApiChange)
    {
        escalation_reasons.push(
            "BREAKING_SCHEMA_OR_API_CHANGE: candidate requires human approval before promotion"
                .to_string(),
        );
    }
    if candidate.security_or_crypto_policy_change
        && contract
            .escalation_conditions
            .contains(&HumanEscalationCondition::SecurityOrCryptoPolicyChange)
    {
        escalation_reasons.push(
            "SECURITY_OR_CRYPTO_POLICY_CHANGE: candidate requires human security approval"
                .to_string(),
        );
    }

    let decision = if !violations.is_empty() {
        MaintenanceDecision::DenyPolicyViolation
    } else if circuit_breaker_tripped {
        MaintenanceDecision::PauseCircuitBreaker
    } else if !escalation_reasons.is_empty() {
        MaintenanceDecision::EscalateToHuman
    } else {
        MaintenanceDecision::AdmitForCandidateExecution
    };

    let has_valid_receipt = lin
        .validation_receipt_sha256
        .as_deref()
        .is_some_and(is_valid_sha256_prefixed);
    let can_promote_to_pr = decision == MaintenanceDecision::AdmitForCandidateExecution
        && !contract.auto_merged
        && !candidate.auto_merged
        && candidate.decapod_validate_passed
        && has_valid_receipt;

    let mut verdict = MaintenancePolicyVerdict {
        schema: MAINTENANCE_EVALUATION_SCHEMA.to_string(),
        program_id: contract.program_id.clone(),
        class: contract.class,
        target_id: candidate.target_id.clone(),
        decision,
        circuit_breaker_tripped,
        human_escalation_required: !escalation_reasons.is_empty() || circuit_breaker_tripped,
        auto_merged: false,
        decapod_validate_required: true,
        can_promote_to_pr,
        violations,
        escalation_reasons,
        verdict_sha256: String::new(),
    };
    verdict.verdict_sha256 = compute_verdict_sha256(&verdict)?;
    Ok(verdict)
}

/// Compute canonical SHA-256 digest over a `MaintenancePolicyVerdict`.
pub fn compute_verdict_sha256(verdict: &MaintenancePolicyVerdict) -> Result<String, DecapodError> {
    let mut normalized = verdict.clone();
    normalized.verdict_sha256.clear();
    let bytes = serde_json::to_vec(&normalized)
        .map_err(|e| DecapodError::ValidationError(format!("MAINTENANCE_SERIALIZE_ERROR: {e}")))?;
    let mut hasher = Sha256::new();
    hasher.update(b"decapod.maintenance-evaluation.v1:");
    hasher.update(&bytes);
    Ok(format!("sha256:{:x}", hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_contract(class: MaintenanceProgramClass) -> MaintenanceProgramContract {
        let trigger = match class {
            MaintenanceProgramClass::CveRemediation => MaintenanceTriggerPredicate::CveReachable {
                cve_id: "CVE-2026-12345".to_string(),
                package: "openssl-sys".to_string(),
                min_cvss_tenths: 75,
                require_reachable_call_path: true,
            },
            MaintenanceProgramClass::FlakyTestQuarantineAndFix => {
                MaintenanceTriggerPredicate::FlakeRateExceeded {
                    test_pattern: "tests::network::*".to_string(),
                    flake_rate_threshold_bps: 250,
                    min_sample_runs: 20,
                }
            }
            MaintenanceProgramClass::IacDriftReconciliation => {
                MaintenanceTriggerPredicate::IacDrifted {
                    stack_prefix: "infra/terraform".to_string(),
                    require_plan_digest: true,
                }
            }
            MaintenanceProgramClass::PqCryptoMigration => {
                MaintenanceTriggerPredicate::CbomClassicalCrypto {
                    deprecated_algorithms: vec!["RSA-2048".to_string(), "ECDSA-P256".to_string()],
                    target_pq_suite: "Ed25519+ML-DSA-65+SLH-DSA".to_string(),
                }
            }
        };
        let mut proof_lanes = BTreeSet::new();
        proof_lanes.insert(MANDATORY_VALIDATE_PROOF_LANE.to_string());
        let mut escalations = BTreeSet::new();
        escalations.insert(HumanEscalationCondition::ProtectedPathTouched);
        escalations.insert(HumanEscalationCondition::SecurityOrCryptoPolicyChange);
        escalations.insert(HumanEscalationCondition::CircuitBreakerTripped);

        MaintenanceProgramContract {
            schema: MAINTENANCE_PROGRAM_SCHEMA.to_string(),
            program_id: format!("maint-{}", class.as_str()),
            class,
            trigger,
            allowed_path_prefixes: vec!["src/crypto".to_string(), "infra/terraform".to_string()],
            forbidden_path_prefixes: vec![".decapod/config.toml".to_string()],
            budget: MaintenanceBudget {
                max_tokens: 250_000,
                max_compute_ms: 600_000,
                max_cost_microcredits: 5_000_000,
                max_concurrent_worktrees: 4,
                max_concurrent_prs: 3,
                max_files_touched: 10,
                max_lines_changed: 500,
                max_blast_radius_bps: 4_000,
                max_retries_per_target: 3,
                max_consecutive_validation_failures: 2,
                max_baseline_age_secs: 3_600,
            },
            required_proof_lanes: proof_lanes,
            escalation_conditions: escalations,
            auto_merged: false,
            require_decapod_validate: true,
        }
    }

    fn sample_state() -> MaintenanceExecutionState {
        MaintenanceExecutionState {
            tokens_spent: 10_000,
            compute_ms_spent: 25_000,
            cost_microcredits_spent: 100_000,
            active_worktrees: 1,
            active_prs: 1,
            consecutive_validation_failures: 0,
            previous_attempt_number: 0,
            baseline_commit_sha: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
            current_accepted_base_sha: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
            baseline_captured_unix: 1_797_380_000,
            now_unix: 1_797_381_000,
        }
    }

    fn sample_candidate() -> MaintenanceCandidateProposal {
        MaintenanceCandidateProposal {
            target_id: "target-pq-01".to_string(),
            attempt_number: 1,
            proposed_paths: vec!["src/crypto/signer.rs".to_string()],
            estimated_tokens: 20_000,
            estimated_compute_ms: 30_000,
            estimated_cost_microcredits: 200_000,
            estimated_lines_changed: 80,
            estimated_blast_radius_bps: 1_500,
            auto_merged: false,
            breaking_schema_or_api_change: false,
            security_or_crypto_policy_change: false,
            decapod_validate_passed: true,
            lineage: MaintenanceCausalLineage {
                trigger_observation_id: "obs-01".to_string(),
                trigger_observation_sha256: format!("sha256:{}", "1".repeat(64)),
                generated_todo_id: "secu_01abc123".to_string(),
                candidate_branch: "agent/maint-bot/secu_01abc123-pq-migration".to_string(),
                candidate_commit_sha: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(),
                candidate_pr_ref: Some("pr/900".to_string()),
                validation_receipt_sha256: Some(format!("sha256:{}", "2".repeat(64))),
            },
        }
    }

    #[test]
    fn admits_valid_candidates_across_all_four_classes() {
        for class in [
            MaintenanceProgramClass::CveRemediation,
            MaintenanceProgramClass::FlakyTestQuarantineAndFix,
            MaintenanceProgramClass::IacDriftReconciliation,
            MaintenanceProgramClass::PqCryptoMigration,
        ] {
            let contract = sample_contract(class);
            let verdict =
                evaluate_maintenance_candidate(&contract, &sample_state(), &sample_candidate())
                    .unwrap();
            assert_eq!(
                verdict.decision,
                MaintenanceDecision::AdmitForCandidateExecution
            );
            assert!(!verdict.auto_merged);
            assert!(verdict.decapod_validate_required);
            assert!(verdict.can_promote_to_pr);
        }
    }

    #[test]
    fn refuses_auto_merge_path_escape_and_circuit_breakers() {
        let contract = sample_contract(MaintenanceProgramClass::CveRemediation);
        let state = sample_state();

        // auto_merged = true refused.
        let mut auto_cand = sample_candidate();
        auto_cand.auto_merged = true;
        let v1 = evaluate_maintenance_candidate(&contract, &state, &auto_cand).unwrap();
        assert_eq!(v1.decision, MaintenanceDecision::DenyPolicyViolation);
        assert!(
            v1.violations
                .iter()
                .any(|v| v.contains("MAINTENANCE_AUTO_MERGE_FORBIDDEN"))
        );
        assert!(!v1.can_promote_to_pr);

        // Path escape refused.
        let mut escape_cand = sample_candidate();
        escape_cand.proposed_paths = vec!["src/crypto/../../etc/passwd".to_string()];
        let v2 = evaluate_maintenance_candidate(&contract, &state, &escape_cand).unwrap();
        assert_eq!(v2.decision, MaintenanceDecision::DenyPolicyViolation);
        assert!(
            v2.violations
                .iter()
                .any(|v| v.contains("MAINTENANCE_PATH_ESCAPE_DENIED"))
        );

        // Consecutive validation failure circuit breaker pauses execution.
        let mut breaker_state = state.clone();
        breaker_state.consecutive_validation_failures = 2;
        let v3 =
            evaluate_maintenance_candidate(&contract, &breaker_state, &sample_candidate()).unwrap();
        assert_eq!(v3.decision, MaintenanceDecision::PauseCircuitBreaker);
        assert!(v3.circuit_breaker_tripped);
        assert!(!v3.can_promote_to_pr);

        // Stale baseline circuit breaker pauses execution.
        let mut stale_state = state;
        stale_state.now_unix = stale_state.baseline_captured_unix + 7_200;
        let v4 =
            evaluate_maintenance_candidate(&contract, &stale_state, &sample_candidate()).unwrap();
        assert_eq!(v4.decision, MaintenanceDecision::PauseCircuitBreaker);
        assert!(v4.circuit_breaker_tripped);
    }
}
