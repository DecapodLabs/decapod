//! Pre-merge counterfactual impact and what-if simulation kernel (`inquisition.simulate`, #2460).
//!
//! Deterministically evaluates proposed file, IaC, SQL, secret/IAM, dependency, and
//! public-contract mutations against a repository snapshot without mutating any working
//! tree, Git reference, or SQLite database (`mutates_repository: false`).
//!
//! Epistemic and governance invariants:
//! - Every report is strictly labeled `CounterfactualEstimate`.
//! - `authoritative: false`, `grants_readiness: false`, `bypasses_decapod_validate: false`,
//!   and `mutates_repository: false` are hard structural invariants; any artifact that
//!   attempts to flip them fails closed during verification.
//! - Every report MUST carry non-empty `unobserved_disclosures` documenting blind spots
//!   that static counterfactual analysis cannot observe (live data distributions, uncompiled
//!   external downstream consumers, live cloud IAM bindings, unexecuted runtime paths).
//! - All blast-radius scores, risk deltas, and confidence intervals use exact integer basis
//!   points (`0..=10_000` bps) rather than floating-point numbers so results are reproducible
//!   across architectures.

use crate::core::error::DecapodError;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path};
use std::process::Command;

/// Canonical versioned schema identifier for counterfactual simulation reports (#2460).
pub const SIMULATION_REPORT_SCHEMA: &str = "decapod.simulation-report.v1";
/// Mandatory non-authoritative epistemic label for simulated outputs.
pub const COUNTERFACTUAL_EPISTEMIC_LABEL: &str = "CounterfactualEstimate";
/// Maximum number of workspace files inspected during bounded read-only blast-radius scanning.
pub const MAX_SCAN_FILES: usize = 2048;
/// Maximum byte length of an individual file read during read-only reverse-reference scanning.
pub const MAX_SCAN_FILE_BYTES: u64 = 256 * 1024;
/// Maximum total patch size admitted for in-memory diff parsing (4 MiB).
pub const MAX_PATCH_BYTES: usize = 4 * 1024 * 1024;
/// Maximum number of proposed mutations admitted per simulation invocation.
pub const MAX_PROPOSED_MUTATIONS: usize = 1024;

/// Kind of candidate mutation evaluated by the counterfactual simulator.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum ProposedMutationKind {
    FileEdit,
    FileAdd,
    FileDelete,
    IacChange,
    SqlMigration,
    SecretBindingChange,
    DependencyBump,
    ContractChange,
}

impl ProposedMutationKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FileEdit => "file_edit",
            Self::FileAdd => "file_add",
            Self::FileDelete => "file_delete",
            Self::IacChange => "iac_change",
            Self::SqlMigration => "sql_migration",
            Self::SecretBindingChange => "secret_binding_change",
            Self::DependencyBump => "dependency_bump",
            Self::ContractChange => "contract_change",
        }
    }
}

/// A single candidate change supplied explicitly or parsed from a unified diff.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProposedMutation {
    /// Canonical repository-relative path (no `..`, leading `/`, or `\`).
    pub path: String,
    pub kind: ProposedMutationKind,
    /// Optional unified diff or changed content excerpt (redacted before persistence/reporting).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_excerpt: Option<String>,
    /// Added line count estimate.
    #[serde(default)]
    pub added_lines: u64,
    /// Removed line count estimate.
    #[serde(default)]
    pub removed_lines: u64,
    /// Optional known cross-repository consumers declared by topology metadata.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cross_repo_consumers: Vec<String>,
}

/// Optional historical regression prior for a path prefix or component.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HistoricalRegressionPrior {
    /// Canonical repository-relative path prefix (e.g. `src/decapod/core/validate`).
    pub component_prefix: String,
    /// Historical incident/regression rate in basis points (`0..=10_000`).
    pub historical_regression_bps: u32,
    /// Number of historical merged PR samples backing this prior.
    pub sample_count: u64,
    /// Expected latency or resource delta in basis points (positive = regression, negative = improvement).
    #[serde(default)]
    pub expected_resource_delta_bps: i32,
}

/// Input specification for a zero-write `inquisition.simulate` invocation.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SimulationRequest {
    /// Optional base Git ref/SHA for read-only `git diff <base>..<head>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_ref: Option<String>,
    /// Optional head Git ref/SHA for read-only `git diff <base>..<head>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_ref: Option<String>,
    /// Optional unified diff patch text evaluated purely in memory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patch_text: Option<String>,
    /// Explicit proposed mutations (combined deterministically with git/patch mutations).
    #[serde(default)]
    pub proposed_mutations: Vec<ProposedMutation>,
    /// Optional current scorecard tier (e.g. `"gold"`, `"silver"`, `"bronze"`) for predicted tier delta.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_scorecard_tier: Option<String>,
    /// Optional historical regression priors from prior component diffs.
    #[serde(default)]
    pub historical_priors: Vec<HistoricalRegressionPrior>,
}

/// Architectural surface touched or transitively affected by a candidate diff.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum ImpactedSurface {
    SourceCode,
    PublicApiContract,
    DatabaseSchema,
    InfrastructureAsCode,
    SecretOrIamBinding,
    DependencyGraph,
    GovernancePolicy,
    CiWorkflow,
}

/// Transitive intra-repo and cross-repo blast radius classification.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BlastRadiusSummary {
    pub directly_modified_paths: Vec<String>,
    pub transitive_intra_repo_dependents: Vec<String>,
    pub cross_repo_consumers: Vec<String>,
    pub impacted_surfaces: Vec<ImpactedSurface>,
    pub total_added_lines: u64,
    pub total_removed_lines: u64,
    /// Deterministic blast-radius score in integer basis points (`0..=10_000`).
    pub blast_radius_score_bps: u32,
}

/// Severity classification for simulated findings.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum RiskTier {
    Low,
    Moderate,
    High,
    Critical,
}

impl RiskTier {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Moderate => "moderate",
            Self::High => "high",
            Self::Critical => "critical",
        }
    }
}

/// Classification of database schema or public API compatibility / lock hazards.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SchemaApiFinding {
    pub path: String,
    pub category: String,
    pub severity: RiskTier,
    pub summary: String,
}

/// Secret, credential, or IAM binding drift finding (always redacted, never plaintext).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SecretIamFinding {
    pub path: String,
    pub drift_kind: String,
    pub severity: RiskTier,
    pub summary: String,
}

/// Dependency or supply-chain impact finding.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DependencyImpactFinding {
    pub path: String,
    pub ecosystem: String,
    pub severity: RiskTier,
    pub summary: String,
}

/// Compliance control and scorecard tier impact projection.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ComplianceImpactSummary {
    pub affected_controls: Vec<String>,
    pub cryptography_touch_detected: bool,
    pub governance_policy_touch_detected: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_scorecard_tier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub predicted_scorecard_tier: Option<String>,
    pub predicted_tier_regression: bool,
}

/// Quantitative risk delta and confidence interval (integer basis points, `0..=10_000`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RiskDeltaSummary {
    /// Signed composite risk delta in integer basis points (`-10_000..=10_000`).
    pub risk_delta_bps: i32,
    /// Predicted resource/latency regression delta in basis points from historical priors.
    pub resource_delta_bps: i32,
    /// Lower confidence bound on estimated risk (`0..=10_000`).
    pub confidence_low_bps: u32,
    /// Upper confidence bound on estimated risk (`0..=10_000`, `>= confidence_low_bps`).
    pub confidence_high_bps: u32,
    pub risk_tier: RiskTier,
    pub matched_prior_components: Vec<String>,
}

/// Explicit disclosure of a blind spot or unobserved dimension of the simulation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UnobservedDisclosure {
    pub code: String,
    pub domain: String,
    pub detail: String,
}

/// Canonical pre-merge counterfactual simulation report (`decapod.simulation-report.v1`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SimulationReport {
    pub schema: String,
    /// Always `"CounterfactualEstimate"`.
    pub epistemic_label: String,
    /// Always `false` — simulation output is advisory and never authoritative.
    pub authoritative: bool,
    /// Always `false` — simulation never grants publication or merge readiness.
    pub grants_readiness: bool,
    /// Always `false` — simulation never replaces or bypasses `decapod validate`.
    pub bypasses_decapod_validate: bool,
    /// Always `false` — simulation executes over physically zero-write snapshots.
    pub mutates_repository: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_ref: Option<String>,
    pub mutation_count: usize,
    pub blast_radius: BlastRadiusSummary,
    pub schema_api_findings: Vec<SchemaApiFinding>,
    pub secret_iam_findings: Vec<SecretIamFinding>,
    pub dependency_findings: Vec<DependencyImpactFinding>,
    pub compliance_impact: ComplianceImpactSummary,
    pub risk_delta: RiskDeltaSummary,
    pub required_verification_lanes: Vec<String>,
    pub unobserved_disclosures: Vec<UnobservedDisclosure>,
    /// Canonical SHA-256 digest of the report body (`sha256:<64-hex>`).
    pub report_sha256: String,
}

/// Result of verifying a `SimulationReport` for epistemic honesty and integrity.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SimulationVerificationResult {
    pub valid: bool,
    pub schema: String,
    pub violations: Vec<String>,
    pub expected_report_sha256: String,
}

/// Validate a repository-relative path for simulation input (no traversal, absolute, or backslash).
pub fn validate_relative_path(raw: &str) -> Result<String, DecapodError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains('\0')
        || trimmed.contains('\\')
        || trimmed.starts_with('/')
    {
        return Err(DecapodError::ValidationError(format!(
            "SIMULATION_INVALID_PATH: path '{raw}' must be a canonical repository-relative path"
        )));
    }
    let mut parts = Vec::new();
    for comp in Path::new(trimmed).components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_string_lossy();
                if s.is_empty() {
                    return Err(DecapodError::ValidationError(format!(
                        "SIMULATION_INVALID_PATH: empty path segment in '{raw}'"
                    )));
                }
                parts.push(s.into_owned());
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(DecapodError::ValidationError(format!(
                    "SIMULATION_INVALID_PATH: traversal or root component rejected in '{raw}'"
                )));
            }
        }
    }
    if parts.is_empty() {
        return Err(DecapodError::ValidationError(format!(
            "SIMULATION_INVALID_PATH: path '{raw}' resolved to empty path"
        )));
    }
    Ok(parts.join("/"))
}

/// Parse a unified diff (e.g. `git diff` output or `--patch <file>`) purely in memory.
pub fn parse_unified_diff(patch_text: &str) -> Result<Vec<ProposedMutation>, DecapodError> {
    if patch_text.len() > MAX_PATCH_BYTES {
        return Err(DecapodError::ValidationError(format!(
            "SIMULATION_PATCH_TOO_LARGE: patch exceeds {MAX_PATCH_BYTES} byte limit"
        )));
    }

    let mut mutations: BTreeMap<String, ProposedMutation> = BTreeMap::new();
    let mut current_path: Option<String> = None;
    let mut current_old_devnull = false;
    let mut current_new_devnull = false;
    let mut excerpt_lines: Vec<String> = Vec::new();

    let flush_excerpt = |mutations: &mut BTreeMap<String, ProposedMutation>,
                         path: &Option<String>,
                         buf: &mut Vec<String>| {
        if let Some(p) = path
            && let Some(entry) = mutations.get_mut(p)
            && !buf.is_empty()
        {
            let joined = buf.join("\n");
            let redacted = redact_excerpt(&joined);
            entry.diff_excerpt = Some(match entry.diff_excerpt.take() {
                Some(prev) => format!("{prev}\n{redacted}"),
                None => redacted,
            });
        }
        buf.clear();
    };

    for line in patch_text.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            flush_excerpt(&mut mutations, &current_path, &mut excerpt_lines);
            current_path = None;
            current_old_devnull = false;
            current_new_devnull = false;
            let tokens: Vec<&str> = rest.split_whitespace().collect();
            if tokens.len() >= 2 {
                let candidate = tokens[1].strip_prefix("b/").unwrap_or(tokens[1]);
                let canonical = validate_relative_path(candidate)?;
                current_path = Some(canonical.clone());
                mutations
                    .entry(canonical.clone())
                    .or_insert_with(|| ProposedMutation {
                        path: canonical.clone(),
                        kind: infer_mutation_kind(&canonical, ProposedMutationKind::FileEdit),
                        diff_excerpt: None,
                        added_lines: 0,
                        removed_lines: 0,
                        cross_repo_consumers: Vec::new(),
                    });
            }
            continue;
        }
        if let Some(old_path) = line.strip_prefix("--- ") {
            if old_path.trim() == "/dev/null" {
                current_old_devnull = true;
            }
            continue;
        }
        if let Some(new_path) = line.strip_prefix("+++ ") {
            let trimmed = new_path.trim();
            if trimmed == "/dev/null" {
                current_new_devnull = true;
                if let Some(ref p) = current_path
                    && let Some(entry) = mutations.get_mut(p)
                {
                    entry.kind = ProposedMutationKind::FileDelete;
                }
            } else {
                let cleaned = trimmed.strip_prefix("b/").unwrap_or(trimmed);
                let canonical = validate_relative_path(cleaned)?;
                let base_kind = if current_old_devnull {
                    ProposedMutationKind::FileAdd
                } else {
                    ProposedMutationKind::FileEdit
                };
                let inferred = infer_mutation_kind(&canonical, base_kind);
                current_path = Some(canonical.clone());
                let entry =
                    mutations
                        .entry(canonical.clone())
                        .or_insert_with(|| ProposedMutation {
                            path: canonical,
                            kind: inferred,
                            diff_excerpt: None,
                            added_lines: 0,
                            removed_lines: 0,
                            cross_repo_consumers: Vec::new(),
                        });
                entry.kind = inferred;
            }
            continue;
        }
        if let Some(ref p) = current_path {
            if line.starts_with('+') && !line.starts_with("+++") {
                if let Some(entry) = mutations.get_mut(p) {
                    entry.added_lines = entry.added_lines.saturating_add(1);
                }
                if excerpt_lines.len() < 120 {
                    excerpt_lines.push(line.to_string());
                }
            } else if line.starts_with('-') && !line.starts_with("---") {
                if let Some(entry) = mutations.get_mut(p) {
                    entry.removed_lines = entry.removed_lines.saturating_add(1);
                    if current_new_devnull {
                        entry.kind = ProposedMutationKind::FileDelete;
                    }
                }
                if excerpt_lines.len() < 120 {
                    excerpt_lines.push(line.to_string());
                }
            }
        }
    }
    flush_excerpt(&mut mutations, &current_path, &mut excerpt_lines);

    Ok(mutations.into_values().collect())
}

/// Read-only git diff loader between two committed refs (`git diff --no-ext-diff <base>..<head>`).
/// Never mutates the working tree, index, or `.git` directory.
fn collect_git_diff_read_only(
    repo_root: &Path,
    base_ref: &str,
    head_ref: &str,
) -> Result<String, DecapodError> {
    let validate_ref = |r: &str| -> Result<(), DecapodError> {
        let trimmed = r.trim();
        if trimmed.is_empty()
            || trimmed.starts_with('-')
            || trimmed.contains('\0')
            || trimmed.contains("..")
            || trimmed.chars().any(char::is_whitespace)
        {
            return Err(DecapodError::ValidationError(format!(
                "SIMULATION_INVALID_GIT_REF: unsafe git reference '{r}'"
            )));
        }
        Ok(())
    };
    validate_ref(base_ref)?;
    validate_ref(head_ref)?;

    let range = format!("{}..{}", base_ref.trim(), head_ref.trim());
    let output = Command::new("git")
        .current_dir(repo_root)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(["diff", "--no-ext-diff", "--unified=3", &range])
        .output()
        .map_err(|e| {
            DecapodError::ValidationError(format!(
                "SIMULATION_GIT_DIFF_FAILED: unable to invoke read-only git diff: {e}"
            ))
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(DecapodError::ValidationError(format!(
            "SIMULATION_GIT_DIFF_FAILED: git diff {range} failed: {}",
            stderr.trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Execute the deterministic zero-write counterfactual impact simulation kernel (`inquisition.simulate`).
///
/// Guarantees zero repository writes: reads files/git strictly read-only and returns a
/// canonical `SimulationReport` with `authoritative: false`, `grants_readiness: false`,
/// `bypasses_decapod_validate: false`, `mutates_repository: false`, and
/// `epistemic_label: "CounterfactualEstimate"`.
pub fn simulate_counterfactual(
    repo_root: Option<&Path>,
    request: &SimulationRequest,
) -> Result<SimulationReport, DecapodError> {
    let mut merged: BTreeMap<String, ProposedMutation> = BTreeMap::new();

    // 1. Optional read-only git diff range.
    if let (Some(base), Some(head)) = (&request.base_ref, &request.head_ref) {
        let root = repo_root.ok_or_else(|| {
            DecapodError::ValidationError(
                "SIMULATION_REPO_ROOT_REQUIRED: --base/--head simulation requires a repository root"
                    .to_string(),
            )
        })?;
        let diff_text = collect_git_diff_read_only(root, base, head)?;
        for m in parse_unified_diff(&diff_text)? {
            merge_mutation(&mut merged, m)?;
        }
    } else if request.base_ref.is_some() || request.head_ref.is_some() {
        return Err(DecapodError::ValidationError(
            "SIMULATION_INCOMPLETE_RANGE: both base_ref and head_ref must be supplied together"
                .to_string(),
        ));
    }

    // 2. Optional in-memory unified patch.
    if let Some(patch) = &request.patch_text {
        for m in parse_unified_diff(patch)? {
            merge_mutation(&mut merged, m)?;
        }
    }

    // 3. Explicit structured proposed mutations.
    for m in &request.proposed_mutations {
        let canonical = validate_relative_path(&m.path)?;
        let mut normalized = m.clone();
        normalized.path = canonical;
        normalized.diff_excerpt = normalized.diff_excerpt.as_deref().map(redact_excerpt);
        merge_mutation(&mut merged, normalized)?;
    }

    if merged.len() > MAX_PROPOSED_MUTATIONS {
        return Err(DecapodError::ValidationError(format!(
            "SIMULATION_MUTATION_LIMIT_EXCEEDED: {} mutations exceed limit {}",
            merged.len(),
            MAX_PROPOSED_MUTATIONS
        )));
    }

    let mutations: Vec<ProposedMutation> = merged.into_values().collect();
    let directly_modified: Vec<String> = mutations.iter().map(|m| m.path.clone()).collect();

    // 4. Bounded read-only reverse-reference scan for intra-repo blast radius.
    let (transitive_dependents, scan_truncated) = match repo_root {
        Some(root) => scan_intra_repo_dependents_read_only(root, &directly_modified),
        None => (Vec::new(), false),
    };

    let mut cross_repo: BTreeSet<String> = BTreeSet::new();
    let mut surfaces: BTreeSet<ImpactedSurface> = BTreeSet::new();
    let mut schema_api_findings: Vec<SchemaApiFinding> = Vec::new();
    let mut secret_iam_findings: Vec<SecretIamFinding> = Vec::new();
    let mut dependency_findings: Vec<DependencyImpactFinding> = Vec::new();
    let mut affected_controls: BTreeSet<String> = BTreeSet::new();
    let mut required_lanes: BTreeSet<String> = BTreeSet::new();
    required_lanes.insert("decapod_validate_mandatory".to_string());

    let mut total_added: u64 = 0;
    let mut total_removed: u64 = 0;
    let mut crypto_touch = false;
    let mut gov_policy_touch = false;

    for m in &mutations {
        total_added = total_added.saturating_add(m.added_lines);
        total_removed = total_removed.saturating_add(m.removed_lines);
        for consumer in &m.cross_repo_consumers {
            let c = consumer.trim();
            if !c.is_empty() {
                cross_repo.insert(c.to_string());
            }
        }

        let path_lc = m.path.to_ascii_lowercase();
        let excerpt = m.diff_excerpt.as_deref().unwrap_or("");
        let excerpt_lc = excerpt.to_ascii_lowercase();

        classify_surfaces(&path_lc, m.kind, &mut surfaces);

        // Schema / SQL migration and public API breaking-change detection.
        analyze_schema_and_api(
            &m.path,
            &path_lc,
            m.kind,
            excerpt,
            &excerpt_lc,
            &mut schema_api_findings,
            &mut affected_controls,
            &mut required_lanes,
        );

        // Secret / IAM / privilege drift detection.
        analyze_secret_and_iam(
            &m.path,
            &path_lc,
            m.kind,
            &excerpt_lc,
            &mut secret_iam_findings,
            &mut affected_controls,
            &mut required_lanes,
        );

        // Dependency / supply-chain manifest changes.
        analyze_dependencies(
            &m.path,
            &path_lc,
            m.kind,
            &mut dependency_findings,
            &mut affected_controls,
            &mut required_lanes,
        );

        // Cryptography / PQ agility touch detection.
        if is_crypto_sensitive(&path_lc, &excerpt_lc) {
            crypto_touch = true;
            affected_controls.insert("CryptographicCustody".to_string());
            required_lanes.insert("formal_proof".to_string());
            required_lanes.insert("security_audit".to_string());
        }

        // Governance / CI / policy boundary touch detection.
        if path_lc.starts_with(".decapod/")
            || path_lc.starts_with(".github/workflows/")
            || path_lc.contains("policy")
            || path_lc.contains("gatekeeper")
        {
            gov_policy_touch = true;
            affected_controls.insert("ChangeControl".to_string());
            affected_controls.insert("ReleaseGovernance".to_string());
            required_lanes.insert("governance_policy_conformance".to_string());
        }

        if matches!(m.kind, ProposedMutationKind::IacChange)
            || path_lc.ends_with(".tf")
            || path_lc.ends_with(".tfvars")
            || path_lc.contains("k8s/")
            || path_lc.contains("helm/")
            || path_lc.contains("terraform/")
        {
            affected_controls.insert("InfrastructureIntegrity".to_string());
            required_lanes.insert("iac_plan_dry_run".to_string());
        }

        if path_lc.ends_with(".rs") {
            required_lanes.insert("unit_and_integration_tests".to_string());
        }
    }

    if !cross_repo.is_empty() {
        affected_controls.insert("CrossRepoContractCompatibility".to_string());
        required_lanes.insert("contract_conformance".to_string());
    }

    // 5. Compute deterministic integer basis-point blast radius & risk deltas.
    let blast_radius_score_bps = compute_blast_radius_bps(
        directly_modified.len(),
        transitive_dependents.len(),
        cross_repo.len(),
        surfaces.len(),
        total_added.saturating_add(total_removed),
    );

    let (risk_delta_bps, resource_delta_bps, matched_priors) = compute_risk_delta_bps(
        blast_radius_score_bps,
        &schema_api_findings,
        &secret_iam_findings,
        &dependency_findings,
        crypto_touch,
        gov_policy_touch,
        &directly_modified,
        &request.historical_priors,
    );

    let risk_tier = classify_risk_tier(risk_delta_bps, &schema_api_findings, &secret_iam_findings);

    let (confidence_low_bps, confidence_high_bps) = compute_confidence_bounds_bps(
        mutations.len(),
        repo_root.is_some(),
        !matched_priors.is_empty(),
        scan_truncated,
        !cross_repo.is_empty(),
    );

    let (predicted_tier, predicted_regression) = predict_scorecard_tier(
        request.current_scorecard_tier.as_deref(),
        risk_tier,
        &secret_iam_findings,
    );

    // 6. Mandatory explicit blind-spot disclosures (always non-empty).
    let mut unobserved_disclosures = vec![
        UnobservedDisclosure {
            code: "UNOBSERVED_RUNTIME_EXECUTION".to_string(),
            domain: "execution".to_string(),
            detail: "Counterfactual simulation is strictly static and zero-write; candidate tests, builds, and decapod validate have not been executed.".to_string(),
        },
        UnobservedDisclosure {
            code: "UNOBSERVED_PRODUCTION_DATA_DISTRIBUTION".to_string(),
            domain: "database".to_string(),
            detail: "Live table sizes, index selectivity, and production lock contention are not observed from repository snapshots.".to_string(),
        },
        UnobservedDisclosure {
            code: "UNOBSERVED_LIVE_IAM_AND_SECRET_STATE".to_string(),
            domain: "security".to_string(),
            detail: "Live cloud IAM bindings, KMS policies, and external secret-manager versions are not queried during offline simulation.".to_string(),
        },
    ];
    if !cross_repo.is_empty() {
        unobserved_disclosures.push(UnobservedDisclosure {
            code: "UNOBSERVED_EXTERNAL_REPO_COMPILATION".to_string(),
            domain: "cross_repo".to_string(),
            detail: "Declared cross-repository consumers were not checked out or compiled against the proposed diff.".to_string(),
        });
    }
    if repo_root.is_none() {
        unobserved_disclosures.push(UnobservedDisclosure {
            code: "UNOBSERVED_WORKSPACE_DEPENDENCY_GRAPH".to_string(),
            domain: "blast_radius".to_string(),
            detail: "No local repository snapshot was supplied; intra-repository reverse-reference scanning was skipped.".to_string(),
        });
    } else if scan_truncated {
        unobserved_disclosures.push(UnobservedDisclosure {
            code: "BOUNDED_SCAN_FILE_LIMIT_REACHED".to_string(),
            domain: "blast_radius".to_string(),
            detail: format!(
                "Read-only intra-repository reverse-reference scanning stopped at MAX_SCAN_FILES ({MAX_SCAN_FILES}); additional dependents may exist."
            ),
        });
    }
    if matched_priors.is_empty() {
        unobserved_disclosures.push(UnobservedDisclosure {
            code: "NO_HISTORICAL_REGRESSION_PRIORS".to_string(),
            domain: "performance".to_string(),
            detail: "No matching historical component regression priors were supplied; resource delta defaults to 0 bps.".to_string(),
        });
    }

    let mut report = SimulationReport {
        schema: SIMULATION_REPORT_SCHEMA.to_string(),
        epistemic_label: COUNTERFACTUAL_EPISTEMIC_LABEL.to_string(),
        authoritative: false,
        grants_readiness: false,
        bypasses_decapod_validate: false,
        mutates_repository: false,
        base_ref: request.base_ref.clone(),
        head_ref: request.head_ref.clone(),
        mutation_count: mutations.len(),
        blast_radius: BlastRadiusSummary {
            directly_modified_paths: directly_modified,
            transitive_intra_repo_dependents: transitive_dependents,
            cross_repo_consumers: cross_repo.into_iter().collect(),
            impacted_surfaces: surfaces.into_iter().collect(),
            total_added_lines: total_added,
            total_removed_lines: total_removed,
            blast_radius_score_bps,
        },
        schema_api_findings,
        secret_iam_findings,
        dependency_findings,
        compliance_impact: ComplianceImpactSummary {
            affected_controls: affected_controls.into_iter().collect(),
            cryptography_touch_detected: crypto_touch,
            governance_policy_touch_detected: gov_policy_touch,
            baseline_scorecard_tier: request.current_scorecard_tier.clone(),
            predicted_scorecard_tier: predicted_tier,
            predicted_tier_regression: predicted_regression,
        },
        risk_delta: RiskDeltaSummary {
            risk_delta_bps,
            resource_delta_bps,
            confidence_low_bps,
            confidence_high_bps,
            risk_tier,
            matched_prior_components: matched_priors,
        },
        required_verification_lanes: required_lanes.into_iter().collect(),
        unobserved_disclosures,
        report_sha256: String::new(),
    };
    report.report_sha256 = compute_report_sha256(&report)?;
    Ok(report)
}

/// Compute canonical SHA-256 digest over a `SimulationReport` (with `report_sha256` cleared).
pub fn compute_report_sha256(report: &SimulationReport) -> Result<String, DecapodError> {
    let mut normalized = report.clone();
    normalized.report_sha256.clear();
    let bytes = serde_json::to_vec(&normalized)
        .map_err(|e| DecapodError::ValidationError(format!("SIMULATION_SERIALIZE_ERROR: {e}")))?;
    let mut hasher = Sha256::new();
    hasher.update(b"decapod.simulation-report.v1:");
    hasher.update(&bytes);
    Ok(format!("sha256:{:x}", hasher.finalize()))
}

/// Verify that a `SimulationReport` upholds every non-authority, zero-write,
/// epistemic honesty, disclosure, and digest-integrity invariant.
pub fn verify_simulation_report(report: &SimulationReport) -> SimulationVerificationResult {
    let mut violations = Vec::new();
    if report.schema != SIMULATION_REPORT_SCHEMA {
        violations.push(format!(
            "SIMULATION_SCHEMA_INVALID: expected '{}', got '{}'",
            SIMULATION_REPORT_SCHEMA, report.schema
        ));
    }
    if report.epistemic_label != COUNTERFACTUAL_EPISTEMIC_LABEL {
        violations.push(format!(
            "SIMULATION_EPISTEMIC_LABEL_INVALID: expected '{}', got '{}'",
            COUNTERFACTUAL_EPISTEMIC_LABEL, report.epistemic_label
        ));
    }
    if report.authoritative {
        violations.push(
            "SIMULATION_AUTHORITY_VIOLATION: counterfactual simulation reports must always set authoritative=false".to_string(),
        );
    }
    if report.grants_readiness {
        violations.push(
            "SIMULATION_READINESS_VIOLATION: counterfactual simulation reports must always set grants_readiness=false".to_string(),
        );
    }
    if report.bypasses_decapod_validate {
        violations.push(
            "SIMULATION_VALIDATE_BYPASS_VIOLATION: counterfactual simulation reports must always set bypasses_decapod_validate=false".to_string(),
        );
    }
    if report.mutates_repository {
        violations.push(
            "SIMULATION_MUTATION_VIOLATION: counterfactual simulation reports must always set mutates_repository=false".to_string(),
        );
    }
    if report.unobserved_disclosures.is_empty() {
        violations.push(
            "SIMULATION_MISSING_DISCLOSURES: unobserved_disclosures must be non-empty".to_string(),
        );
    }
    if report.risk_delta.confidence_low_bps > report.risk_delta.confidence_high_bps
        || report.risk_delta.confidence_high_bps > 10_000
    {
        violations.push(format!(
            "SIMULATION_INVALID_CONFIDENCE_BOUNDS: [{}, {}] outside valid [0..=10000] ordering",
            report.risk_delta.confidence_low_bps, report.risk_delta.confidence_high_bps
        ));
    }
    if report.blast_radius.blast_radius_score_bps > 10_000 {
        violations.push(format!(
            "SIMULATION_INVALID_BLAST_RADIUS: {} exceeds 10000 bps",
            report.blast_radius.blast_radius_score_bps
        ));
    }

    let expected_report_sha256 = compute_report_sha256(report).unwrap_or_default();
    if report.report_sha256 != expected_report_sha256 {
        violations.push(format!(
            "SIMULATION_DIGEST_MISMATCH: expected '{expected_report_sha256}', got '{}'",
            report.report_sha256
        ));
    }

    SimulationVerificationResult {
        valid: violations.is_empty(),
        schema: report.schema.clone(),
        violations,
        expected_report_sha256,
    }
}

fn merge_mutation(
    merged: &mut BTreeMap<String, ProposedMutation>,
    incoming: ProposedMutation,
) -> Result<(), DecapodError> {
    if let Some(existing) = merged.get_mut(&incoming.path) {
        existing.added_lines = existing.added_lines.saturating_add(incoming.added_lines);
        existing.removed_lines = existing
            .removed_lines
            .saturating_add(incoming.removed_lines);
        if incoming.kind != ProposedMutationKind::FileEdit {
            existing.kind = incoming.kind;
        }
        if let Some(ex) = incoming.diff_excerpt {
            existing.diff_excerpt = Some(match existing.diff_excerpt.take() {
                Some(prev) => format!("{prev}\n{ex}"),
                None => ex,
            });
        }
        for c in incoming.cross_repo_consumers {
            if !existing.cross_repo_consumers.contains(&c) {
                existing.cross_repo_consumers.push(c);
            }
        }
    } else {
        merged.insert(incoming.path.clone(), incoming);
    }
    Ok(())
}

fn infer_mutation_kind(path: &str, fallback: ProposedMutationKind) -> ProposedMutationKind {
    let lc = path.to_ascii_lowercase();
    if lc.ends_with(".sql") || lc.contains("/migrations/") || lc.starts_with("migrations/") {
        ProposedMutationKind::SqlMigration
    } else if lc.ends_with(".tf")
        || lc.ends_with(".tfvars")
        || lc.contains("terraform/")
        || lc.contains("k8s/")
        || lc.contains("helm/")
    {
        ProposedMutationKind::IacChange
    } else if lc.ends_with("cargo.toml")
        || lc.ends_with("cargo.lock")
        || lc.ends_with("package.json")
        || lc.ends_with("package-lock.json")
        || lc.ends_with("go.mod")
        || lc.ends_with("requirements.txt")
    {
        ProposedMutationKind::DependencyBump
    } else if lc.contains("secret")
        || lc.contains("iam")
        || lc.contains("rbac")
        || lc.contains("kms")
    {
        ProposedMutationKind::SecretBindingChange
    } else if lc.ends_with(".proto")
        || lc.ends_with(".schema.json")
        || lc.contains("openapi")
        || lc.contains("contracts/")
    {
        ProposedMutationKind::ContractChange
    } else {
        fallback
    }
}

fn classify_surfaces(
    path_lc: &str,
    kind: ProposedMutationKind,
    surfaces: &mut BTreeSet<ImpactedSurface>,
) {
    match kind {
        ProposedMutationKind::SqlMigration => {
            surfaces.insert(ImpactedSurface::DatabaseSchema);
        }
        ProposedMutationKind::IacChange => {
            surfaces.insert(ImpactedSurface::InfrastructureAsCode);
        }
        ProposedMutationKind::SecretBindingChange => {
            surfaces.insert(ImpactedSurface::SecretOrIamBinding);
        }
        ProposedMutationKind::DependencyBump => {
            surfaces.insert(ImpactedSurface::DependencyGraph);
        }
        ProposedMutationKind::ContractChange => {
            surfaces.insert(ImpactedSurface::PublicApiContract);
        }
        ProposedMutationKind::FileAdd
        | ProposedMutationKind::FileEdit
        | ProposedMutationKind::FileDelete => {
            surfaces.insert(ImpactedSurface::SourceCode);
        }
    }

    if path_lc.ends_with(".sql") || path_lc.contains("migration") {
        surfaces.insert(ImpactedSurface::DatabaseSchema);
    }
    if path_lc.ends_with(".tf") || path_lc.contains("terraform") || path_lc.contains("k8s") {
        surfaces.insert(ImpactedSurface::InfrastructureAsCode);
    }
    if path_lc.starts_with(".github/workflows/") {
        surfaces.insert(ImpactedSurface::CiWorkflow);
    }
    if path_lc.starts_with(".decapod/") {
        surfaces.insert(ImpactedSurface::GovernancePolicy);
    }
    if path_lc.ends_with(".proto")
        || path_lc.ends_with(".schema.json")
        || path_lc.contains("openapi")
        || path_lc.ends_with("rpc.rs")
        || path_lc.ends_with("cli.rs")
    {
        surfaces.insert(ImpactedSurface::PublicApiContract);
    }
}

#[allow(clippy::too_many_arguments)]
fn analyze_schema_and_api(
    path: &str,
    path_lc: &str,
    kind: ProposedMutationKind,
    excerpt: &str,
    excerpt_lc: &str,
    findings: &mut Vec<SchemaApiFinding>,
    controls: &mut BTreeSet<String>,
    lanes: &mut BTreeSet<String>,
) {
    let is_sql = matches!(kind, ProposedMutationKind::SqlMigration)
        || path_lc.ends_with(".sql")
        || path_lc.contains("migration");

    if is_sql {
        controls.insert("DataIntegrity".to_string());
        lanes.insert("migration_validation".to_string());

        if excerpt_lc.contains("drop table") || excerpt_lc.contains("drop column") {
            findings.push(SchemaApiFinding {
                path: path.to_string(),
                category: "sql_destructive_ddl".to_string(),
                severity: RiskTier::Critical,
                summary: "Destructive SQL DDL (DROP TABLE / DROP COLUMN) detected; potential irreversible data loss and consumer breakage.".to_string(),
            });
        }
        if (excerpt_lc.contains("alter table") && excerpt_lc.contains("not null"))
            || excerpt_lc.contains("lock table")
            || (excerpt_lc.contains("alter column") && excerpt_lc.contains("type"))
        {
            findings.push(SchemaApiFinding {
                path: path.to_string(),
                category: "sql_table_lock_risk".to_string(),
                severity: RiskTier::High,
                summary: "Potential exclusive table-rewrite or ACCESS EXCLUSIVE lock hazard in SQL migration.".to_string(),
            });
        }
        if excerpt_lc.contains("create index") && !excerpt_lc.contains("concurrently") {
            findings.push(SchemaApiFinding {
                path: path.to_string(),
                category: "sql_blocking_index_build".to_string(),
                severity: RiskTier::Moderate,
                summary:
                    "CREATE INDEX without CONCURRENTLY may block concurrent writes on large tables."
                        .to_string(),
            });
        }
    }

    let is_contract = matches!(kind, ProposedMutationKind::ContractChange)
        || path_lc.ends_with(".proto")
        || path_lc.ends_with(".schema.json")
        || path_lc.contains("openapi")
        || path_lc.ends_with("rpc.rs")
        || path_lc.ends_with("cli.rs");

    if is_contract {
        controls.insert("InterfaceCompatibility".to_string());
        lanes.insert("contract_conformance".to_string());

        let removes_pub_item = excerpt.lines().any(|line| {
            let trimmed = line.trim_start();
            trimmed.starts_with('-')
                && !trimmed.starts_with("---")
                && (trimmed.contains("pub fn ")
                    || trimmed.contains("pub struct ")
                    || trimmed.contains("pub enum ")
                    || trimmed.contains("pub const "))
        });
        if removes_pub_item || matches!(kind, ProposedMutationKind::FileDelete) {
            findings.push(SchemaApiFinding {
                path: path.to_string(),
                category: "public_api_breaking_removal".to_string(),
                severity: RiskTier::High,
                summary: "Removal or signature mutation of public API / contract symbol detected."
                    .to_string(),
            });
        }
    }
}

fn analyze_secret_and_iam(
    path: &str,
    path_lc: &str,
    kind: ProposedMutationKind,
    excerpt_lc: &str,
    findings: &mut Vec<SecretIamFinding>,
    controls: &mut BTreeSet<String>,
    lanes: &mut BTreeSet<String>,
) {
    let iam_wildcard = excerpt_lc.contains("\"action\": \"*\"")
        || excerpt_lc.contains("actions = [\"*\"]")
        || excerpt_lc.contains("\"resource\": \"*\"")
        || excerpt_lc.contains("0.0.0.0/0")
        || excerpt_lc.contains("privileged: true")
        || excerpt_lc.contains("allowprivilegeescalation: true");

    if iam_wildcard {
        controls.insert("AccessControl".to_string());
        lanes.insert("security_audit".to_string());
        findings.push(SecretIamFinding {
            path: path.to_string(),
            drift_kind: "iam_wildcard_or_privilege_escalation".to_string(),
            severity: RiskTier::Critical,
            summary: "Wildcard IAM action/resource, open CIDR (0.0.0.0/0), or privileged container escalation pattern detected.".to_string(),
        });
    } else if matches!(kind, ProposedMutationKind::SecretBindingChange)
        || path_lc.contains("secret")
        || path_lc.contains("iam")
        || path_lc.contains("kms")
        || path_lc.contains("rbac")
        || excerpt_lc.contains("iam_policy")
        || excerpt_lc.contains("role_policy")
    {
        controls.insert("AccessControl".to_string());
        lanes.insert("security_audit".to_string());
        findings.push(SecretIamFinding {
            path: path.to_string(),
            drift_kind: "secret_or_iam_binding_drift".to_string(),
            severity: RiskTier::High,
            summary: "Secret binding, KMS key reference, or RBAC/IAM policy modification requires explicit authorization review.".to_string(),
        });
    }
}

fn analyze_dependencies(
    path: &str,
    path_lc: &str,
    kind: ProposedMutationKind,
    findings: &mut Vec<DependencyImpactFinding>,
    controls: &mut BTreeSet<String>,
    lanes: &mut BTreeSet<String>,
) {
    let ecosystem = if path_lc.ends_with("cargo.toml") || path_lc.ends_with("cargo.lock") {
        Some("cargo")
    } else if path_lc.ends_with("package.json") || path_lc.ends_with("package-lock.json") {
        Some("npm")
    } else if path_lc.ends_with("go.mod") || path_lc.ends_with("go.sum") {
        Some("go")
    } else if path_lc.ends_with("requirements.txt") || path_lc.ends_with("pyproject.toml") {
        Some("python")
    } else if matches!(kind, ProposedMutationKind::DependencyBump) {
        Some("generic")
    } else {
        None
    };

    if let Some(eco) = ecosystem {
        controls.insert("SupplyChainProvenance".to_string());
        lanes.insert("dependency_audit".to_string());
        findings.push(DependencyImpactFinding {
            path: path.to_string(),
            ecosystem: eco.to_string(),
            severity: RiskTier::Moderate,
            summary: format!(
                "Dependency manifest/lockfile mutation in '{eco}' ecosystem affects transitive supply-chain posture."
            ),
        });
    }
}

fn is_crypto_sensitive(path_lc: &str, excerpt_lc: &str) -> bool {
    let path_hit = path_lc.contains("crypto")
        || path_lc.contains("signer")
        || path_lc.contains("seal")
        || path_lc.contains("attest")
        || path_lc.contains("auth");
    let text_hit = excerpt_lc.contains("ed25519")
        || excerpt_lc.contains("ml-dsa")
        || excerpt_lc.contains("ml-kem")
        || excerpt_lc.contains("slh-dsa")
        || excerpt_lc.contains("sha1")
        || excerpt_lc.contains("md5")
        || excerpt_lc.contains("rsa_");
    path_hit || text_hit
}

fn scan_intra_repo_dependents_read_only(
    repo_root: &Path,
    directly_modified: &[String],
) -> (Vec<String>, bool) {
    if directly_modified.is_empty() {
        return (Vec::new(), false);
    }

    let modified_set: BTreeSet<&str> = directly_modified.iter().map(String::as_str).collect();
    let mut stems: Vec<String> = Vec::new();
    for p in directly_modified {
        if let Some(stem) = Path::new(p).file_stem().and_then(|s| s.to_str())
            && stem.len() >= 4
            && stem != "mod"
            && stem != "lib"
            && stem != "main"
            && stem != "index"
        {
            stems.push(stem.to_string());
        }
    }
    stems.sort();
    stems.dedup();
    if stems.is_empty() {
        return (Vec::new(), false);
    }

    let mut dependents: BTreeSet<String> = BTreeSet::new();
    let mut scanned = 0usize;
    let mut truncated = false;

    for entry in walkdir::WalkDir::new(repo_root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            !(name == ".git" || name == "target" || name == "node_modules" || name == ".decapod")
        })
    {
        let Ok(entry) = entry else { continue };
        if !entry.file_type().is_file() {
            continue;
        }
        if scanned >= MAX_SCAN_FILES {
            truncated = true;
            break;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if meta.len() > MAX_SCAN_FILE_BYTES {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(repo_root) else {
            continue;
        };
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        if modified_set.contains(rel_str.as_str()) {
            continue;
        }
        scanned += 1;
        let Ok(contents) = fs::read_to_string(entry.path()) else {
            continue;
        };
        if stems.iter().any(|stem| {
            contents.contains(&format!("::{stem}"))
                || contents.contains(&format!("mod {stem};"))
                || contents.contains(&format!("/{stem}."))
                || contents.contains(&format!("\"{stem}\""))
        }) {
            dependents.insert(rel_str);
        }
    }

    (dependents.into_iter().collect(), truncated)
}

fn compute_blast_radius_bps(
    direct_count: usize,
    transitive_count: usize,
    cross_repo_count: usize,
    surface_count: usize,
    total_line_churn: u64,
) -> u32 {
    let direct_pts = (direct_count as u64).saturating_mul(400).min(2_500);
    let transitive_pts = (transitive_count as u64).saturating_mul(250).min(2_500);
    let cross_repo_pts = (cross_repo_count as u64).saturating_mul(900).min(2_500);
    let surface_pts = (surface_count as u64).saturating_mul(350).min(1_500);
    let churn_pts = (total_line_churn / 25).saturating_mul(50).min(1_000);
    let total = direct_pts
        .saturating_add(transitive_pts)
        .saturating_add(cross_repo_pts)
        .saturating_add(surface_pts)
        .saturating_add(churn_pts);
    total.min(10_000) as u32
}

#[allow(clippy::too_many_arguments)]
fn compute_risk_delta_bps(
    blast_radius_bps: u32,
    schema_findings: &[SchemaApiFinding],
    secret_findings: &[SecretIamFinding],
    dep_findings: &[DependencyImpactFinding],
    crypto_touch: bool,
    gov_policy_touch: bool,
    directly_modified: &[String],
    priors: &[HistoricalRegressionPrior],
) -> (i32, i32, Vec<String>) {
    let mut risk: i32 = (blast_radius_bps / 2) as i32;
    for f in schema_findings {
        risk = risk.saturating_add(tier_weight_bps(f.severity));
    }
    for f in secret_findings {
        risk = risk.saturating_add(tier_weight_bps(f.severity));
    }
    for f in dep_findings {
        risk = risk.saturating_add(tier_weight_bps(f.severity));
    }
    if crypto_touch {
        risk = risk.saturating_add(1_200);
    }
    if gov_policy_touch {
        risk = risk.saturating_add(900);
    }

    let mut matched = BTreeSet::new();
    let mut prior_risk_acc: i64 = 0;
    let mut resource_delta_acc: i64 = 0;
    for prior in priors {
        if directly_modified
            .iter()
            .any(|p| p.starts_with(&prior.component_prefix))
        {
            matched.insert(prior.component_prefix.clone());
            prior_risk_acc =
                prior_risk_acc.saturating_add((prior.historical_regression_bps / 4) as i64);
            resource_delta_acc =
                resource_delta_acc.saturating_add(prior.expected_resource_delta_bps as i64);
        }
    }

    let final_risk = (risk as i64 + prior_risk_acc).clamp(-10_000, 10_000) as i32;
    let final_resource = resource_delta_acc.clamp(-10_000, 10_000) as i32;
    (final_risk, final_resource, matched.into_iter().collect())
}

const fn tier_weight_bps(tier: RiskTier) -> i32 {
    match tier {
        RiskTier::Low => 250,
        RiskTier::Moderate => 800,
        RiskTier::High => 1_800,
        RiskTier::Critical => 3_200,
    }
}

fn classify_risk_tier(
    risk_delta_bps: i32,
    schema_findings: &[SchemaApiFinding],
    secret_findings: &[SecretIamFinding],
) -> RiskTier {
    if schema_findings
        .iter()
        .any(|f| f.severity == RiskTier::Critical)
        || secret_findings
            .iter()
            .any(|f| f.severity == RiskTier::Critical)
        || risk_delta_bps >= 6_500
    {
        RiskTier::Critical
    } else if schema_findings.iter().any(|f| f.severity == RiskTier::High)
        || secret_findings.iter().any(|f| f.severity == RiskTier::High)
        || risk_delta_bps >= 3_500
    {
        RiskTier::High
    } else if risk_delta_bps >= 1_200 {
        RiskTier::Moderate
    } else {
        RiskTier::Low
    }
}

fn compute_confidence_bounds_bps(
    mutation_count: usize,
    has_repo_root: bool,
    has_priors: bool,
    scan_truncated: bool,
    has_cross_repo: bool,
) -> (u32, u32) {
    let mut center: u32 = if mutation_count == 0 { 9_000 } else { 5_500 };
    if has_repo_root {
        center = center.saturating_add(1_200);
    }
    if has_priors {
        center = center.saturating_add(800);
    }
    let mut half_width: u32 = 1_500;
    if !has_repo_root {
        half_width = half_width.saturating_add(1_000);
    }
    if scan_truncated {
        half_width = half_width.saturating_add(750);
    }
    if has_cross_repo {
        half_width = half_width.saturating_add(900);
    }
    let low = center.saturating_sub(half_width);
    let high = center.saturating_add(half_width).min(10_000);
    (low, high)
}

fn predict_scorecard_tier(
    baseline: Option<&str>,
    risk_tier: RiskTier,
    secret_findings: &[SecretIamFinding],
) -> (Option<String>, bool) {
    let Some(base) = baseline else {
        return (None, false);
    };
    let base_lc = base.trim().to_ascii_lowercase();
    let downgrade = matches!(risk_tier, RiskTier::Critical)
        || secret_findings.iter().any(|f| f.severity >= RiskTier::High);
    if !downgrade {
        return (Some(base.to_string()), false);
    }
    let predicted = match base_lc.as_str() {
        "platinum" => "gold",
        "gold" => "silver",
        "silver" => "bronze",
        _ => "needs_remediation",
    };
    (Some(predicted.to_string()), true)
}

/// Redact credential-looking literals in diff excerpts before attaching to reports.
fn redact_excerpt(raw: &str) -> String {
    let mut out = Vec::new();
    for line in raw.lines().take(120) {
        let lc = line.to_ascii_lowercase();
        if lc.contains("secret_key")
            || lc.contains("api_key")
            || lc.contains("password=")
            || lc.contains("bearer ")
            || lc.contains("ghp_")
            || lc.contains("sk_live_")
            || lc.contains("akia")
        {
            out.push("[REDACTED_CREDENTIAL_LIKE_LINE]".to_string());
        } else {
            out.push(line.to_string());
        }
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simulation_emits_non_authoritative_counterfactual_report() {
        let req = SimulationRequest {
            proposed_mutations: vec![
                ProposedMutation {
                    path: "migrations/0042_drop_legacy.sql".to_string(),
                    kind: ProposedMutationKind::SqlMigration,
                    diff_excerpt: Some(
                        "+DROP COLUMN legacy_token;\n+CREATE INDEX idx_u ON users(email);"
                            .to_string(),
                    ),
                    added_lines: 2,
                    removed_lines: 0,
                    cross_repo_consumers: vec!["downstream-indexer".to_string()],
                },
                ProposedMutation {
                    path: "infra/iam/role_policy.tf".to_string(),
                    kind: ProposedMutationKind::IacChange,
                    diff_excerpt: Some("+  actions = [\"*\"]\n".to_string()),
                    added_lines: 1,
                    removed_lines: 0,
                    cross_repo_consumers: vec![],
                },
            ],
            current_scorecard_tier: Some("gold".to_string()),
            historical_priors: vec![HistoricalRegressionPrior {
                component_prefix: "migrations/".to_string(),
                historical_regression_bps: 2_000,
                sample_count: 14,
                expected_resource_delta_bps: 450,
            }],
            ..Default::default()
        };

        let report = simulate_counterfactual(None, &req).expect("simulation must succeed");
        assert_eq!(report.schema, SIMULATION_REPORT_SCHEMA);
        assert_eq!(report.epistemic_label, COUNTERFACTUAL_EPISTEMIC_LABEL);
        assert!(!report.authoritative);
        assert!(!report.grants_readiness);
        assert!(!report.bypasses_decapod_validate);
        assert!(!report.mutates_repository);
        assert!(!report.unobserved_disclosures.is_empty());
        assert_eq!(report.risk_delta.risk_tier, RiskTier::Critical);
        assert!(report.compliance_impact.predicted_tier_regression);
        assert_eq!(
            report.compliance_impact.predicted_scorecard_tier.as_deref(),
            Some("silver")
        );
        assert!(verify_simulation_report(&report).valid);
    }

    #[test]
    fn verifier_refuses_grants_readiness_or_authoritative_flip() {
        let report = simulate_counterfactual(None, &SimulationRequest::default()).unwrap();
        let mut forged = report.clone();
        forged.grants_readiness = true;
        forged.report_sha256 = compute_report_sha256(&forged).unwrap();
        let res = verify_simulation_report(&forged);
        assert!(!res.valid);
        assert!(
            res.violations
                .iter()
                .any(|v| v.contains("SIMULATION_READINESS_VIOLATION"))
        );

        let mut forged_auth = report;
        forged_auth.authoritative = true;
        forged_auth.bypasses_decapod_validate = true;
        forged_auth.mutates_repository = true;
        forged_auth.epistemic_label = "AuthoritativeProof".to_string();
        forged_auth.report_sha256 = compute_report_sha256(&forged_auth).unwrap();
        let res2 = verify_simulation_report(&forged_auth);
        assert!(!res2.valid);
        assert!(res2.violations.len() >= 4);
    }

    #[test]
    fn rejects_path_traversal_in_patch_and_requests() {
        let bad_req = SimulationRequest {
            proposed_mutations: vec![ProposedMutation {
                path: "../outside.rs".to_string(),
                kind: ProposedMutationKind::FileEdit,
                diff_excerpt: None,
                added_lines: 1,
                removed_lines: 0,
                cross_repo_consumers: vec![],
            }],
            ..Default::default()
        };
        let err = simulate_counterfactual(None, &bad_req).unwrap_err();
        assert!(err.to_string().contains("SIMULATION_INVALID_PATH"));
    }
}
