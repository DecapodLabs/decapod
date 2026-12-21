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

/// Schema version for `#2611` recovery checkpoint container coverage reports.
pub const RECOVERY_CHECKPOINT_CONTAINER_COVERAGE_SCHEMA_VERSION: &str =
    "decapod.recovery-checkpoint-container-coverage.v1";

/// Observed mount entry on a container evaluated during a recovery checkpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerMountObservation {
    /// Mount type reported by the container runtime (e.g. `"bind"`, `"volume"`, `"tmpfs"`).
    pub mount_type: String,
    /// Host/source path for bind mounts or volume identifier.
    pub source: String,
    /// Container destination path.
    pub destination: String,
    /// Whether the mount is read-only.
    #[serde(default)]
    pub read_only: bool,
}

/// Runtime state and mounts observed for one container during recovery checkpointing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservedContainerState {
    pub name: String,
    pub container_id: String,
    pub running: bool,
    #[serde(default)]
    pub mounts: Vec<ContainerMountObservation>,
}

/// Fail-closed policy for recovery checkpoint container mount and allowlist validation (#2611).
///
/// An allowlist defines which containers are *permitted* to run and have their mounts
/// validated — not that every optional allowlisted container must be running simultaneously.
/// Containers that must be present for a recovery checkpoint are listed explicitly in
/// `required_containers`. Unallowlisted running containers, confined-mount violations,
/// missing required containers, and zero running allowlisted containers all fail closed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryCheckpointContainerPolicy {
    /// Containers permitted to run and participate in mount validation.
    pub allowlisted_containers: BTreeSet<String>,
    /// Subset of `allowlisted_containers` that MUST be running for the checkpoint to pass.
    #[serde(default)]
    pub required_containers: BTreeSet<String>,
    /// Canonical host root directories permitted as bind-mount sources.
    pub allowed_bind_mount_roots: Vec<String>,
    /// Require every running allowlisted container to have at least one valid bind mount.
    #[serde(default = "default_true")]
    pub require_at_least_one_bind_mount: bool,
    /// Fail closed when zero allowlisted containers are running (cannot prove mount confinement).
    #[serde(default = "default_true")]
    pub fail_closed_on_zero_running: bool,
}

fn default_true() -> bool {
    true
}

impl RecoveryCheckpointContainerPolicy {
    pub fn for_allowlist<I, S>(allowlist: I, allowed_bind_mount_roots: Vec<String>) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            allowlisted_containers: allowlist.into_iter().map(Into::into).collect(),
            required_containers: BTreeSet::new(),
            allowed_bind_mount_roots,
            require_at_least_one_bind_mount: true,
            fail_closed_on_zero_running: true,
        }
    }

    pub fn with_required_containers<I, S>(mut self, required: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.required_containers = required.into_iter().map(Into::into).collect();
        self
    }
}

/// Specific mount confinement violation found on a running container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerMountViolation {
    pub container_name: String,
    pub reason_code: String,
    pub detail: String,
}

/// Verdict emitted by [`evaluate_recovery_checkpoint_container_coverage`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryCheckpointContainerCoverageVerdict {
    /// Every allowlisted container is running with verified mounts and zero violations.
    FullCoverageVerified,
    /// At least one allowlisted container is running with verified mounts, all required
    /// containers are present, zero unallowlisted containers or mount violations exist,
    /// and absent optional allowlisted containers are reported transparently.
    PartialAllowlistCoverageVerified,
    /// Fail-closed refusal due to missing required containers, unallowlisted running
    /// containers, mount confinement violations, or zero verified running containers.
    FailedClosed,
}

/// Machine-readable report emitted by [`evaluate_recovery_checkpoint_container_coverage`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryCheckpointContainerCoverageReport {
    pub schema_version: String,
    pub verdict: RecoveryCheckpointContainerCoverageVerdict,
    pub checkpoint_admitted: bool,
    pub verified_running_containers: Vec<String>,
    pub absent_optional_allowlisted_containers: Vec<String>,
    pub missing_required_containers: Vec<String>,
    pub unallowlisted_running_containers: Vec<String>,
    pub mount_violations: Vec<ContainerMountViolation>,
    pub blockers: Vec<String>,
    pub diagnostic_summary: String,
}

fn normalize_absolute_posix_path(raw: &str) -> Option<std::path::PathBuf> {
    use std::path::{Component, Path, PathBuf};

    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.starts_with('/') {
        return None;
    }
    let mut normalized = PathBuf::new();
    for component in Path::new(trimmed).components() {
        match component {
            Component::RootDir => normalized.push("/"),
            Component::Normal(seg) => normalized.push(seg),
            Component::CurDir => {}
            // Fail closed on parent traversal (`..`) or Windows prefix components.
            Component::ParentDir | Component::Prefix(_) => return None,
        }
    }
    if normalized.as_os_str().is_empty() {
        None
    } else {
        Some(normalized)
    }
}

/// Validate container mounts and allowlist coverage for a recovery checkpoint (#2611).
///
/// Preserves all fail-closed container security boundaries while fixing the false failure
/// where absent optional containers in the allowlist (e.g., stopped homelab services when
/// only the active recovery container is running) caused `"Expected containers not found"`.
pub fn evaluate_recovery_checkpoint_container_coverage(
    policy: &RecoveryCheckpointContainerPolicy,
    observed: &[ObservedContainerState],
) -> RecoveryCheckpointContainerCoverageReport {
    let mut blockers = Vec::new();
    let mut mount_violations = Vec::new();
    let mut unallowlisted_running_containers = Vec::new();
    let mut verified_running_set = BTreeSet::new();
    let mut running_allowlisted_set = BTreeSet::new();

    let allowlisted: BTreeSet<String> = policy
        .allowlisted_containers
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if allowlisted.is_empty() {
        blockers.push("CONTAINER_ALLOWLIST_EMPTY".to_string());
    }

    let required: BTreeSet<String> = policy
        .required_containers
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    for req in &required {
        if !allowlisted.contains(req) {
            blockers.push(format!("REQUIRED_CONTAINER_NOT_IN_ALLOWLIST:{req}"));
        }
    }

    let mut normalized_roots = Vec::new();
    for root in &policy.allowed_bind_mount_roots {
        match normalize_absolute_posix_path(root) {
            Some(path) => normalized_roots.push(path),
            None => blockers.push(format!("ALLOWED_MOUNT_ROOT_INVALID:{root}")),
        }
    }
    if normalized_roots.is_empty() {
        blockers.push("ALLOWED_MOUNT_ROOTS_EMPTY".to_string());
    }

    for container in observed {
        let name = container.name.trim().to_string();
        if !container.running {
            continue;
        }
        if name.is_empty() {
            unallowlisted_running_containers.push("<unnamed>".to_string());
            blockers.push("UNALLOWLISTED_CONTAINER_RUNNING:<unnamed>".to_string());
            continue;
        }
        if !allowlisted.contains(&name) {
            unallowlisted_running_containers.push(name.clone());
            blockers.push(format!("UNALLOWLISTED_CONTAINER_RUNNING:{name}"));
            continue;
        }

        running_allowlisted_set.insert(name.clone());

        let mut container_has_violation = false;
        let mut valid_bind_count = 0usize;

        if container.container_id.trim().is_empty() {
            container_has_violation = true;
            mount_violations.push(ContainerMountViolation {
                container_name: name.clone(),
                reason_code: "CONTAINER_IDENTITY_MISSING".to_string(),
                detail: format!("running allowlisted container '{name}' is missing container_id"),
            });
            blockers.push(format!("CONTAINER_IDENTITY_MISSING:{name}"));
        }

        for mount in &container.mounts {
            let mtype = mount.mount_type.trim().to_ascii_lowercase();
            match mtype.as_str() {
                "bind" => {
                    let Some(norm_src) = normalize_absolute_posix_path(&mount.source) else {
                        container_has_violation = true;
                        mount_violations.push(ContainerMountViolation {
                            container_name: name.clone(),
                            reason_code: "CONTAINER_MOUNT_SOURCE_INVALID".to_string(),
                            detail: format!(
                                "bind mount source '{}' is relative, empty, or contains parent traversal",
                                mount.source
                            ),
                        });
                        blockers.push(format!("CONTAINER_MOUNT_UNCONFINED:{name}"));
                        continue;
                    };
                    if normalize_absolute_posix_path(&mount.destination).is_none() {
                        container_has_violation = true;
                        mount_violations.push(ContainerMountViolation {
                            container_name: name.clone(),
                            reason_code: "CONTAINER_MOUNT_DESTINATION_INVALID".to_string(),
                            detail: format!(
                                "bind mount destination '{}' is invalid",
                                mount.destination
                            ),
                        });
                        blockers.push(format!("CONTAINER_MOUNT_UNCONFINED:{name}"));
                        continue;
                    }
                    let confined = normalized_roots
                        .iter()
                        .any(|root| norm_src.starts_with(root));
                    if confined {
                        valid_bind_count += 1;
                    } else {
                        container_has_violation = true;
                        mount_violations.push(ContainerMountViolation {
                            container_name: name.clone(),
                            reason_code: "CONTAINER_MOUNT_OUTSIDE_ALLOWED_ROOT".to_string(),
                            detail: format!(
                                "bind mount source '{}' is outside allowed bind mount roots",
                                mount.source
                            ),
                        });
                        blockers.push(format!("CONTAINER_MOUNT_UNCONFINED:{name}"));
                    }
                }
                "volume" | "tmpfs" => {
                    if normalize_absolute_posix_path(&mount.destination).is_none() {
                        container_has_violation = true;
                        mount_violations.push(ContainerMountViolation {
                            container_name: name.clone(),
                            reason_code: "CONTAINER_MOUNT_DESTINATION_INVALID".to_string(),
                            detail: format!(
                                "{mtype} mount destination '{}' is invalid",
                                mount.destination
                            ),
                        });
                        blockers.push(format!("CONTAINER_MOUNT_UNCONFINED:{name}"));
                    }
                }
                _ => {
                    container_has_violation = true;
                    mount_violations.push(ContainerMountViolation {
                        container_name: name.clone(),
                        reason_code: "CONTAINER_MOUNT_TYPE_UNSUPPORTED".to_string(),
                        detail: format!("unsupported mount type '{}'", mount.mount_type),
                    });
                    blockers.push(format!("CONTAINER_MOUNT_UNCONFINED:{name}"));
                }
            }
        }

        if policy.require_at_least_one_bind_mount && valid_bind_count == 0 {
            container_has_violation = true;
            mount_violations.push(ContainerMountViolation {
                container_name: name.clone(),
                reason_code: "CONTAINER_REQUIRED_BIND_MOUNT_MISSING".to_string(),
                detail: format!(
                    "running allowlisted container '{name}' has no verified confined bind mounts"
                ),
            });
            blockers.push(format!("CONTAINER_MOUNT_MISSING:{name}"));
        }

        if !container_has_violation {
            verified_running_set.insert(name);
        }
    }

    let missing_required_containers: Vec<String> = required
        .iter()
        .filter(|req| !running_allowlisted_set.contains(*req))
        .cloned()
        .collect();
    if !missing_required_containers.is_empty() {
        blockers.push(format!(
            "REQUIRED_CONTAINERS_NOT_FOUND:{}",
            missing_required_containers.join(",")
        ));
    }

    let absent_optional_allowlisted_containers: Vec<String> = allowlisted
        .iter()
        .filter(|name| !running_allowlisted_set.contains(*name) && !required.contains(*name))
        .cloned()
        .collect();

    if policy.fail_closed_on_zero_running && verified_running_set.is_empty() {
        blockers.push("NO_RUNNING_ALLOWLISTED_CONTAINERS".to_string());
    }

    unallowlisted_running_containers.sort();
    unallowlisted_running_containers.dedup();
    blockers.sort();
    blockers.dedup();

    let verified_running_containers: Vec<String> = verified_running_set.into_iter().collect();
    let checkpoint_admitted = blockers.is_empty();
    let verdict = if !checkpoint_admitted {
        RecoveryCheckpointContainerCoverageVerdict::FailedClosed
    } else if absent_optional_allowlisted_containers.is_empty() {
        RecoveryCheckpointContainerCoverageVerdict::FullCoverageVerified
    } else {
        RecoveryCheckpointContainerCoverageVerdict::PartialAllowlistCoverageVerified
    };

    let diagnostic_summary = match verdict {
        RecoveryCheckpointContainerCoverageVerdict::FullCoverageVerified => format!(
            "All {} allowlisted container(s) running and mount-verified.",
            verified_running_containers.len()
        ),
        RecoveryCheckpointContainerCoverageVerdict::PartialAllowlistCoverageVerified => format!(
            "Verified {} running allowlisted container(s); {} optional allowlisted container(s) not currently running ({}).",
            verified_running_containers.len(),
            absent_optional_allowlisted_containers.len(),
            absent_optional_allowlisted_containers.join(", ")
        ),
        RecoveryCheckpointContainerCoverageVerdict::FailedClosed => format!(
            "Recovery checkpoint container validation failed closed: {}.",
            blockers.join("; ")
        ),
    };

    RecoveryCheckpointContainerCoverageReport {
        schema_version: RECOVERY_CHECKPOINT_CONTAINER_COVERAGE_SCHEMA_VERSION.to_string(),
        verdict,
        checkpoint_admitted,
        verified_running_containers,
        absent_optional_allowlisted_containers,
        missing_required_containers,
        unallowlisted_running_containers,
        mount_violations,
        blockers,
        diagnostic_summary,
    }
}
