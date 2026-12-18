//! Container-custody proof verifier for Supabase and Gatekeeper regressions (#1379).
//!
//! Encodes the `#1379` proof contract:
//! - Captures real container/workspace identity (`docker_available == true`, `in_container == true`,
//!   non-empty container identity, workspace path, and exact 40-hex candidate commit SHA).
//! - Explicitly refuses ordinary-host receipts (`in_container == false` or `docker_available == false`)
//!   as container-custody proof while keeping ordinary-host test results valid within their stated scope.
//! - Verifies all four required regression suites (`DefaultSuite`, `SupabasePreview`,
//!   `GatekeeperScanner`, `ParallelStorage`) ran inside the governed container workspace.
//! - Keeps `Passed`, `Skipped`, `Unavailable`, and `Failed` custody gates strictly distinct and
//!   retains unresolved findings verbatim.
//! - Confirms included native templates and scanner fixtures remain scanned and packaged—any
//!   fixture exemption or weakened publication policy fails closed.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Schema version for `#1379` container-custody proof reports.
pub const CONTAINER_CUSTODY_PROOF_SCHEMA_VERSION: &str = "decapod.container-custody-proof.v1";

/// Required regression suites that must execute inside a governed container workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CustodyRegressionSuite {
    DefaultSuite,
    SupabasePreview,
    GatekeeperScanner,
    ParallelStorage,
}

/// Ordered list of all four required regression suites for `#1379`.
pub fn required_custody_regression_suites() -> &'static [CustodyRegressionSuite] {
    &[
        CustodyRegressionSuite::DefaultSuite,
        CustodyRegressionSuite::SupabasePreview,
        CustodyRegressionSuite::GatekeeperScanner,
        CustodyRegressionSuite::ParallelStorage,
    ]
}

/// Distinct execution disposition for a custody gate or regression suite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CustodyGateDisposition {
    Passed,
    Failed,
    Skipped,
    Unavailable,
}

/// Container/workspace execution identity recorded at the exact candidate commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerExecutionIdentity {
    pub docker_available: bool,
    pub in_container: bool,
    pub container_id: Option<String>,
    pub workspace_root: String,
    pub candidate_commit_sha: String,
    pub validator_version: String,
}

/// Observation for one regression suite executed during container-custody proof.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustodySuiteResult {
    pub suite: CustodyRegressionSuite,
    pub disposition: CustodyGateDisposition,
    pub passed_count: u64,
    pub failed_count: u64,
    pub skipped_count: u64,
}

/// Full input describing a `#1379` container-custody verification run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerCustodyObservation {
    pub identity: ContainerExecutionIdentity,
    pub official_validation_passed_at_head: bool,
    pub native_templates_and_fixtures_scanned: bool,
    pub fixture_exemption_or_policy_weakening_present: bool,
    pub suites: Vec<CustodySuiteResult>,
    pub skipped_or_unavailable_custody_gates: Vec<String>,
    pub unresolved_findings: Vec<String>,
}

/// Verdict emitted by `evaluate_container_custody_proof`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerCustodyVerdict {
    /// Genuine in-container proof captured for exact candidate commit with zero skipped custody gates.
    ContainerCustodyProven,
    /// Ordinary host execution succeeded within host scope only; does NOT establish container custody.
    HostScopedOnlyNotContainerCustody,
    /// Required custody proof failed, skipped/unavailable, or policy weakened.
    CustodyProofFailedOrIncomplete,
}

/// Machine-readable report emitted by `evaluate_container_custody_proof`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerCustodyReport {
    pub schema_version: String,
    pub verdict: ContainerCustodyVerdict,
    pub establishes_container_custody: bool,
    pub ordinary_host_results_preserved: bool,
    pub missing_suites: Vec<CustodyRegressionSuite>,
    pub retained_unresolved_findings: Vec<String>,
    pub blockers: Vec<String>,
}

fn is_valid_40_hex_sha(sha: &str) -> bool {
    sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Evaluate a `#1379` container-custody observation, refusing ordinary-host receipts,
/// skipped/unavailable custody gates, fixture exemptions, or policy weakenings.
pub fn evaluate_container_custody_proof(
    obs: &ContainerCustodyObservation,
) -> ContainerCustodyReport {
    let mut blockers = Vec::new();
    let id = &obs.identity;

    let is_host_only = !id.docker_available || !id.in_container;
    if !id.docker_available {
        blockers.push("CONTAINER_CUSTODY_DOCKER_UNAVAILABLE".to_string());
    }
    if !id.in_container {
        blockers.push("CONTAINER_CUSTODY_NOT_IN_CONTAINER".to_string());
    }
    if id
        .container_id
        .as_deref()
        .is_none_or(|cid| cid.trim().is_empty())
    {
        blockers.push("CONTAINER_IDENTITY_MISSING".to_string());
    }
    if id.workspace_root.trim().is_empty() {
        blockers.push("CONTAINER_WORKSPACE_ROOT_MISSING".to_string());
    }
    if !is_valid_40_hex_sha(&id.candidate_commit_sha) {
        blockers.push("CONTAINER_CANDIDATE_SHA_INVALID".to_string());
    }
    if !obs.official_validation_passed_at_head {
        blockers.push("OFFICIAL_HEAD_VALIDATION_NOT_PASSED".to_string());
    }
    if !obs.native_templates_and_fixtures_scanned {
        blockers.push("NATIVE_TEMPLATES_OR_SCANNER_FIXTURES_UNSCANNED".to_string());
    }
    if obs.fixture_exemption_or_policy_weakening_present {
        blockers.push("FIXTURE_EXEMPTION_OR_POLICY_WEAKENING_FORBIDDEN".to_string());
    }

    let mut passed_suites = BTreeSet::new();
    let mut any_suite_failed = false;
    for result in &obs.suites {
        match result.disposition {
            CustodyGateDisposition::Passed if result.failed_count == 0 => {
                passed_suites.insert(result.suite);
            }
            CustodyGateDisposition::Passed | CustodyGateDisposition::Failed => {
                any_suite_failed = true;
                blockers.push(format!("CUSTODY_SUITE_FAILED:{:?}", result.suite));
            }
            CustodyGateDisposition::Skipped => {
                blockers.push(format!("CUSTODY_SUITE_SKIPPED:{:?}", result.suite));
            }
            CustodyGateDisposition::Unavailable => {
                blockers.push(format!("CUSTODY_SUITE_UNAVAILABLE:{:?}", result.suite));
            }
        }
    }

    let missing_suites: Vec<CustodyRegressionSuite> = required_custody_regression_suites()
        .iter()
        .copied()
        .filter(|s| !passed_suites.contains(s))
        .collect();
    if !missing_suites.is_empty() {
        blockers.push(format!(
            "CUSTODY_REQUIRED_SUITES_INCOMPLETE:missing={}",
            missing_suites.len()
        ));
    }

    for gate in &obs.skipped_or_unavailable_custody_gates {
        blockers.push(format!("CUSTODY_GATE_SKIPPED_OR_UNAVAILABLE:{gate}"));
    }

    if !obs.unresolved_findings.is_empty() {
        blockers.push(format!(
            "CUSTODY_UNRESOLVED_FINDINGS_PRESENT:count={}",
            obs.unresolved_findings.len()
        ));
    }

    let establishes_container_custody = blockers.is_empty();
    let ordinary_host_results_preserved = is_host_only
        && !any_suite_failed
        && obs.native_templates_and_fixtures_scanned
        && !obs.fixture_exemption_or_policy_weakening_present;

    let verdict = if establishes_container_custody {
        ContainerCustodyVerdict::ContainerCustodyProven
    } else if ordinary_host_results_preserved && missing_suites.is_empty() {
        ContainerCustodyVerdict::HostScopedOnlyNotContainerCustody
    } else {
        ContainerCustodyVerdict::CustodyProofFailedOrIncomplete
    };

    ContainerCustodyReport {
        schema_version: CONTAINER_CUSTODY_PROOF_SCHEMA_VERSION.to_string(),
        verdict,
        establishes_container_custody,
        ordinary_host_results_preserved,
        missing_suites,
        retained_unresolved_findings: obs.unresolved_findings.clone(),
        blockers,
    }
}
