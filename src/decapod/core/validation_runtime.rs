//! Executable, source-owned orchestration for the public readiness boundary.
//!
//! There is no receipt import, shell/YAML interpreter, push/PR path or automatic
//! authorization here. `Host` is a trusted compiled integration, not a user
//! plugin or JSON transport. It must use authenticated provider observations and
//! measured execution bytes, and preserve the existing external-action gate.
use super::bounded_process::{BoundedCommand, Cancellation, ProcessLimits, Termination};
use super::derived_release_profile::{self, ReleaseProfile};
use super::native_proof::{self, IdentityInputs, Invocation, SuiteLimits};
use super::readiness_evidence::{
    self as evidence, ApplicabilityFacts, CheckKey, SuiteEvidence, Verdict,
};
use super::readiness_profile::{
    self as profile, ExecutionBinding, ExecutionPolicy, InvocationRole, ProfileDeclaration,
    ProjectPrerequisites, PublicationState, RequiredCatalog, SourceInventory, TargetObservation,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

pub const READINESS_SCOPE: &str = "source_pr_readiness";

/// Diagnostic gate overrides are not an accepted full verification contract.
/// Partial prerequisite/CI-local callers retain their existing explicit scope.
pub(crate) fn require_full_readiness_environment() -> io::Result<()> {
    let mut active = Vec::new();
    for name in [
        "DECAPOD_VALIDATE_SKIP_GIT_GATES",
        "DECAPOD_VALIDATE_SKIP_TOOLING_GATES",
    ] {
        if std::env::var_os(name).is_some() {
            active.push(name);
        }
    }
    if super::validate::skip_fingerprint_gates() {
        active.push("DECAPOD_VALIDATE_SKIP_FINGERPRINT_GATES");
    }
    if !active.is_empty() {
        return Err(invalid(format!(
            "READINESS_GATE_OVERRIDE_UNSUPPORTED: {} disables accepted checks; remove these overrides and revalidate. Partial project-prerequisite and CI-local diagnostics cannot grant publication readiness.",
            active.join(", ")
        )));
    }
    Ok(())
}

const CONFIG: &str = ".decapod/config.toml";
const GOVERNANCE: &str = ".decapod/governance.json";
use super::readiness_profile::source;

#[derive(Debug, Clone, Deserialize, Default, PartialEq, Eq)]
pub struct ProofConfiguration {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_path: Option<super::trajectory::path::Policy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_work: Option<super::intent_reconcile::selected::SelectedWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ci_attested: Option<CiAttestedPolicy>,
    #[serde(default)]
    pub validation_buildkite_preflights: bool,
    #[serde(default)]
    pub validation_github_actions_preflights: bool,
    pub required_profile: Option<ProfileDeclaration>,
    #[serde(default)]
    pub commands: Vec<super::proof::ProofDef>,
    #[serde(default)]
    pub repository_contract: Option<super::repository_profile::RepositoryContract>,
    #[serde(default)]
    pub rust_workers: Option<rust_worker::Configuration>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carrier: Option<super::proof_carrier::ProofCarrierConfig>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub advisory_ci_jobs: Vec<String>,
}
impl ProofConfiguration {
    pub(crate) fn uses_remote_preflight(&self) -> bool {
        self.validation_buildkite_preflights || self.validation_github_actions_preflights
    }

    fn verify_source_ci_authority(&self, accepted: &Self) -> io::Result<()> {
        if self.advisory_ci_jobs != accepted.advisory_ci_jobs {
            return Err(invalid(
                "ADVISORY_CI_JOBS_NOT_ACCEPTED: candidate cannot modify accepted [proof].advisory_ci_jobs policy",
            ));
        }
        if self.validation_github_actions_preflights
            != accepted.validation_github_actions_preflights
        {
            return Err(invalid(
                "GITHUB_SOURCE_CI_POLICY_NOT_ACCEPTED: GitHub Actions preflight must be independently selected on the accepted target",
            ));
        }
        if accepted
            .required_profile
            .as_ref()
            .is_some_and(|policy| policy.id == profile::REQUIRED_PROFILE)
            && self.validation_buildkite_preflights != accepted.validation_buildkite_preflights
        {
            return Err(invalid(
                "SOURCE_CI_PROVIDER_NOT_ACCEPTED: preserve the accepted strict source-CI carrier",
            ));
        }
        if self.validation_github_actions_preflights
            && (self.validation_buildkite_preflights
                || accepted.validation_buildkite_preflights
                || self.ci_attested.is_some()
                || accepted.ci_attested.is_some()
                || [self, accepted].iter().any(|policy| {
                    policy
                        .required_profile
                        .as_ref()
                        .is_none_or(|p| p.id != profile::REQUIRED_PROFILE)
                }))
        {
            return Err(invalid(
                "GITHUB_SOURCE_CI_POLICY_UNSUPPORTED: GitHub Actions preflight requires the strict source-CI profile and cannot be combined with Buildkite",
            ));
        }
        Ok(())
    }
}

pub use snapshot::ci_attested::Policy as CiAttestedPolicy;
/// Parse only the canonical tracked project field. No environment fallback,
/// receipt-selected profile or auto-reconciliation is permitted.
pub fn proof_configuration(bytes: &[u8]) -> io::Result<ProofConfiguration> {
    let config: toml::Value = toml::from_str(std::str::from_utf8(bytes).map_err(io::Error::other)?)
        .map_err(io::Error::other)?;
    match config.get("proof") {
        None => Ok(ProofConfiguration::default()),
        Some(value) => value.clone().try_into().map_err(io::Error::other),
    }
}

#[derive(Debug, Clone)]
pub struct Options {
    pub root: PathBuf,
    /// Already installed, trusted, canonical Git binary. No PATH discovery.
    pub git: PathBuf,
    /// Canonical identity supplied by the existing project/remote resolver.
    pub repository: String,
    pub base_branch: String,
    pub accepted_base_ref: String,
    /// Must be outside the checkout AND its actual Git metadata directories.
    pub evidence_parent: PathBuf,
    pub timeout: Duration,
    pub max_input_bytes: u64,
    pub max_files: usize,
    pub max_output_bytes: usize,
    /// Optional deployment target slice to scope `repo.pr-readiness.v1` proof.
    pub target: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Blocker {
    pub code: String,
    pub detail: String,
    pub check: Option<CheckKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_gate: Option<String>,
}
impl Blocker {
    pub fn new(code: &str, detail: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            detail: detail.into(),
            check: None,
            failure_gate: None,
        }
    }
    pub fn missing(key: CheckKey, detail: impl Into<String>) -> Self {
        Self {
            code: "MISSING_REQUIRED_PROOF_ADAPTER".into(),
            detail: detail.into(),
            check: Some(key),
            failure_gate: None,
        }
    }

    pub(crate) fn at_gate(mut self, gate: ReadinessGate) -> Self {
        self.failure_gate = Some(gate.code().into());
        self
    }
}

/// Format readiness blockers for human-readable CLI text output (#2582).
///
/// Deduplicates repeated identical `(code, detail)` entries (for example 39
/// per-obligation `REQUIRED_PROOF_NOT_AUTHENTICATED` blockers) into a single
/// summarized line with a count and sample check identifiers while preserving
/// first-seen order and leaving `--format json` untouched for machine consumers.
pub fn format_blockers_text(blockers: &[Blocker]) -> Vec<String> {
    const MAX_SAMPLE_CHECKS: usize = 3;
    struct Group<'a> {
        code: &'a str,
        detail: &'a str,
        count: usize,
        checks: Vec<String>,
    }

    let mut groups: Vec<Group<'_>> = Vec::new();
    for blocker in blockers {
        let check_label = blocker.check.as_ref().map(|check| {
            if check.workflow.is_empty() {
                check.job.clone()
            } else {
                format!("{}/{}", check.workflow, check.job)
            }
        });
        if let Some(existing) = groups
            .iter_mut()
            .find(|group| group.code == blocker.code && group.detail == blocker.detail)
        {
            existing.count += 1;
            if let Some(label) = check_label {
                existing.checks.push(label);
            }
        } else {
            let mut checks = Vec::new();
            if let Some(label) = check_label {
                checks.push(label);
            }
            groups.push(Group {
                code: &blocker.code,
                detail: &blocker.detail,
                count: 1,
                checks,
            });
        }
    }

    groups
        .into_iter()
        .map(|group| {
            if group.count <= 1 {
                format!("{}: {}", group.code, group.detail)
            } else if group.checks.is_empty() {
                format!("{} (x{}): {}", group.code, group.count, group.detail)
            } else {
                let sample = if group.checks.len() <= MAX_SAMPLE_CHECKS {
                    group.checks.join(", ")
                } else {
                    format!(
                        "{}, +{} more",
                        group.checks[..MAX_SAMPLE_CHECKS].join(", "),
                        group.checks.len() - MAX_SAMPLE_CHECKS,
                    )
                };
                format!(
                    "{} (x{} checks; e.g. {}): {}",
                    group.code, group.count, sample, group.detail
                )
            }
        })
        .collect()
}
/// Coarse failure boundaries emitted alongside opaque readiness errors.
/// These identify the failed prerequisite without exposing its diagnostic text.
#[derive(Clone, Copy)]
pub(crate) enum ReadinessGate {
    Invocation,
    ProjectConfiguration,
    PublicationPrerequisites,
    RepositoryIdentity,
    TaskHistory,
    ProjectPrerequisites,
    SourceIdentity,
    AcceptedTarget,
    PublicationPrivacy,
    AdapterSelection,
    ProofPlanning,
    EvidenceStorage,
    ProofExecution,
    ProofRecheck,
    ReadinessAssessment,
    Finalization,
}

impl ReadinessGate {
    pub(crate) const fn code(self) -> &'static str {
        match self {
            Self::Invocation => "READINESS_GATE_INVOCATION",
            Self::ProjectConfiguration => "READINESS_GATE_PROJECT_CONFIGURATION",
            Self::PublicationPrerequisites => "READINESS_GATE_PUBLICATION_PREREQUISITES",
            Self::RepositoryIdentity => "READINESS_GATE_REPOSITORY_IDENTITY",
            Self::TaskHistory => "READINESS_GATE_TASK_HISTORY",
            Self::ProjectPrerequisites => "READINESS_GATE_PROJECT_PREREQUISITES",
            Self::SourceIdentity => "READINESS_GATE_SOURCE_IDENTITY",
            Self::AcceptedTarget => "READINESS_GATE_ACCEPTED_TARGET",
            Self::PublicationPrivacy => "READINESS_GATE_PUBLICATION_PRIVACY",
            Self::AdapterSelection => "READINESS_GATE_ADAPTER_SELECTION",
            Self::ProofPlanning => "READINESS_GATE_PROOF_PLANNING",
            Self::EvidenceStorage => "READINESS_GATE_EVIDENCE_STORAGE",
            Self::ProofExecution => "READINESS_GATE_PROOF_EXECUTION",
            Self::ProofRecheck => "READINESS_GATE_PROOF_RECHECK",
            Self::ReadinessAssessment => "READINESS_GATE_READINESS_ASSESSMENT",
            Self::Finalization => "READINESS_GATE_FINALIZATION",
        }
    }
}

/// Agent-facing phase guidance; it never changes execution authority or proof.
/// The configured project tools stay inside the selected validation route.
#[derive(Debug, Serialize)]
pub struct ValidationGuidance {
    pub phase: &'static str,
    pub owner: &'static str,
    pub entry_command: &'static str,
    pub execution: &'static str,
    pub next_action: &'static str,
    pub instruction: &'static str,
    pub human_input_when: &'static str,
}
impl ValidationGuidance {
    pub fn for_outcome(ready: bool) -> Self {
        Self {
            phase: "validation",
            owner: "agent",
            entry_command: "decapod validate",
            execution: "Validation owns the configured build prerequisites, verification and tests through the selected provider and binds proof to the produced artifacts. Start once the source and required checkpoint are ready; no separate manual build is a prerequisite. Do not ask again before an already-authorized configured validation push or a supported, safely replayable retry to the same repository and workspace branch. Recheck the exact source and accepted target; stop on explicit cancellation, access or authorization denial, or a change that requires new authority.",
            next_action: if ready {
                "review_delivery_readiness"
            } else {
                "repair_and_revalidate"
            },
            instruction: if ready {
                "Review the exact candidate evidence against human intent and delivery constraints. Success establishes only the reported readiness scope; delivery actions remain subject to existing authorization and review requirements. Once PR creation completes, flush ONLY this todo's /tmp build and scratch directories (such as /tmp/decapod_validate/<task-id> and any todo-scoped CARGO_TARGET_DIR under /tmp); never perform wildcard or root-level deletion of /tmp or delete another concurrent agent's /tmp path, shared `/tmp/decapod` controller state, or active sibling directories."
            } else {
                "Agent: inspect the blockers and evidence, configure or repair the project's actual build, test and CI contract within the governed scope, checkpoint the repaired source, then rerun decapod validate. Preserve required checks and artifact custody; unsupported adapters remain blockers."
            },
            human_input_when: "Stop for unresolved intent, a decision gate, missing authorization or unavailable access; request the specific human input without delegating ordinary configuration, build orchestration or repair to the human.",
        }
    }

    pub fn for_readiness_outcome(
        proof_ready: bool,
        mode: super::readiness_assessment::Mode,
        decision: super::readiness_assessment::Decision,
    ) -> Self {
        use super::readiness_assessment::{Decision, Mode};
        if !proof_ready {
            return Self::for_outcome(false);
        }
        if mode == Mode::Advisory || (mode == Mode::Disabled && decision == Decision::Disabled) {
            return Self::for_outcome(true);
        }
        let (next_action, instruction) = match (mode, decision) {
            (Mode::Required, Decision::Accept) => (
                "create_authorized_pr",
                "Required validation passed and Laya accepted post-validation readiness. Agent: create the PR on this validated workspace branch when already authorized, after confirming the candidate and accepted target are still current. Include the validation and Laya evidence. Once PR creation completes, flush ONLY this todo's /tmp build and scratch directories (such as /tmp/decapod_validate/<task-id> and any todo-scoped CARGO_TARGET_DIR under /tmp); never perform wildcard or root-level deletion of /tmp or delete another concurrent agent's /tmp path, shared `/tmp/decapod` controller state, or active sibling directories. This result does not authorize merge or release; preserve human review and existing delivery authority.",
            ),
            (Mode::Required, Decision::Reject) => (
                "address_readiness_gaps_and_revalidate",
                "Required validation passed, but Laya did not find the validated change ready. Agent: review the declared intent, remaining requirements and bound evidence, complete any unmet work, checkpoint the correction and rerun decapod validate. The boolean verdict does not identify a specific defect by itself; do not invent a model explanation or retry unchanged inputs to seek acceptance. Do not create the PR.",
            ),
            _ => (
                "resolve_readiness_abstention_and_revalidate",
                "Required validation passed, but Laya supplied no usable readiness approval. Agent: inspect the Laya receipt reason and backend attempts, resolve missing, stale, contradictory or unsupported evidence and any reported installation/runtime error, then rerun decapod validate. Abstention is not approval or a diagnosed code defect. Do not create the PR, weaken required proof or retry unchanged inputs to seek acceptance.",
            ),
        };
        Self {
            phase: "post_validation_readiness",
            next_action,
            instruction,
            ..Self::for_outcome(false)
        }
    }

    fn for_github_snapshot_resume() -> Self {
        Self {
            next_action: "resume_snapshot",
            instruction: "GitHub Actions validation reached its deadline with a private snapshot handoff. Confirm the exact source and accepted target, then run decapod validate --snapshot-resume <evidence directory>/snapshot-handoff.json. If you have the raw GitHub artifact archives for this candidate, supply --provider-artifacts <directory>. The resumed validation independently verifies required provider evidence before reporting readiness.",
            ..Self::for_outcome(false)
        }
    }

    fn for_hosted_runner_capacity_exhausted() -> Self {
        Self {
            next_action: "retry_after_hosted_runner_capacity_recovery",
            instruction: "GitHub-hosted runner capacity cancelled required job(s) before runner acquisition (runner_id=0, 0 executed steps) across all bounded automatic retry attempts. Preserve all required platform checks and exact candidate/base bindings; inspect github-runner-capacity-retries.json in the evidence directory and rerun decapod validate once hosted runner capacity recovers.",
            human_input_when: "Escalate only if sustained hosted-runner capacity outages require an independently approved runner configuration or scheduling decision; never skip or weaken required platform checks.",
            ..Self::for_outcome(false)
        }
    }

    fn for_controller_contract_unsupported() -> Self {
        Self {
            next_action: "obtain_supported_controller",
            instruction: "The controller cannot admit this carrier, protocol or accepted executor. Supported remote candidate helper changes are built and tested by the independently verified accepted executor within plain decapod validate. For this unsupported contract, rerunning the same controller, repinning configuration or running a manual build cannot resolve the blocker. Use an independently supported controller for this exact contract; preserve the blocker if none is available. No automatic controller replacement is performed.",
            human_input_when: "Request the specific access, authorization or controller-support decision needed if no independently supported controller is available; do not weaken the contract or substitute manual-build evidence.",
            ..Self::for_outcome(false)
        }
    }

    pub fn for_human_authorization_required() -> Self {
        Self {
            owner: "agent",
            next_action: "resolve_external_authority_boundary",
            instruction: "An externally enforced access, repository, controller, or protected-path authority boundary blocked this operation. Report the exact blocker and required external access or decision without weakening invariants or bypassing controls.",
            human_input_when: "Stop only when an externally enforced access/permission boundary, protected-path rule, or irreducible intent conflict requires external input.",
            ..Self::for_outcome(false)
        }
    }

    pub fn for_repository_contract_repair() -> Self {
        Self {
            owner: "agent",
            next_action: "repair_repository_contract_and_revalidate",
            instruction: "Repository contract transition or dual-root base verifier failed. Agent: reconcile reviewed_sources_digest / reviewed_commands_digest, restore any weakened or removed accepted commands, executions, coverage, targets, or immutable boundaries, or repair candidate code failing the accepted-base verifier, checkpoint, and rerun `decapod validate`.",
            human_input_when: "Resolve contract regressions and verifier failures autonomously; stop only for an externally imposed access denial or irreducible requirement conflict.",
            ..Self::for_outcome(false)
        }
    }
}

#[derive(Debug, Serialize)]
pub struct ValidationReport {
    pub observed_path: super::trajectory::path::Judgment,
    pub ready: bool,
    pub proof_ready: bool,
    pub laya_readiness: Option<super::laya_readiness::Receipt>,
    pub scope: &'static str,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resolved_targets: Vec<String>,
    pub agent_guidance: ValidationGuidance,
    /// Governs execution intent; mocked dispositions claim no successful run.
    pub stage_dispositions: Vec<profile::StageDisposition>,
    pub blockers: Vec<Blocker>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub detector_evidence: Vec<super::detector_qualification::DetectorEvidenceRecord>,
    pub evidence_path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carrier: Option<super::proof_carrier::CarrierReadinessSummary>,
    /// Owned completion from this invocation; excluded from the stable public
    /// report. A path on disk alone can never mint durable validation history.
    #[serde(skip)]
    pub(crate) completed_evidence: Option<super::validation_history::CompletedReadinessEvidence>,
}
impl ValidationReport {
    /// Local Git proof and target-scoped proof never authorize full-repo PR publication.
    pub fn publication_ready(&self) -> bool {
        self.ready
            && self.target.is_none()
            && !matches!(
                self.scope,
                super::repository_profile::LOCAL_GIT_READINESS_SCOPE
                    | super::repository_profile::TARGET_READINESS_SCOPE
                    | super::repository_profile::LOCAL_GIT_TARGET_READINESS_SCOPE
            )
    }

    pub fn exit_code(&self) -> i32 {
        if self.ready { 0 } else { 1 }
    }

    /// Apply bounded counterexample evaluations to this validation report without
    /// replacing or removing the current proof plan or original stage dispositions.
    ///
    /// Diagnostic findings remain informational unless requiredness is established by
    /// current accepted project policy (`blocks_readiness == true`).
    pub fn apply_counterexample_evaluations(
        &mut self,
        evaluations: &[super::counterexample::CounterexampleEvaluation],
    ) -> super::counterexample::CounterexampleReportOutcome {
        let mut blocked = false;
        let mut findings = Vec::new();
        for eval in evaluations
            .iter()
            .take(super::counterexample::MAX_FINDINGS_OUTPUT)
        {
            findings.push(eval.finding.clone());
            let new_blockers = super::counterexample::evaluation_to_blockers(eval);
            if !new_blockers.is_empty() {
                blocked = true;
                self.blockers.extend(new_blockers);
            }
        }
        if blocked {
            self.ready = false;
            self.proof_ready = false;
            self.agent_guidance = ValidationGuidance::for_outcome(false);
        }
        super::counterexample::CounterexampleReportOutcome {
            readiness_blocked: blocked,
            preserved_proof_plan_len: self.stage_dispositions.len(),
            findings,
            sarif: super::counterexample::to_sarif_log(evaluations, env!("CARGO_PKG_VERSION")),
        }
    }
    /// Apply candidate-bound required-detector qualification and observed-coverage
    /// evidence to this validation report (`#2147`).
    ///
    /// A required detector that failed positive/clean control qualification,
    /// inspected zero units unexpectedly, skipped material scope, was interrupted,
    /// detected violations, or became stale against `current_binding` blocks
    /// readiness and publication (`ready = false`, `proof_ready = false`).
    pub fn apply_detector_evidence(
        &mut self,
        records: &[super::detector_qualification::DetectorEvidenceRecord],
        current_binding: Option<&super::detector_qualification::CandidateBinding>,
    ) -> bool {
        let mut blocked = false;
        for record in records {
            if !self.detector_evidence.contains(record) {
                self.detector_evidence.push(record.clone());
            }
            if !record.required {
                continue;
            }
            if record.evidence_class
                != super::detector_qualification::EvidenceClass::DeterministicDetector
            {
                blocked = true;
                self.blockers.push(Blocker::new(
                    "DETECTOR_EVIDENCE_NOT_DETERMINISTIC",
                    format!(
                        "required detector '{}' supplied non-deterministic evidence class",
                        record.detector_id
                    ),
                ));
                continue;
            }
            if let Some(expected) = current_binding
                && let Err(stale) = record.verify_applicability(
                    expected,
                    &record.detector_version,
                    &record.ruleset_digest,
                )
                && matches!(
                    stale,
                    super::detector_qualification::DetectorStalenessReason::CandidateChanged { .. }
                        | super::detector_qualification::DetectorStalenessReason::DetectorVersionChanged { .. }
                        | super::detector_qualification::DetectorStalenessReason::RulesetChanged { .. }
                )
            {
                blocked = true;
                self.blockers.push(Blocker::new(
                    "DETECTOR_STALE_EVIDENCE",
                    format!(
                        "required detector '{}' evidence is stale for current candidate: {stale:?}",
                        record.detector_id
                    ),
                ));
            }
            if !record.permits_clean_readiness {
                blocked = true;
                self.blockers.extend(record.to_blockers());
            }
        }
        if blocked {
            self.ready = false;
            self.proof_ready = false;
            self.agent_guidance = ValidationGuidance::for_outcome(false);
        }
        blocked
    }
    fn finish(mut self, result: io::Result<()>, failure_gate: ReadinessGate) -> Self {
        if let Err(error) = result {
            // A late evidence write/sync failure must revoke an earlier verdict
            // and its delivery instructions, even after proof and Laya passed.
            self.ready = false;
            self.agent_guidance = ValidationGuidance::for_outcome(false);
            let unsupported_controller = matches!(
                error
                    .get_ref()
                    .and_then(|cause| cause.downcast_ref::<profile::PlanningFailure>()),
                Some(profile::PlanningFailure::ControllerContractUnsupported(_))
            );
            let incompatible_executable = error
                .get_ref()
                .and_then(|cause| {
                    cause.downcast_ref::<native_proof::IncompatibleNativeExecutableError>()
                })
                .is_some();
            let error_text = error.to_string();
            let code: String = if unsupported_controller {
                self.agent_guidance = ValidationGuidance::for_controller_contract_unsupported();
                "CONTROLLER_CONTRACT_UNSUPPORTED".to_string()
            } else if incompatible_executable {
                "INCOMPATIBLE_NATIVE_EXECUTABLE".to_string()
            } else if let Some(admission_code) = extract_admission_blocker_code(&error_text) {
                admission_code
            } else if let Some(reflexive_code) =
                super::reflexive_assurance::ReflexiveBlockerCode::from_error_message(&error_text)
            {
                reflexive_code.to_string()
            } else {
                if error_text.contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED")
                    || error_text.contains("CARRIER_POLICY_NOT_ACCEPTED")
                    || error_text.contains("ACCEPTED_BASE_VERIFIER_FAILED")
                {
                    self.agent_guidance = ValidationGuidance::for_repository_contract_repair();
                }
                if error_text.contains("BASE_VERIFIER_BROKEN_ON_ACCEPTED_BASE") {
                    "BASE_VERIFIER_BROKEN_ON_ACCEPTED_BASE".to_string()
                } else if error_text.contains("ACCEPTED_BASE_VERIFIER_FAILED") {
                    "ACCEPTED_BASE_VERIFIER_FAILED".to_string()
                } else {
                    "READINESS_BLOCKED".to_string()
                }
            };
            let blocker = Blocker::new(&code, error_text);
            self.blockers.push(if code == "READINESS_BLOCKED" {
                blocker.at_gate(failure_gate)
            } else {
                blocker
            });
        }
        self
    }
}

/// The one invocation deadline is passed through every adapter. The adapter must
/// enforce it for every process, provider read, poll and cleanup operation.
pub struct RuntimeBudget<'a> {
    deadline: Instant,
    cancel: &'a Cancellation,
    max_output_bytes: usize,
    bytes_left: u64,
}
impl<'a> RuntimeBudget<'a> {
    pub fn bounded(
        timeout: Duration,
        cancel: &'a Cancellation,
        max_output_bytes: usize,
        bytes_left: u64,
    ) -> Self {
        Self {
            deadline: Instant::now() + timeout,
            cancel,
            max_output_bytes,
            bytes_left,
        }
    }

    pub fn remaining(&self) -> io::Result<Duration> {
        if self.cancel.is_cancelled() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "validation cancelled",
            ));
        }
        self.deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "validation deadline exceeded"))
    }
    pub fn cancellation(&self) -> &Cancellation {
        self.cancel
    }
    pub fn output_limit(&self) -> usize {
        self.max_output_bytes
    }
    fn read(&mut self, path: &Path) -> io::Result<Vec<u8>> {
        self.remaining()?;
        let metadata = fs::symlink_metadata(path)?;
        if !metadata.is_file()
            || metadata.file_type().is_symlink()
            || metadata.len() > self.bytes_left
        {
            return Err(invalid("input is not a bounded regular file"));
        }
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let file = options.open(path)?;
        if !file.metadata()?.is_file() {
            return Err(invalid("input changed type"));
        }
        let mut bytes = Vec::new();
        file.take(self.bytes_left.saturating_add(1))
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > self.bytes_left {
            return Err(invalid("input byte budget exceeded"));
        }
        self.bytes_left -= bytes.len() as u64;
        self.remaining()?;
        Ok(bytes)
    }
}

/// Sealed specification for Layer B dual-root local verification when one or
/// more files in the accepted command verifier closure changed between
/// `accepted_base_sha` and `candidate_head_sha` (#2294, #1949, #2818).
#[derive(Debug, Clone)]
pub struct DualRootBaseVerification {
    pub accepted_base_sha: String,
    pub accepted_commands: Vec<super::proof::ProofDef>,
    pub accepted_contract: Option<super::repository_profile::RepositoryContract>,
    /// Full set of modified verifier paths detected by Layer B prior to any
    /// owner-authorized contract-transition retirement.
    pub original_base_verifier_paths: BTreeSet<String>,
    /// Remaining paths overlaid from `accepted_base_sha` in Pass 1
    /// (`original_base_verifier_paths \ retired_verifier_paths`).
    pub base_verifier_paths: BTreeSet<String>,
    /// Net-new candidate-only whole-package test files (e.g., `*_test.go`) absent at
    /// `accepted_base_sha` removed from the Pass 1 snapshot so accepted-base tests
    /// compile cleanly against candidate production code (#2871).
    pub exclude_candidate_only_paths: BTreeSet<String>,
    pub overlay_package_json_scripts: bool,
    /// Exact paths excluded from Pass 1 overlay by verified owner-authorized
    /// contract transitions (#2818).
    pub retired_verifier_paths: BTreeSet<String>,
    /// Audited, independently verified owner-authorized contract transitions
    /// applied during this validation run (#2818).
    pub contract_transitions: Vec<super::repository_profile::VerifiedContractTransition>,
    /// Structured rejection notes for any stale/mismatched/invalid persisted
    /// transitions observed during resolution.
    pub rejected_contract_transitions: Vec<String>,
}

/// Independently loaded before execution. Construction remains runtime-owned.
pub struct CurrentProject {
    pub configuration: ProofConfiguration,
    pub sources: SourceInventory,
    /// Accepted R authority, captured independently before remote execution.
    pub executor: Option<profile::AcceptedExecutor>,
    pub facts: ApplicabilityFacts,
    /// Reserved for an explicitly scoped future predictive release run (#1399).
    /// Core PR readiness does not load or execute this optional profile.
    pub release: Option<ReleaseProfile>,
    pub catalog: RequiredCatalog,
    pub target_scope: Option<super::repository_profile::ResolvedTargetScope>,
    pub identity_inputs: IdentityInputs,
    /// Non-empty when Layer B detected modified verifier scripts or invoked
    /// `package.json` scripts and requires Pass 1 accepted-base verifier overlay
    /// execution before Pass 2 pure candidate execution.
    pub dual_root_verification: Option<DualRootBaseVerification>,
}

/// Trusted adapter bindings selected before execution, never from green rows.
/// Native closure files are rehashed by capture_current_identity at both ends.
/// Remote integrations must separately authenticate and measure their actual
/// toolchain/artifacts; copying the expected binding is never an observation.
pub struct ExecutionSelection {
    pub policy: ExecutionPolicy,
    pub bindings: BTreeMap<CheckKey, ExecutionBinding>,
    pub native_invocations: BTreeMap<CheckKey, Invocation>,
}
/// Produced in this invocation by a real runner. Deliberately not Deserialize.
pub struct ExecutedSuite {
    pub observed_path: Option<super::trajectory::path::OwnedObservation>,
    pub evidence: SuiteEvidence,
    pub failure: Option<String>,
}

pub trait Host {
    /// Additional host execution is closed unless the existing host supplies its
    /// external-action authorizer. A JSON recipe cannot mint this capability.
    fn authorize_rust_worker(&mut self, _action: NativeAction<'_>) -> io::Result<()> {
        Err(invalid("RUST_WORKER_ADAPTER_UNAVAILABLE"))
    }
    fn evidence_directory(&self) -> Option<&Path> {
        None
    }
    fn selection_failure_guidance(&self) -> Option<ValidationGuidance> {
        None
    }
    /// Native execution requires the actual partial project checks. Buildkite
    /// returns ProviderRequired and proves those checks within its source graph.
    /// A legacy receipt is never read, returned or treated as readiness here.
    fn project_check(&mut self, budget: &RuntimeBudget<'_>) -> io::Result<ProjectPrerequisites>;
    /// Fresh provider-authenticated accepted branch query. Do not read a cached
    /// tracking ref/receipt; preserve existing external_action authorization.
    fn accepted_target(
        &mut self,
        repository: &str,
        branch: &str,
        budget: &RuntimeBudget<'_>,
    ) -> io::Result<String>;
    /// Discover complete actual capabilities and select finite reviewed adapters.
    /// Report ALL missing obligations; never filter the catalog to available rows.
    fn select(
        &mut self,
        project: &CurrentProject,
        budget: &RuntimeBudget<'_>,
    ) -> Result<ExecutionSelection, Vec<Blocker>>;
    /// Execute/poll the immutable whole plan under the shared deadline. Runtime
    /// must wire only trusted compiled adapters; this is not an evidence importer.
    /// Optional external carrier proof envelope path outside the checkout (#2272).
    fn carrier_proof_path(&self) -> Option<&Path> {
        None
    }

    /// Resolved target remote URL when available to validate carrier compatibility.
    fn target_remote_url(&self) -> Option<&str> {
        None
    }

    /// Optional effective runtime assurance configuration for Darkmatter validation.
    /// Defaults to consulting read-only `enterprise_auth::resolve_effective_config`
    /// with zero writes and zero network egress.
    fn effective_assurance_config(
        &self,
        repo_root: &Path,
    ) -> io::Result<Option<super::enterprise_auth::EffectiveAssuranceConfig>> {
        let query = super::enterprise_auth::EffectiveConfigQuery::default();
        let effective = super::enterprise_auth::resolve_effective_config(repo_root, &query)
            .map_err(|err| invalid(err.to_string()))?;
        Ok(effective.assurance)
    }

    /// Fetch a detached cryptographic admission receipt via hosted control transport
    /// when not already present/current on disk.
    fn fetch_admission_receipt(
        &mut self,
        repo_root: &Path,
        request: &super::cloud_proof::AdmissionReceiptGetRequest,
    ) -> io::Result<Option<super::admission_receipt::AdmissionReceiptEnvelope>> {
        fetch_admission_receipt_via_dactyl(repo_root, request)
    }

    /// Wall-clock UTC epoch seconds used when verifying admission receipt validity windows.
    fn admission_now_epoch(&self) -> u64 {
        super::admission_receipt::current_epoch_secs()
    }

    /// Logs/artifacts go in the fresh external evidence directory. No source writes.
    fn execute(
        &mut self,
        project: &CurrentProject,
        selection: &ExecutionSelection,
        plan: &evidence::ExpectedPlan,
        identity: &evidence::MaterialIdentity,
        evidence_directory: &Path,
        budget: &RuntimeBudget<'_>,
    ) -> io::Result<ExecutedSuite>;
}

fn extract_admission_blocker_code(error_text: &str) -> Option<String> {
    let prefix = error_text.split(':').next()?.trim();
    if prefix.starts_with("ADMISSION_")
        && prefix
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    {
        Some(prefix.to_string())
    } else {
        None
    }
}

fn fetch_admission_receipt_via_dactyl(
    repo_root: &Path,
    request: &super::cloud_proof::AdmissionReceiptGetRequest,
) -> io::Result<Option<super::admission_receipt::AdmissionReceiptEnvelope>> {
    #[cfg(feature = "supabase-cloud")]
    {
        let identity = super::repo_identity::resolve_repository_identity(repo_root)
            .map_err(|err| invalid(format!("ADMISSION_RECEIPT_FETCH_FAILED: {err}")))?;
        let (transport, _routed) =
            super::cloud_proof::DactylProofControlTransport::from_context(repo_root, &identity)
                .map_err(|err| invalid(format!("ADMISSION_RECEIPT_FETCH_FAILED: {err}")))?;
        transport
            .get_admission_receipt(request)
            .map_err(|err| invalid(format!("ADMISSION_RECEIPT_FETCH_FAILED: {err}")))
    }
    #[cfg(not(feature = "supabase-cloud"))]
    {
        let _ = (repo_root, request);
        Err(invalid(
            "ADMISSION_RECEIPT_FETCH_UNAVAILABLE: hosted control transport is disabled and no detached admission receipt was provided",
        ))
    }
}

fn accepted_base_config_bytes(
    options: &Options,
    budget: &RuntimeBudget<'_>,
    accepted_base_sha: &str,
) -> io::Result<Option<Vec<u8>>> {
    let entries = git(
        options,
        budget,
        &["ls-tree", "-z", accepted_base_sha, "--", CONFIG],
    )?;
    if entries.is_empty() {
        return Ok(None);
    }
    let bytes = git(
        options,
        budget,
        &["show", &format!("{accepted_base_sha}:{CONFIG}")],
    )?;
    Ok(Some(bytes))
}

fn config_bytes_select_darkmatter(bytes: &[u8]) -> io::Result<bool> {
    let raw = std::str::from_utf8(bytes).map_err(io::Error::other)?;
    let parsed: toml::Value = toml::from_str(raw).map_err(io::Error::other)?;
    Ok(matches!(
        parsed
            .get("repo")
            .and_then(|repo| repo.get("backend"))
            .and_then(toml::Value::as_str),
        Some("darkmatter" | "cloud")
    ))
}

/// Fail-closed pre-check for darkmatter assurance posture when the accepted base
/// selects `[repo] backend = "darkmatter"`. Preserves local/state/not_configured
/// behavior 100% unchanged.
fn check_darkmatter_assurance_key_state(
    options: &Options,
    host: &dyn Host,
    accepted_base_sha: &str,
    budget: &RuntimeBudget<'_>,
) -> io::Result<()> {
    let Some(accepted_bytes) = accepted_base_config_bytes(options, budget, accepted_base_sha)?
    else {
        return Ok(());
    };
    if !config_bytes_select_darkmatter(&accepted_bytes)? {
        return Ok(());
    }
    let Some(assurance) = host.effective_assurance_config(&options.root)? else {
        return Ok(());
    };
    match assurance.protection_state.as_str() {
        "not_configured" | "protected" => Ok(()),
        "revoked" => Err(invalid(
            "ADMISSION_KEY_REVOKED: assurance signing key is revoked; validation fails closed with no local fallback",
        )),
        "suspended" => Err(invalid(
            "ADMISSION_KEY_SUSPENDED: assurance signing key is suspended; validation fails closed with no local fallback",
        )),
        other => Err(invalid(format!(
            "ADMISSION_TRUST_ROOT_INACTIVE: unsupported assurance protection_state `{other}`"
        ))),
    }
}

/// Enforce detached cryptographic admission receipt verification when the accepted
/// base uses `[repo] backend = "darkmatter"` and effective runtime config reports
/// an active/revoked/suspended assurance posture.
///
/// - `backend = "local"` / `"state"`, missing `assurance`, or `protection_state == "not_configured"`:
///   returns `Ok(None)` with zero network or filesystem side effects.
/// - `protection_state == "revoked"` or `"suspended"`: fails closed immediately with
///   `ADMISSION_KEY_REVOKED` / `ADMISSION_KEY_SUSPENDED` and no silent local fallback.
/// - `protection_state == "protected"`: loads detached receipt (from
///   `DECAPOD_ADMISSION_RECEIPT_PATH` or `.decapod/data/admission-receipts/<commit>.json`),
///   fetches via `Host::fetch_admission_receipt` (`DactylProofControlTransport`) if not
///   already present/current, persists atomically (`0600`) outside the worktree, and
///   verifies cryptographically via `verify_admission_receipt`.
#[allow(clippy::too_many_arguments)]
pub fn verify_darkmatter_admission_for_candidate(
    options: &Options,
    host: &mut dyn Host,
    gov_store_root: &Path,
    candidate_commit: &str,
    accepted_base_commit: &str,
    budget: &RuntimeBudget<'_>,
) -> io::Result<Option<super::admission_receipt::VerifiedAdmissionReceipt>> {
    use super::admission_receipt::{
        ADMISSION_RECEIPT_PATH_ENV, DEFAULT_ADMISSION_CLOCK_SKEW_SECS, ExpectedAdmissionCandidate,
        compute_checkpoints_digest, compute_manifest_digest, compute_policy_digest,
        compute_release_fingerprints_digest, detached_receipt_path, read_detached_receipt,
        verify_admission_receipt, write_detached_receipt,
    };

    let Some(accepted_bytes) = accepted_base_config_bytes(options, budget, accepted_base_commit)?
    else {
        return Ok(None);
    };
    if !config_bytes_select_darkmatter(&accepted_bytes)? {
        return Ok(None);
    }

    let Some(assurance) = host.effective_assurance_config(&options.root)? else {
        return Ok(None);
    };

    match assurance.protection_state.as_str() {
        "not_configured" => return Ok(None),
        "revoked" => {
            return Err(invalid(
                "ADMISSION_KEY_REVOKED: assurance signing key is revoked; validation fails closed with no local fallback",
            ));
        }
        "suspended" => {
            return Err(invalid(
                "ADMISSION_KEY_SUSPENDED: assurance signing key is suspended; validation fails closed with no local fallback",
            ));
        }
        "protected" => {}
        other => {
            return Err(invalid(format!(
                "ADMISSION_TRUST_ROOT_INACTIVE: unsupported assurance protection_state `{other}`"
            )));
        }
    }

    let candidate_tree = text(git(
        options,
        budget,
        &[
            "rev-parse",
            "--verify",
            &format!("{candidate_commit}^{{tree}}"),
        ],
    )?)?;
    let accepted_base_tree = text(git(
        options,
        budget,
        &[
            "rev-parse",
            "--verify",
            &format!("{accepted_base_commit}^{{tree}}"),
        ],
    )?)?;
    let target_ref = format!("refs/heads/{}", options.base_branch);
    let tenant_id = assurance
        .tenant_id
        .clone()
        .unwrap_or_else(|| assurance.scope_id.clone());
    let policy_digest = compute_policy_digest(&accepted_bytes);
    let manifest_digest =
        compute_manifest_digest(&options.root).map_err(|err| invalid(err.to_string()))?;
    let release_fingerprints_digest = compute_release_fingerprints_digest(&options.root)
        .map_err(|err| invalid(err.to_string()))?;
    let checkpoints_digest =
        compute_checkpoints_digest(&options.root).map_err(|err| invalid(err.to_string()))?;

    let expected = ExpectedAdmissionCandidate {
        candidate_commit: candidate_commit.to_string(),
        candidate_tree: candidate_tree.clone(),
        accepted_base_commit: accepted_base_commit.to_string(),
        accepted_base_tree,
        target_ref: target_ref.clone(),
        project_id: options.repository.clone(),
        tenant_id: tenant_id.clone(),
        policy_digest,
        manifest_digest,
        release_fingerprints_digest,
        checkpoints_digest,
    };
    let trust_root = assurance.to_pinned_trust_root(&tenant_id, &options.repository);

    let explicit_receipt_path = std::env::var_os(ADMISSION_RECEIPT_PATH_ENV)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let envelope = if let Some(explicit_path) = explicit_receipt_path {
        read_detached_receipt(&explicit_path).map_err(|err| invalid(err.to_string()))?
    } else {
        let local_path = detached_receipt_path(gov_store_root, candidate_commit);
        let existing_current = if local_path.exists() {
            match read_detached_receipt(&local_path) {
                Ok(env)
                    if env.payload.candidate_commit == candidate_commit
                        && env.payload.candidate_tree == candidate_tree
                        && env.key_epoch == assurance.key_epoch
                        && env.key_id == assurance.key_id =>
                {
                    Some(env)
                }
                _ => None,
            }
        } else {
            None
        };
        if let Some(env) = existing_current {
            env
        } else {
            let fetch_req = super::cloud_proof::AdmissionReceiptGetRequest {
                project_id: options.repository.clone(),
                candidate_commit: candidate_commit.to_string(),
                candidate_tree: Some(candidate_tree),
                accepted_base_commit: Some(accepted_base_commit.to_string()),
                target_ref: Some(target_ref),
            };
            let fetched = host.fetch_admission_receipt(&options.root, &fetch_req)?;
            let Some(env) = fetched else {
                return Err(invalid(format!(
                    "ADMISSION_RECEIPT_MISSING: no detached cryptographic admission receipt found for candidate `{candidate_commit}`"
                )));
            };
            write_detached_receipt(gov_store_root, candidate_commit, &env)
                .map_err(|err| invalid(err.to_string()))?;
            env
        }
    };

    let verified = verify_admission_receipt(
        &envelope,
        &trust_root,
        &expected,
        host.admission_now_epoch(),
        DEFAULT_ADMISSION_CLOCK_SKEW_SECS,
        None,
    )
    .map_err(|err| invalid(err.to_string()))?;
    Ok(Some(verified))
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}
fn hash(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}
fn text(bytes: Vec<u8>) -> io::Result<String> {
    Ok(String::from_utf8(bytes)
        .map_err(io::Error::other)?
        .trim_end_matches('\n')
        .into())
}
fn git_output(
    options: &Options,
    budget: &RuntimeBudget<'_>,
    args: &[&str],
) -> io::Result<std::process::Output> {
    let mut command = Command::new(&options.git);
    command
        .current_dir(&options.root)
        .env_clear()
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_NO_LAZY_FETCH", "1")
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "protocol.allow=never",
        ])
        .args(args);
    let subcmd = args.first().copied().unwrap_or("read");
    let cat_file_limit = crate::core::entrypoint_integrity::resolve_git_cat_file_timeout();
    let command_limit = if subcmd == "cat-file" {
        cat_file_limit
    } else {
        Duration::from_secs(30).max(cat_file_limit.min(Duration::from_secs(120)))
    };
    let effective_timeout = budget.remaining()?.min(command_limit);
    let capture = command.bounded_capture(
        ProcessLimits {
            timeout: effective_timeout,
            max_output_bytes: budget.max_output_bytes,
        },
        budget.cancel,
    )?;
    if capture.termination != Termination::Exited {
        if capture.termination == Termination::TimedOut {
            return Err(invalid(
                crate::core::entrypoint_integrity::format_git_timeout_under_load(
                    subcmd,
                    effective_timeout,
                    capture.termination,
                    capture.output.status.code(),
                ),
            ));
        }
        return Err(invalid(format!(
            "bounded Git {} failed ({:?}, {:?})",
            subcmd,
            capture.termination,
            capture.output.status.code()
        )));
    }
    Ok(capture.output)
}
fn git(options: &Options, budget: &RuntimeBudget<'_>, args: &[&str]) -> io::Result<Vec<u8>> {
    let output = git_output(options, budget, args)?;
    if !output.status.success() {
        return Err(invalid(format!(
            "bounded Git {} failed ({:?})",
            args.first().unwrap_or(&"read"),
            output.status.code()
        )));
    }
    Ok(output.stdout)
}
fn paths(bytes: &[u8]) -> io::Result<BTreeSet<String>> {
    if !bytes.is_empty() && bytes.last() != Some(&0) {
        return Err(invalid("incomplete Git path inventory"));
    }
    bytes
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| {
            let path = std::str::from_utf8(p).map_err(io::Error::other)?;
            if !safe_relative(path) {
                return Err(invalid("unsupported Git path"));
            }
            Ok(path.to_owned())
        })
        .collect()
}
fn safe_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', '\0', '\n', '\r'])
        && Path::new(path)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
        && !path.split('/').any(|p| p == ".git")
}
fn file(root: &Path, relative: &str) -> io::Result<PathBuf> {
    if !safe_relative(relative) {
        return Err(invalid("unsafe project path"));
    }
    let mut cursor = root.to_path_buf();
    for part in relative.split('/') {
        cursor.push(part);
        if fs::symlink_metadata(&cursor)?.file_type().is_symlink() {
            return Err(invalid("symlinked proof input is unsupported"));
        }
    }
    if !cursor.canonicalize()?.starts_with(root) {
        return Err(invalid("proof input escaped checkout"));
    }
    Ok(cursor)
}
fn validate_options(options: &Options, budget: &RuntimeBudget<'_>) -> io::Result<()> {
    if !options.root.is_absolute()
        || options.root.canonicalize()? != options.root
        || !options.git.is_absolute()
        || options.git.canonicalize()? != options.git
        || !options.git.is_file()
        || options.git.file_name().and_then(|n| n.to_str()) != Some("git")
        || options.repository.trim().is_empty()
        || options.repository.contains(['\n', '\r', '\0'])
        || options.base_branch.is_empty()
        || options.base_branch.starts_with('-')
        || !options.accepted_base_ref.starts_with("refs/")
        || options.accepted_base_ref.contains([' ', '\n', '\r', '\0'])
    {
        return Err(invalid("invalid canonical project/Git/base inputs"));
    }
    git(
        options,
        budget,
        &[
            "check-ref-format",
            &format!("refs/heads/{}", options.base_branch),
        ],
    )?;
    git(
        options,
        budget,
        &["check-ref-format", &options.accepted_base_ref],
    )?;
    let root = PathBuf::from(text(git(
        options,
        budget,
        &["rev-parse", "--show-toplevel"],
    )?)?);
    if root.canonicalize()? != options.root {
        return Err(invalid("root is not the actual Git checkout"));
    }
    let external = options.evidence_parent.canonicalize()?;
    for directory in [
        options.root.clone(),
        PathBuf::from(text(git(
            options,
            budget,
            &["rev-parse", "--path-format=absolute", "--git-dir"],
        )?)?),
        PathBuf::from(text(git(
            options,
            budget,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )?)?),
    ] {
        if external.starts_with(directory.canonicalize()?) {
            return Err(invalid("evidence must be outside source/Git metadata"));
        }
    }
    Ok(())
}
fn clean(options: &Options, budget: &RuntimeBudget<'_>) -> io::Result<()> {
    if !git(
        options,
        budget,
        &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
    )?
    .is_empty()
    {
        return Err(invalid(
            "COMMIT_AND_RERUN: project prerequisites or earlier work left source/index/governance uncommitted",
        ));
    }
    Ok(())
}
fn load_project(options: &Options, budget: &mut RuntimeBudget<'_>) -> io::Result<CurrentProject> {
    clean(options, budget)?;
    let tracked = paths(&git(options, budget, &["ls-files", "-z", "--cached"])?)?;
    if tracked.len() > options.max_files
        || !tracked.contains(CONFIG)
        || !tracked.contains(GOVERNANCE)
    {
        return Err(invalid(
            "canonical config/governance must be tracked, and complete input inventory must fit limits",
        ));
    }
    let configuration_bytes = budget.read(&file(&options.root, CONFIG)?)?;
    let configuration = proof_configuration(&configuration_bytes)?;
    if let Some(policy) = &configuration.observed_path {
        policy.validate()?;
    }
    match configuration.required_profile.as_ref() {
        None => {
            return Err(invalid(
                profile::PlanningFailure::MissingProfile.to_string(),
            ));
        }
        Some(profile)
            if profile.id != profile::REQUIRED_PROFILE
                && profile.id != super::repository_profile::REQUIRED_PROFILE =>
        {
            return Err(invalid(
                profile::PlanningFailure::UnknownProfile(profile.id.clone()).to_string(),
            ));
        }
        _ => {}
    }
    let sources = discover_sources(options, budget)?;
    let head = text(git(
        options,
        budget,
        &["rev-parse", "--verify", "HEAD^{commit}"],
    )?)?;
    let head_tree = text(
        git(options, budget, &["rev-parse", "--verify", "HEAD^{tree}"]).map_err(|err| {
            invalid(format!(
                "REFLEXIVE_REFERENCE_MISSING: candidate tree SHA could not be resolved ({err})"
            ))
        })?,
    )?;
    let base = text(
        git(
            options,
            budget,
            &[
                "rev-parse",
                "--verify",
                &format!("{}^{{commit}}", options.accepted_base_ref),
            ],
        )
        .map_err(|err| {
            invalid(format!(
                "REFLEXIVE_REFERENCE_MISSING: independent pre-change accepted base '{}' could not be resolved ({err}); missing independent reference is a typed unresolved blocker and cannot be silently approved or downgraded",
                options.accepted_base_ref
            ))
        })?,
    )?;
    let base_tree = text(
        git(
            options,
            budget,
            &["rev-parse", "--verify", &format!("{base}^{{tree}}")],
        )
        .map_err(|err| {
            invalid(format!(
                "REFLEXIVE_REFERENCE_MISSING: independent pre-change accepted base tree for '{base}' could not be resolved ({err})"
            ))
        })?,
    )?;
    git(
        options,
        budget,
        &["merge-base", "--is-ancestor", &base, &head],
    )
    .map_err(|_| {
        invalid("ACCEPTED_BASE_NOT_ANCESTOR: incorporate the current accepted base before proof")
    })?;
    let accepted_entries = git(options, budget, &["ls-tree", "-z", &base, "--", CONFIG])?;
    if !accepted_entries.is_empty() {
        let accepted_bytes = git(options, budget, &["show", &format!("{base}:{CONFIG}")])?;
        if configuration.observed_path != proof_configuration(&accepted_bytes)?.observed_path {
            return Err(invalid(
                "OBSERVED_PATH_POLICY_NOT_ACCEPTED: candidate cannot add, remove or change accepted observation requirements; obtain a separately accepted target policy and revalidate",
            ));
        }
        super::laya_readiness::verify_policy_acceptance(
            &super::laya_readiness::configuration_from_bytes(&configuration_bytes)?,
            &super::laya_readiness::configuration_from_bytes(&accepted_bytes)?,
        )?;
    } else if configuration.observed_path.is_some() {
        return Err(invalid(
            "OBSERVED_PATH_POLICY_NOT_ACCEPTED: an observation policy requires a separately accepted target declaration",
        ));
    }
    let facts = ApplicabilityFacts {
        event: "pull_request".into(),
        target_branch: options.base_branch.clone(),
        changed_paths: paths(&git(
            options,
            budget,
            &[
                "diff",
                "--name-only",
                "-z",
                "--no-renames",
                &base,
                &head,
                "--",
            ],
        )?)?,
    };
    // Scope remains an acceptance condition even when compiler/tests are green.
    // Reuse the exact accepted-base/candidate delta on initial and final discovery.
    let governance: serde_json::Value =
        serde_json::from_slice(&budget.read(&file(&options.root, GOVERNANCE)?)?)
            .map_err(io::Error::other)?;
    if let Some(constraints) = governance.pointer("/sections/plan/constraints") {
        let constraints: crate::plan_governance::ScopeConstraints =
            serde_json::from_value(constraints.clone()).map_err(io::Error::other)?;
        crate::plan_governance::enforce_scope_paths(&constraints, &facts.changed_paths)
            .map_err(io::Error::other)?;
    }
    super::governance_document::verify_instruction_history_with(
        &base,
        &head,
        &governance,
        &mut |args| git(options, budget, args).map_err(super::error::DecapodError::IoError),
    )
    .map_err(io::Error::other)?;
    crate::core::entrypoint_integrity::validate_committed_history_with(
        &options.root,
        &base,
        &head,
        &mut |args| git_output(options, budget, args).map_err(|error| error.to_string()),
    )
    .map_err(invalid)?;
    let release = None;
    let accepted_entries = git(options, budget, &["ls-tree", "-z", &base, "--", CONFIG])?;
    let accepted = if accepted_entries.is_empty() {
        ProofConfiguration::default()
    } else {
        proof_configuration(&git(
            options,
            budget,
            &["show", &format!("{base}:{CONFIG}")],
        )?)?
    };
    super::reflexive_assurance::verify_workbranch_reflexive_reference(
        &base,
        &base_tree,
        &head,
        &head_tree,
        &configuration,
        &accepted,
    )?;
    configuration.verify_source_ci_authority(&accepted)?;
    if configuration.carrier.is_some() || accepted.carrier.is_some() {
        let strict_decapod_profile = configuration
            .required_profile
            .as_ref()
            .is_some_and(|p| p.id == profile::REQUIRED_PROFILE);
        let canonical_local = configuration
            .repository_contract
            .as_ref()
            .is_some_and(|c| c.canonical_local_target);
        // Remote URL compatibility is enforced with the resolved remote in
        // workspace::resolve_readiness_repository and runtime::run(); here we
        // enforce candidate-cannot-authorize-itself policy equality, schema
        // validity, strict-profile non-override, and preflight exclusivity.
        if configuration.carrier != accepted.carrier {
            return Err(invalid(
                "CARRIER_POLICY_NOT_ACCEPTED: candidate cannot introduce, remove, or modify [proof.carrier]; the exact forge, executor, git_acceptance, container, and external_runner policy must already be accepted on the target base commit",
            ));
        }
        if let Some(carrier) = &configuration.carrier {
            carrier.validate().map_err(invalid)?;
            if strict_decapod_profile {
                return Err(invalid(
                    "CARRIER_PROFILE_CONFLICT: [proof.carrier] cannot override or replace decapod.pr-readiness.v1 strict source-CI profile",
                ));
            }
            if configuration.uses_remote_preflight() {
                return Err(invalid(
                    "CARRIER_POLICY_CONFLICT: [proof.carrier] is mutually exclusive with validation_buildkite_preflights and validation_github_actions_preflights",
                ));
            }
            if carrier.forge == super::proof_carrier::ForgeKind::LocalGit && !canonical_local {
                return Err(invalid(
                    "CARRIER_FORGE_REMOTE_MISMATCH: forge='local_git' requires accepted proof.repository_contract.canonical_local_target = true",
                ));
            }
            if carrier.forge != super::proof_carrier::ForgeKind::LocalGit && canonical_local {
                return Err(invalid(format!(
                    "CARRIER_FORGE_REMOTE_MISMATCH: forge='{}' cannot be combined with canonical_local_target = true",
                    carrier.forge.as_str()
                )));
            }
        }
    }
    rust_worker::preserve_accepted(
        configuration.rust_workers.as_ref(),
        accepted.rust_workers.as_ref(),
    )?;
    super::intent_reconcile::selected::admission(
        &options.root,
        &base,
        &configuration,
        &accepted,
        &governance,
        super::validation_rules::EvaluationPhase::Validation,
    )
    .map_err(io::Error::other)?;
    if configuration.rust_workers.is_some()
        && configuration
            .required_profile
            .as_ref()
            .is_none_or(|p| p.id != profile::REQUIRED_PROFILE)
    {
        return Err(invalid(
            "RUST_WORKER_STRICT_PROFILE_REQUIRED: supplemental proof cannot replace source CI",
        ));
    }
    if let Some(policy) = &configuration.ci_attested {
        snapshot::ci_attested::verify_policy_acceptance(
            policy,
            accepted.ci_attested.as_ref(),
            configuration.validation_buildkite_preflights
                && accepted.validation_buildkite_preflights,
        )?;
    }
    let repository_local = configuration
        .required_profile
        .as_ref()
        .is_some_and(|p| p.id == super::repository_profile::REQUIRED_PROFILE);
    let mut dual_root_verification = None;
    if accepted
        .required_profile
        .as_ref()
        .is_some_and(|p| p.id == super::repository_profile::REQUIRED_PROFILE)
    {
        if repository_local
            && let Some(declaration) = configuration.required_profile.as_ref()
            && sources.digest().map_err(io::Error::other)? != declaration.reviewed_sources_digest
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                profile::PlanningFailure::SourceContractChanged,
            ));
        }
        let transition_mode = super::repository_profile::verify_accepted_transition_mode(
            &options.root,
            &base,
            &head,
            accepted.required_profile.as_ref(),
            configuration.required_profile.as_ref(),
            &accepted.commands,
            &configuration.commands,
            accepted.repository_contract.as_ref(),
            configuration.repository_contract.as_ref(),
            super::repository_profile::transition_approval::ApprovalInput::from_environment(false),
        )
        .map_err(io::Error::other)?;
        if let super::repository_profile::TransitionExecutionMode::DualRootRequired {
            base_verifier_paths,
            overlay_package_json_scripts,
        } = transition_mode
        {
            let intact_cmds = super::repository_profile::intact_accepted_commands(
                &options.root,
                &base,
                &accepted.commands,
            );
            let transition_resolution =
                super::repository_profile::resolve_dual_root_contract_transitions(
                    &options.root,
                    &base,
                    &head,
                    &base_verifier_paths,
                    false,
                    std::env::var_os(
                        super::repository_profile::transition_approval::CONTRACT_TRANSITION_APPROVAL_ENV,
                    )
                    .as_deref(),
                )
                .map_err(|err| invalid(format!("ACCEPTED_BASE_VERIFIER_FAILED: {err}")))?;
            let exclude_candidate_only_paths =
                super::repository_profile::collect_candidate_only_go_test_paths(
                    &options.root,
                    &base,
                    &head,
                    &transition_resolution.effective_base_verifier_paths,
                    &intact_cmds,
                    accepted.repository_contract.as_ref(),
                );
            dual_root_verification = Some(DualRootBaseVerification {
                accepted_base_sha: base.clone(),
                accepted_commands: intact_cmds,
                accepted_contract: accepted.repository_contract.clone(),
                original_base_verifier_paths: transition_resolution.original_base_verifier_paths,
                base_verifier_paths: transition_resolution.effective_base_verifier_paths,
                exclude_candidate_only_paths,
                overlay_package_json_scripts,
                retired_verifier_paths: transition_resolution.retired_verifier_paths,
                contract_transitions: transition_resolution.applied_transitions,
                rejected_contract_transitions: transition_resolution.rejected_transitions,
            });
        }
    }
    let (executor, catalog, target_scope) = if repository_local {
        if configuration.uses_remote_preflight() {
            return Err(invalid(
                "REPOSITORY_PROFILE_PROVIDER_UNSUPPORTED: repository-local proof cannot select a remote preflight or claim hosted CI execution",
            ));
        }
        // A candidate cannot downgrade Decapod's accepted strict contract by
        // selecting the weaker local-only profile or repinning its own policy.
        let accepted_entries = git(options, budget, &["ls-tree", "-z", &base, "--", CONFIG])?;
        if !accepted_entries.is_empty() {
            let accepted_config = git(options, budget, &["show", &format!("{base}:{CONFIG}")])?;
            let accepted = proof_configuration(&accepted_config)?;
            if accepted
                .required_profile
                .as_ref()
                .is_some_and(|p| p.id == profile::REQUIRED_PROFILE)
            {
                return Err(invalid(
                    "REQUIRED_PROFILE_DOWNGRADE: the accepted target requires Decapod's strict source-CI proof",
                ));
            }
        }
        let declaration = configuration
            .required_profile
            .as_ref()
            .expect("profile checked above");
        let contract = configuration.repository_contract.as_ref().ok_or_else(||
            invalid("REPOSITORY_CONTRACT_REQUIRED: review and declare proof.repository_contract before local proof"))?;
        let catalog = super::repository_profile::required_catalog_for_target(
            declaration,
            &sources,
            &facts,
            &configuration.commands,
            contract,
            options.target.as_deref(),
        )
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let target_scope = match options.target.as_deref() {
            Some(target_name) => Some(
                super::repository_profile::resolve_target_closure(
                    contract,
                    target_name,
                    Some(&facts.changed_paths),
                )
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?,
            ),
            None => None,
        };
        (None, catalog, target_scope)
    } else {
        if options.target.is_some() {
            return Err(invalid(
                "TARGET_SCOPE_UNSUPPORTED: --target is only supported for repo.pr-readiness.v1 local proof",
            ));
        }
        let executor = executor_contract::capture(
            options,
            budget,
            &base,
            configuration.uses_remote_preflight(),
        )?;
        if configuration.validation_github_actions_preflights && executor.is_none() {
            return Err(invalid(
                "GITHUB_SOURCE_CI_EXECUTOR_UNAVAILABLE: the accepted target must provide the reviewed dual-root executor",
            ));
        }
        let declaration = source_review_for_workbranch(
            options,
            budget,
            &base,
            &sources,
            &facts,
            configuration.required_profile.as_ref(),
            accepted.required_profile.as_ref(),
        )?;
        let catalog = profile::required_source_catalog_for_provider(
            declaration.as_ref(),
            &sources,
            &facts,
            executor.as_ref(),
            if configuration.validation_github_actions_preflights {
                evidence::Provider::GithubActions
            } else {
                evidence::Provider::Buildkite
            },
        )
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        executor_contract::verify_carrier_modes(options, budget, &head)?;
        (executor, catalog, None)
    };
    let configuration_paths = tracked
        .iter()
        .filter(|p| {
            *p == CONFIG
                || p.starts_with(".config/")
                || p.starts_with(".cargo/")
                || [
                    "Cargo.toml",
                    "Cargo.lock",
                    "rust-toolchain.toml",
                    "BUILD.bazel",
                    "MODULE.bazel",
                    "MODULE.bazel.lock",
                    ".bazelrc",
                    ".github/release.toml",
                    "dist-workspace.toml",
                    "dist.toml",
                ]
                .contains(&p.as_str())
        })
        .cloned()
        .collect();
    let identity_inputs = IdentityInputs {
        root: options.root.clone(),
        git_program: options.git.clone(),
        repository: options.repository.clone(),
        base_branch: options.base_branch.clone(),
        accepted_base_ref: options.accepted_base_ref.clone(),
        declared_untracked: BTreeSet::new(),
        configuration: configuration_paths,
        workflows: sources.files.keys().cloned().collect(),
        candidate_inputs: tracked
            .into_iter()
            .filter(|p| !evidence::material::is_bookkeeping(p))
            .collect(),
    };
    Ok(CurrentProject {
        configuration,
        sources,
        executor,
        facts,
        release,
        catalog,
        target_scope,
        identity_inputs,
        dual_root_verification,
    })
}

fn source_review_for_workbranch(
    options: &Options,
    budget: &RuntimeBudget<'_>,
    base: &str,
    sources: &SourceInventory,
    facts: &ApplicabilityFacts,
    declared: Option<&ProfileDeclaration>,
    accepted: Option<&ProfileDeclaration>,
) -> io::Result<Option<ProfileDeclaration>> {
    let Some(declared) = declared else {
        return Ok(None);
    };
    let mut review = declared.clone();
    let current_digest = sources.digest().map_err(io::Error::other)?;
    if declared.id == profile::REQUIRED_PROFILE
        && accepted == Some(declared)
        && !facts.changed_paths.contains("Cargo.toml")
        && !facts.changed_paths.contains("Cargo.lock")
        && current_digest != declared.reviewed_sources_digest
        && reviewed_release_inventory(
            options,
            budget,
            base,
            sources,
            &declared.reviewed_sources_digest,
        )?
    {
        // Use the carried review only for catalog admission. Evidence still binds
        // the committed declaration and every measured byte of the candidate.
        review.reviewed_sources_digest = current_digest;
    }
    Ok(Some(review))
}

fn committed_cargo_sources(
    options: &Options,
    budget: &RuntimeBudget<'_>,
    revision: &str,
) -> io::Result<Option<(String, String)>> {
    let entries = git(
        options,
        budget,
        &["ls-tree", "-z", revision, "--", "Cargo.toml", "Cargo.lock"],
    )?;
    let entries: Vec<_> = entries
        .split(|byte| *byte == 0)
        .filter(|row| !row.is_empty())
        .collect();
    if entries.len() != 2 || entries.iter().any(|row| !row.starts_with(b"100644 blob ")) {
        return Ok(None);
    }
    let read = |path| {
        let bytes = git(options, budget, &["show", &format!("{revision}:{path}")])?;
        String::from_utf8(bytes).map_err(io::Error::other)
    };
    Ok(Some((read("Cargo.toml")?, read("Cargo.lock")?)))
}

fn reviewed_release_inventory(
    options: &Options,
    budget: &RuntimeBudget<'_>,
    base: &str,
    sources: &SourceInventory,
    expected_digest: &str,
) -> io::Result<bool> {
    let Some((mut manifest, mut lock)) = committed_cargo_sources(options, budget, base)? else {
        return Ok(false);
    };
    if sources.files.get("Cargo.toml") != Some(&hash(manifest.as_bytes()))
        || sources.files.get("Cargo.lock") != Some(&hash(lock.as_bytes()))
    {
        return Ok(false);
    }
    let history = text(git(
        options,
        budget,
        &[
            "log",
            "--first-parent",
            "--max-count=32",
            "--format=%H",
            base,
            "--",
            "Cargo.toml",
            "Cargo.lock",
        ],
    )?)?;
    let mut reviewed = sources.clone();
    for release in history.lines() {
        let parents = text(git(
            options,
            budget,
            &["rev-list", "--parents", "-n", "1", release],
        )?)?;
        let Some(parent) = parents.split_whitespace().nth(1) else {
            return Ok(false);
        };
        let changes = text(git(
            options,
            budget,
            &[
                "diff",
                "--raw",
                "-z",
                "--no-ext-diff",
                "--no-textconv",
                "--no-renames",
                parent,
                release,
                "--",
            ],
        )?)?;
        let changed: Vec<_> = changes.split_terminator('\0').collect();
        if !changed.contains(&"Cargo.toml")
            || !changed.contains(&"Cargo.lock")
            || !changed.len().is_multiple_of(2)
            || changed.chunks_exact(2).any(|row| {
                !matches!(row[1], "Cargo.toml" | "Cargo.lock" | "CHANGELOG.md")
                    || !row[0].starts_with(":100644 100644 ")
                    || !row[0].ends_with(" M")
            })
        {
            return Ok(false);
        }
        let Some((previous_manifest, previous_lock)) =
            committed_cargo_sources(options, budget, parent)?
        else {
            return Ok(false);
        };
        let Some((before, after)) =
            super::release_metadata::version_only_manifest(&previous_manifest, &manifest)
        else {
            return Ok(false);
        };
        if !super::release_metadata::version_only_lock(&previous_lock, &lock, &before, &after) {
            return Ok(false);
        }
        reviewed
            .files
            .insert("Cargo.toml".into(), hash(previous_manifest.as_bytes()));
        reviewed
            .files
            .insert("Cargo.lock".into(), hash(previous_lock.as_bytes()));
        if reviewed.digest().map_err(io::Error::other)? == expected_digest {
            return Ok(true);
        }
        manifest = previous_manifest;
        lock = previous_lock;
    }
    Ok(false)
}

fn discover_sources(
    options: &Options,
    budget: &mut RuntimeBudget<'_>,
) -> io::Result<SourceInventory> {
    budget.remaining()?;
    // Initialization and readiness share exactly one bounded discovery policy.
    // Untracked/ignored build and provider definitions remain visible to both.
    let inventory = super::init_reconciliation::discover_source_inventory(&options.root)
        .map_err(|error| invalid(error.to_string()))?;
    budget.remaining()?;
    if inventory.files.len() > options.max_files {
        return Err(invalid("source definition inventory too large"));
    }
    // Charge actual bytes to this invocation and reject inputs that changed
    // during discovery. The shared scanner has its own entry/depth/byte caps.
    for (path, expected) in &inventory.files {
        let bytes = match super::init_reconciliation::reviewed_source_alias(&options.root, path)
            .map_err(|error| invalid(error.to_string()))?
        {
            Some(link) => {
                budget.remaining()?;
                budget.bytes_left = budget
                    .bytes_left
                    .checked_sub(link.len() as u64)
                    .ok_or_else(|| invalid("input byte budget exceeded"))?;
                link
            }
            None => budget.read(&file(&options.root, path)?)?,
        };
        let actual = hash(&bytes);
        if &actual != expected {
            return Err(invalid(format!(
                "source definition changed during discovery: {path}"
            )));
        }
    }
    Ok(inventory)
}
/// Read-only review aid. This discovers the same inventory used by validation;
/// returning its digest does not approve/update the project's declaration.
pub fn discover_source_inventory(
    options: &Options,
    cancel: &Cancellation,
) -> io::Result<SourceInventory> {
    let mut budget = RuntimeBudget {
        deadline: Instant::now() + options.timeout,
        cancel,
        max_output_bytes: options.max_output_bytes,
        bytes_left: options.max_input_bytes,
    };
    validate_options(options, &budget)?;
    discover_sources(options, &mut budget)
}
fn suite_limits(options: &Options, budget: &RuntimeBudget<'_>) -> io::Result<SuiteLimits> {
    Ok(SuiteLimits {
        timeout: budget.remaining()?,
        max_checks: 1024,
        max_hashed_bytes: options.max_input_bytes,
        max_output_bytes: options.max_output_bytes,
        git_output_limit: options.max_output_bytes,
    })
}
fn bind_remote_toolchains(
    identity: &mut evidence::MaterialIdentity,
    selection: &ExecutionSelection,
) -> io::Result<()> {
    if selection.policy.uses_remote_preflight() {
        // Remote binding digests are frozen from independently authenticated,
        // policy-checked preparation before substantive execution is accepted.
        // The provider adapter verifies the same measured closure after checks.
        let resolved: Vec<_> = selection
            .bindings
            .iter()
            .filter(|(_, binding)| binding.executor != evidence::Provider::Native)
            .map(|(key, binding)| (key, &binding.toolchain_digest))
            .collect();
        identity.toolchain_digest = hash(
            &serde_json::to_vec(&(&identity.toolchain_digest, resolved))
                .map_err(io::Error::other)?,
        );
    }
    Ok(())
}
fn publication_state(
    options: &Options,
    project: &CurrentProject,
    selection: &ExecutionSelection,
    budget: &mut RuntimeBudget<'_>,
) -> io::Result<PublicationState> {
    clean(options, budget)?;
    let mut identity = native_proof::capture_current_identity(
        &project.identity_inputs,
        &selection.native_invocations,
        suite_limits(options, budget)?,
        budget.cancel,
    )?;
    bind_remote_toolchains(&mut identity, selection)?;
    let work = budget.read(&file(&options.root, GOVERNANCE)?)?;
    let index = git(options, budget, &["show", &format!(":{GOVERNANCE}")])?;
    let commit = git(options, budget, &["show", &format!("HEAD:{GOVERNANCE}")])?;
    // Binding all committed governance is deliberately conservative. Mutable
    // legacy receipt fields do not establish execution and are never inspected.
    Ok(PublicationState {
        identity,
        governance_policy_digest: hash(&commit),
        governance_worktree_digest: hash(&work),
        governance_index_digest: hash(&index),
        governance_commit_digest: hash(&commit),
        uncommitted_paths: BTreeSet::new(),
    })
}
fn private_tempdir(parent: &Path, prefix: &str) -> io::Result<tempfile::TempDir> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(prefix);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    builder.tempdir_in(parent)
}
fn private_directory(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}
fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let mut out = options.open(path)?;
    out.write_all(bytes)?;
    out.sync_all()
}

fn write_native_completion(
    directory: &Path,
    verdict: &[u8],
    receipt: &[u8],
    budget: &RuntimeBudget<'_>,
    mut writer: impl FnMut(&Path, &[u8]) -> io::Result<()>,
) -> io::Result<()> {
    budget.remaining()?;
    let completed = directory.join("completion");
    if completed.try_exists()? {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "native completion already exists",
        ));
    }
    let staging = tempfile::Builder::new()
        .prefix(".pending-completion-")
        .tempdir_in(directory)?;
    writer(
        &staging.path().join("native-readiness-receipt.json"),
        receipt,
    )?;
    budget.remaining()?;
    writer(&staging.path().join("verdict.json"), verdict)?;
    // Only the atomic publication makes either file usable. Expiry while
    // staging drops both private files and never exposes a ready bundle.
    budget.remaining()?;
    fs::rename(staging.path(), completed)
}

fn within_terminal_budget<T>(
    budget: &RuntimeBudget<'_>,
    evaluate: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    budget.remaining()?;
    let result = evaluate()?;
    budget.remaining()?;
    Ok(result)
}

fn write_ready_verdict(
    directory: &Path,
    bytes: &[u8],
    budget: &RuntimeBudget<'_>,
) -> io::Result<()> {
    budget.remaining()?;
    let mut staging = tempfile::NamedTempFile::new_in(directory)?;
    staging.write_all(bytes)?;
    staging.as_file().sync_all()?;
    budget.remaining()?;
    staging
        .persist_noclobber(directory.join("verdict.json"))
        .map_err(|error| error.error)?;
    Ok(())
}

/// Public caller must use this report's exit_code, never the partial prerequisite
/// result. This function cannot open a PR, push a work branch, or mint a receipt.
pub fn validate(options: &Options, host: &mut dyn Host, cancel: &Cancellation) -> ValidationReport {
    let mut report = ValidationReport {
        observed_path: super::trajectory::path::Judgment::unavailable(
            false,
            "No live native-path witness has been produced in this invocation",
        ),
        completed_evidence: None,
        ready: false,
        proof_ready: false,

        laya_readiness: None,
        scope: READINESS_SCOPE,
        target: options.target.clone(),
        resolved_targets: Vec::new(),
        agent_guidance: ValidationGuidance::for_outcome(false),
        stage_dispositions: Vec::new(),
        blockers: Vec::new(),
        detector_evidence: Vec::new(),
        evidence_path: None,
        carrier: None,
    };
    let mut failure_gate = ReadinessGate::Invocation;
    let result = run(options, host, cancel, &mut report, &mut failure_gate);
    report.finish(result, failure_gate)
}
fn run(
    options: &Options,
    host: &mut dyn Host,
    cancel: &Cancellation,
    report: &mut ValidationReport,
    failure_gate: &mut ReadinessGate,
) -> io::Result<()> {
    require_full_readiness_environment()?;
    if options.timeout.is_zero()
        || options.timeout > Duration::from_secs(7200)
        || options.max_input_bytes == 0
        || options.max_files == 0
        || options.max_output_bytes == 0
        || options.max_output_bytes > 64 * 1024 * 1024
    {
        return Err(invalid("invalid bounded readiness limits"));
    }
    let mut budget = RuntimeBudget {
        deadline: Instant::now() + options.timeout,
        cancel,
        max_output_bytes: options.max_output_bytes,
        bytes_left: options.max_input_bytes,
    };
    validate_options(options, &budget)?;
    *failure_gate = ReadinessGate::ProjectPrerequisites;
    let prerequisites = host.project_check(&budget)?;
    if prerequisites == ProjectPrerequisites::Failed {
        return Err(invalid("PROJECT_PREREQUISITES_FAILED"));
    }
    *failure_gate = ReadinessGate::ProjectConfiguration;
    let project = load_project(options, &mut budget)?;
    report.observed_path = super::trajectory::path::Judgment::unavailable(
        project
            .configuration
            .observed_path
            .as_ref()
            .is_some_and(|p| p.required),
        "OBSERVED_PATH_NOT_PROVEN: no owned current native-path observation is complete",
    );
    let laya_config = super::laya_readiness::configuration(&options.root)?;
    // Freeze local custody before deterministic proof without running inference.
    // Missing local setup remains a post-proof abstention, not proof authority.
    let laya_installation = super::laya_readiness::capture_installation(&laya_config);
    if prerequisites == ProjectPrerequisites::ProviderRequired
        && !project.configuration.uses_remote_preflight()
    {
        return Err(invalid("PROJECT_PREREQUISITES_PROVIDER_MISMATCH"));
    }
    if project
        .configuration
        .required_profile
        .as_ref()
        .is_some_and(|p| p.id == super::repository_profile::REQUIRED_PROFILE)
    {
        let canonical_local = project
            .configuration
            .repository_contract
            .as_ref()
            .is_some_and(|contract| contract.canonical_local_target);
        report.scope = match (canonical_local, project.target_scope.is_some()) {
            (true, true) => super::repository_profile::LOCAL_GIT_TARGET_READINESS_SCOPE,
            (false, true) => super::repository_profile::TARGET_READINESS_SCOPE,
            (true, false) => super::repository_profile::LOCAL_GIT_READINESS_SCOPE,
            (false, false) => super::repository_profile::READINESS_SCOPE,
        };
    }
    if let Some(target_scope) = &project.target_scope {
        report.target = Some(target_scope.target.clone());
        report.resolved_targets = target_scope.resolved_targets.clone();
    }
    report.stage_dispositions = project.catalog.stage_dispositions().to_vec();
    if let Some(configuration) = &project.configuration.rust_workers {
        report.stage_dispositions.extend(configuration.workers.iter().map(|worker|profile::StageDisposition {
            stage:format!("supplemental-rust-worker:{}",worker.name),key:None,
            disposition:profile::StageDispositionKind::Real,
            policy:configuration.reviewed_recipes_digest.clone(),
            reason:format!("Required locked tests and {} runs for {}; planned obligations, not an execution claim",worker.runs.len(),worker.manifest),
            evidence_scope:"supplemental local command evidence; complete strict source proof remains mandatory; no model/parity/calibration inference".into(),
        }));
    }
    // Freeze source/governance/accepted target before any remote preparation or
    // useful partial native execution performed by adapter selection. Execution
    // tooling is frozen separately after its independently measured preparation.
    *failure_gate = ReadinessGate::SourceIdentity;
    let initial_identity = native_proof::capture_current_identity(
        &project.identity_inputs,
        &BTreeMap::new(),
        suite_limits(options, &budget)?,
        cancel,
    )?;
    let initial_governance = hash(&budget.read(&file(&options.root, GOVERNANCE)?)?);
    let trajectory_digest = {
        let governance: serde_json::Value =
            serde_json::from_slice(&budget.read(&file(&options.root, GOVERNANCE)?)?)
                .map_err(io::Error::other)?;
        evidence::digest(&governance["sections"]["trajectory"]).map_err(io::Error::other)?
    };
    *failure_gate = ReadinessGate::AcceptedTarget;
    let initial_target =
        host.accepted_target(&options.repository, &options.base_branch, &budget)?;
    if initial_target != initial_identity.accepted_base_revision {
        return Err(invalid(
            "STALE_ACCEPTED_BASE: current remote target differs before adapter preparation",
        ));
    }
    check_darkmatter_assurance_key_state(
        options,
        host,
        &initial_identity.accepted_base_revision,
        &budget,
    )?;
    *failure_gate = ReadinessGate::PublicationPrivacy;
    let (privacy_evidence, privacy_result) =
        publication_privacy::check(options, &budget, &initial_identity);
    if let Some(record) = privacy_evidence {
        report.detector_evidence.push(record);
    }
    privacy_result?;
    *failure_gate = ReadinessGate::AdapterSelection;
    let selection = match host.select(&project, &budget) {
        Ok(selection) => selection,
        Err(blockers) if !blockers.is_empty() => {
            if blockers.iter().any(|b| {
                b.detail.contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED")
                    || b.detail.contains("ACCEPTED_BASE_VERIFIER_FAILED")
            }) {
                report.agent_guidance = ValidationGuidance::for_repository_contract_repair();
            } else if let Some(guidance) = host.selection_failure_guidance() {
                report.agent_guidance = guidance;
            }
            report.blockers = blockers;
            report.evidence_path = host.evidence_directory().map(Path::to_path_buf);
            return Ok(());
        }
        Err(_) => return Err(invalid("empty adapter selection failure")),
    };
    if selection.policy.uses_remote_preflight() != project.configuration.uses_remote_preflight() {
        return Err(invalid(
            "execution route differs from the accepted preflight policy",
        ));
    }
    *failure_gate = ReadinessGate::ProofPlanning;
    let state = publication_state(options, &project, &selection, &mut budget)?;
    let mut source_before = initial_identity;
    source_before.toolchain_digest = state.identity.toolchain_digest.clone();
    if source_before != state.identity || initial_governance != state.governance_commit_digest {
        return Err(invalid(
            "SOURCE_CHANGED_DURING_ADAPTER_PREPARATION: commit and rerun the complete proof",
        ));
    }
    let compiled = profile::compile_plan(
        project.catalog.clone(),
        &selection.policy,
        &selection.bindings,
        &state.identity,
        &state.governance_policy_digest,
    )
    .map_err(|e| invalid(e.to_string()))?;
    *failure_gate = ReadinessGate::EvidenceStorage;
    let directory = private_tempdir(&options.evidence_parent, "decapod-readiness-")?;
    // Keep incomplete evidence on errors as well. Nothing is written to Git.
    let directory = directory.keep();
    if let Some(previous) = host.evidence_directory() {
        let handoff = previous.join("snapshot-handoff.json");
        if handoff.try_exists()? {
            write_new(
                &directory.join("snapshot-handoff.json"),
                &budget.read(&handoff)?,
            )?;
        }
        let timing = previous.join(snapshot::GITHUB_STAGE_TIMING_FILE);
        if project.configuration.validation_github_actions_preflights
            && timing.is_file()
            && let Err(error) = budget.read(&timing).and_then(|bytes| {
                write_new(&directory.join(snapshot::GITHUB_STAGE_TIMING_FILE), &bytes)
            })
        {
            eprintln!("GitHub Actions validation: timing record could not be retained: {error}");
        }
        let retries = previous.join(snapshot::GITHUB_RUNNER_CAPACITY_RETRIES_FILE);
        if project.configuration.validation_github_actions_preflights
            && retries.is_file()
            && let Err(error) = budget.read(&retries).and_then(|bytes| {
                write_new(
                    &directory.join(snapshot::GITHUB_RUNNER_CAPACITY_RETRIES_FILE),
                    &bytes,
                )
            })
        {
            eprintln!(
                "GitHub Actions validation: hosted-runner retry record could not be retained: {error}"
            );
        }
    }
    report.evidence_path = Some(directory.clone());
    let invocation = directory
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    *failure_gate = ReadinessGate::AcceptedTarget;
    let target = TargetObservation {
        invocation_id: invocation.clone(),
        repository: options.repository.clone(),
        branch: options.base_branch.clone(),
        revision: host.accepted_target(&options.repository, &options.base_branch, &budget)?,
    };
    *failure_gate = ReadinessGate::ProofPlanning;
    let frozen = profile::freeze(&invocation, prerequisites, &compiled, &state, &target)
        .map_err(|e| invalid(format!("FREEZE_FAILED: {e:?}")))?;
    *failure_gate = ReadinessGate::EvidenceStorage;
    write_new(
        &directory.join("required-catalog.json"),
        &serde_json::to_vec_pretty(&project.catalog).map_err(io::Error::other)?,
    )?;
    write_new(
        &directory.join("expected-plan.json"),
        &serde_json::to_vec_pretty(compiled.plan()).map_err(io::Error::other)?,
    )?;
    *failure_gate = ReadinessGate::ProofExecution;
    let carrier_before = if let Some(carrier) = &project.configuration.carrier {
        let canonical_local = project
            .configuration
            .repository_contract
            .as_ref()
            .is_some_and(|contract| contract.canonical_local_target);
        if let Some(remote_url) = host.target_remote_url() {
            carrier
                .forge
                .validate_remote_compatibility(remote_url, canonical_local)
                .map_err(invalid)?;
        }
        let default_target_ref = format!("refs/heads/{}", options.base_branch);
        let git_acceptance = super::proof_carrier::verify_git_acceptance(
            &options.root,
            &options.git,
            &state.identity.accepted_base_revision,
            &state.identity.head_revision,
            &default_target_ref,
            &carrier.git_acceptance,
        )
        .map_err(invalid)?;
        write_new(
            &directory.join("git-acceptance.json"),
            &serde_json::to_vec_pretty(&git_acceptance).map_err(io::Error::other)?,
        )?;
        let container_measurement = if let Some(container) = &carrier.container {
            Some(
                super::proof_carrier::measure_pinned_container_runtime(&options.root, container)
                    .map_err(invalid)?,
            )
        } else {
            None
        };
        Some((git_acceptance, container_measurement))
    } else {
        None
    };
    let result = host.execute(
        &project,
        &selection,
        compiled.plan(),
        &state.identity,
        &directory,
        &budget,
    )?;
    *failure_gate = ReadinessGate::EvidenceStorage;
    write_new(
        &directory.join("observations.json"),
        &serde_json::to_vec_pretty(&result.evidence).map_err(io::Error::other)?,
    )?;
    if !report.detector_evidence.is_empty() {
        write_new(
            &directory.join("detector-qualification.json"),
            &serde_json::to_vec_pretty(&report.detector_evidence).map_err(io::Error::other)?,
        )?;
    }
    let required_path = project
        .configuration
        .observed_path
        .as_ref()
        .is_some_and(|p| p.required);
    report.observed_path = match &result.observed_path {
        Some(observed) => observed.judgment().clone(),
        None => super::trajectory::path::Judgment::unavailable(
            required_path,
            "OBSERVED_PATH_NOT_PROVEN: this adapter supplied no owned current native-path witness; agent loops, source hashes and imported captures cannot supply one",
        ),
    };
    report.observed_path.required = required_path;
    if report
        .observed_path
        .binding
        .as_ref()
        .is_some_and(|binding| {
            binding.observation_run_id != invocation
                || binding.proof_plan_digest != result.evidence.expected_plan_digest
                || binding.subject != state.identity
        })
    {
        report.observed_path.invalidate("OBSERVED_PATH_STALE: owned observation belongs to another invocation, subject or required proof plan");
    }
    if report.observed_path.process_conformance == super::validation_rules::RuleVerdict::Pass
        && let Err(error) = report
            .observed_path
            .verify_retained(&state.identity, &result.evidence)
    {
        report.observed_path.invalidate(&format!(
            "OBSERVED_PATH_STALE: current runner evidence does not support the path: {error}"
        ));
    }
    write_new(
        &directory.join("observed-path.json"),
        &serde_json::to_vec_pretty(&report.observed_path).map_err(io::Error::other)?,
    )?;
    *failure_gate = ReadinessGate::ProofRecheck;
    if !report.observed_path.permits() {
        report.proof_ready = evidence::verify(
            compiled.plan(),
            &state.identity,
            &result.evidence.facts,
            &result.evidence,
        )
        .verdict
            == Verdict::Ready;
        return Err(invalid(report.observed_path.reason.clone()));
    }
    // Independently discover/recompile again. Do not trust the executed envelope
    // for source coverage, target identity, final material or applicability.
    let mut current_project = load_project(options, &mut budget)?;
    if current_project.configuration != project.configuration {
        return Err(invalid(
            "STALE_POLICY: canonical proof configuration changed",
        ));
    }
    let mut current = publication_state(options, &current_project, &selection, &mut budget)?;
    let mut current_profile = profile::compile_plan(
        current_project.catalog.clone(),
        &selection.policy,
        &selection.bindings,
        &current.identity,
        &current.governance_policy_digest,
    )
    .map_err(|e| invalid(e.to_string()))?;
    let mut current_target = TargetObservation {
        invocation_id: invocation.clone(),
        repository: options.repository.clone(),
        branch: options.base_branch.clone(),
        revision: host.accepted_target(&options.repository, &options.base_branch, &budget)?,
    };
    if let (Some(carrier), Some((git_before, container_before))) =
        (&project.configuration.carrier, carrier_before)
    {
        let default_target_ref = format!("refs/heads/{}", options.base_branch);
        let git_after = super::proof_carrier::verify_git_acceptance(
            &options.root,
            &options.git,
            &current.identity.accepted_base_revision,
            &current.identity.head_revision,
            &default_target_ref,
            &carrier.git_acceptance,
        )
        .map_err(invalid)?;
        if git_after != git_before {
            return Err(invalid(
                "GIT_ACCEPTANCE_DRIFT: source-of-truth Git acceptance changed during validation",
            ));
        }
        let container_measurement = if let (Some(spec), Some(before)) =
            (&carrier.container, container_before)
        {
            let after = super::proof_carrier::measure_pinned_container_runtime(&options.root, spec)
                .map_err(invalid)?;
            if after != before {
                return Err(invalid(
                    "CARRIER_CONTAINER_TOOLCHAIN_CHANGED: pinned container runtime or toolchain changed during validation",
                ));
            }
            write_new(
                &directory.join("carrier-container.json"),
                &serde_json::to_vec_pretty(&after).map_err(io::Error::other)?,
            )?;
            Some(after)
        } else {
            None
        };
        let external_proof = if carrier.executor.is_external_attestation_executor() {
            let envelope_path = host
                .carrier_proof_path()
                .map(Path::to_path_buf)
                .or_else(|| {
                    std::env::var_os(super::proof_carrier::CARRIER_PROOF_PATH_ENV)
                        .filter(|v| !v.is_empty())
                        .map(PathBuf::from)
                })
                .or_else(|| {
                    carrier
                        .external_runner
                        .as_ref()
                        .and_then(|r| r.attestation_file.as_deref())
                        .map(PathBuf::from)
                })
                .ok_or_else(|| {
                    invalid(format!(
                        "CARRIER_PROOF_MISSING: external carrier '{}' requires an independently signed CarrierProofEnvelope outside the repository checkout (supply --carrier-proof <path> or {})",
                        carrier.executor.as_str(),
                        super::proof_carrier::CARRIER_PROOF_PATH_ENV
                    ))
                })?;
            let git_dir = PathBuf::from(text(git(
                options,
                &budget,
                &["rev-parse", "--path-format=absolute", "--git-dir"],
            )?)?);
            let plan_digest = compiled.plan().digest().map_err(io::Error::other)?;
            let verified = super::proof_carrier::verify_external_carrier_proof(
                &envelope_path,
                &options.root,
                &git_dir,
                carrier,
                &super::proof_carrier::ExternalProofExpectation {
                    repository: &current.identity.repository,
                    work_branch: &current.identity.work_branch,
                    accepted_base_revision: &current.identity.accepted_base_revision,
                    head_revision: &current.identity.head_revision,
                    tree_digest: &git_after.tree_digest,
                    expected_plan_digest: &plan_digest,
                },
            )
            .map_err(invalid)?;
            write_new(
                &directory.join("carrier-proof-verified.json"),
                &serde_json::to_vec_pretty(&verified).map_err(io::Error::other)?,
            )?;
            Some(verified)
        } else {
            None
        };
        report.carrier = Some(super::proof_carrier::CarrierReadinessSummary {
            schema: super::proof_carrier::CARRIER_POLICY_SCHEMA.to_string(),
            forge: carrier.forge,
            executor: carrier.executor,
            policy_digest: carrier.policy_digest().map_err(invalid)?,
            git_acceptance: git_after,
            container_measurement,
            external_proof,
        });
    }
    report
        .observed_path
        .recheck_current(&current.identity, &current_target.revision);
    budget.remaining()?;
    let outcome = match result.failure.as_deref() {
        Some(failure) => profile::ProviderOutcome::Failed(failure),
        None => profile::ProviderOutcome::Complete(&result.evidence),
    };
    let mut verdict = profile::finish(
        &frozen,
        &current_profile,
        &current,
        &current_target,
        outcome,
    )
    .map_err(|e| invalid(format!("NOT_READY: {e:?}")))?;
    if verdict == Verdict::Ready && project.configuration.rust_workers.is_some() {
        rust_worker::execute(
            options,
            &project,
            &state.identity,
            &directory,
            &mut budget,
            &mut |action| host.authorize_rust_worker(action),
        )?;
        // Supplementary execution cannot preserve a stale primary pass. Repeat
        // source, governance, tools, complete plan and fresh accepted-target read.
        current_project = load_project(options, &mut budget)?;
        if current_project.configuration != project.configuration {
            return Err(invalid("STALE_POLICY_AFTER_RUST_WORKER"));
        }
        current = publication_state(options, &current_project, &selection, &mut budget)?;
        current_profile = profile::compile_plan(
            current_project.catalog,
            &selection.policy,
            &selection.bindings,
            &current.identity,
            &current.governance_policy_digest,
        )
        .map_err(|e| invalid(e.to_string()))?;
        current_target.revision =
            host.accepted_target(&options.repository, &options.base_branch, &budget)?;
        let outcome = match result.failure.as_deref() {
            Some(failure) => profile::ProviderOutcome::Failed(failure),
            None => profile::ProviderOutcome::Complete(&result.evidence),
        };
        verdict = profile::finish(
            &frozen,
            &current_profile,
            &current,
            &current_target,
            outcome,
        )
        .map_err(|e| invalid(format!("NOT_READY_AFTER_RUST_WORKER: {e:?}")))?;
    }
    report.proof_ready = verdict == Verdict::Ready;
    // The only Laya invocation: deterministic proof and custody already passed.
    // The assessment cannot create proof readiness or waive any required check.
    *failure_gate = ReadinessGate::ReadinessAssessment;
    let config = &laya_config;
    if super::laya_readiness::configuration(&options.root)? != *config {
        return Err(invalid("LAYA_POLICY_CHANGED_DURING_VALIDATION"));
    }
    let trajectory_run_id = if config.mode == super::laya_readiness::Mode::Disabled {
        String::new()
    } else {
        super::trajectory::load_trajectory_cookie(&options.root)
            .map_err(io::Error::other)?
            .map(|trajectory| trajectory.run_id)
            .unwrap_or_default()
    };
    let assessment_budget = budget.remaining()?;
    let assessment_budget = if config.mode == super::laya_readiness::Mode::Advisory {
        // Leave time for the independent proof recheck after a model process.
        assessment_budget.saturating_sub(Duration::from_secs(30))
    } else {
        assessment_budget
    };
    let mut decision = super::laya_readiness::assess(
        &options.root,
        &directory,
        super::laya_readiness::AssessmentConfig {
            policy: config,
            captured_installation: &laya_installation,
        },
        &super::laya_readiness::ValidationSummary {
            scope: report.scope,
            evidence: &result.evidence,
            dispositions: &report.stage_dispositions,
            blockers: &report.blockers,
        },
        super::laya_readiness::Binding {
            material: current.identity.clone(),
            governance_digest: current.governance_commit_digest.clone(),
            proof_plan_digest: current_profile.plan().digest().map_err(io::Error::other)?,
            evidence_digest: evidence::digest(&result.evidence).map_err(io::Error::other)?,
            configuration_digest: String::new(),
            trajectory_run_id,
        },
        assessment_budget,
        budget.cancel,
    )?;
    // Unavailable and budget-omitted advisory assessments return before
    // launching a worker. Actual assessment paths recheck independent proof.
    let no_advisory_worker = config.mode == super::laya_readiness::Mode::Advisory
        && matches!(
            decision.decision,
            super::laya_readiness::Decision::Unavailable | super::laya_readiness::Decision::NotRun
        );
    let final_proof = if config.mode == super::laya_readiness::Mode::Disabled || no_advisory_worker
    {
        Ok(verdict)
    } else {
        (|| -> io::Result<Verdict> {
            if super::laya_readiness::configuration(&options.root)? != *config {
                return Err(invalid("LAYA_POLICY_CHANGED_DURING_INFERENCE"));
            }
            let target = TargetObservation {
                invocation_id: invocation.clone(),
                repository: options.repository.clone(),
                branch: options.base_branch.clone(),
                revision: host.accepted_target(
                    &options.repository,
                    &options.base_branch,
                    &budget,
                )?,
            };
            let project = load_project(options, &mut budget)?;
            let state = publication_state(options, &project, &selection, &mut budget)?;
            report
                .observed_path
                .recheck_current(&state.identity, &target.revision);
            let plan = profile::compile_plan(
                project.catalog,
                &selection.policy,
                &selection.bindings,
                &state.identity,
                &state.governance_policy_digest,
            )
            .map_err(|e| invalid(e.to_string()))?;
            profile::finish(
                &frozen,
                &plan,
                &state,
                &target,
                profile::ProviderOutcome::Complete(&result.evidence),
            )
            .map_err(|e| invalid(format!("{e:?}")))
        })()
    };
    if final_proof.is_err() {
        decision.stale();
        report.proof_ready = false;
    }
    if decision.decision == super::laya_readiness::Decision::Accept
        && super::laya_readiness::verify_installation_snapshot(
            config,
            &laya_installation,
            budget.deadline,
            budget.cancel,
        )
        .is_err()
    {
        // Runtime/model drift invalidates the assessment while keeping the
        // independently completed deterministic proof disposition distinct.
        decision.stale();
    }
    *failure_gate = ReadinessGate::Finalization;
    write_new(
        &directory.join("laya-readiness.json"),
        &serde_json::to_vec_pretty(&decision).map_err(io::Error::other)?,
    )?;
    report.ready = super::laya_readiness::permits_publication(
        matches!(final_proof, Ok(Verdict::Ready)),
        &decision,
    );
    if !decision.permits_readiness() {
        report.blockers.push(Blocker::new(
            "LAYA_READINESS_BLOCKED",
            decision.reason.clone(),
        ));
    }
    let gov_store_root = super::store::find_governance_root(&options.root)
        .join(".decapod")
        .join("data");
    let active_task_id = crate::plan_governance::load_plan(&options.root)
        .ok()
        .flatten()
        .and_then(|p| p.todo_ids.first().cloned());
    match super::action_admission::verify_security_readiness_for_candidate(
        &options.root,
        &gov_store_root,
        active_task_id.as_deref(),
    ) {
        Ok(sec_report) if !sec_report.ready => {
            report.proof_ready = false;
            report.ready = false;
            for sec_blocker in sec_report.blockers {
                report.blockers.push(Blocker::new(
                    &sec_blocker.code,
                    format!(
                        "{} (recovery: {})",
                        sec_blocker.detail, sec_blocker.recovery
                    ),
                ));
            }
        }
        Err(err) => {
            report.proof_ready = false;
            report.ready = false;
            report.blockers.push(Blocker::new(
                "SECURITY_READINESS_EVALUATION_FAILED",
                err.to_string(),
            ));
        }
        Ok(_) => {}
    }
    match verify_darkmatter_admission_for_candidate(
        options,
        host,
        &gov_store_root,
        &current.identity.head_revision,
        &current.identity.accepted_base_revision,
        &budget,
    ) {
        Ok(Some(verified_receipt)) => {
            write_new(
                &directory.join("admission-receipt-verified.json"),
                &serde_json::to_vec_pretty(&verified_receipt).map_err(io::Error::other)?,
            )?;
        }
        Ok(None) => {}
        Err(err) => {
            let err_text = err.to_string();
            let code = extract_admission_blocker_code(&err_text)
                .unwrap_or_else(|| "ADMISSION_VERIFICATION_FAILED".to_string());
            report.proof_ready = false;
            report.ready = false;
            report.blockers.push(Blocker::new(&code, err_text));
        }
    }
    if !report.detector_evidence.is_empty() {
        let current_binding =
            super::detector_qualification::CandidateBinding::from_material_identity(
                &current.identity,
            );
        let existing = report.detector_evidence.clone();
        report.apply_detector_evidence(&existing, Some(&current_binding));
    }
    report.agent_guidance = ValidationGuidance::for_readiness_outcome(
        report.proof_ready,
        decision.mode,
        decision.decision,
    );
    if report.ready && report.target.is_some() {
        report.agent_guidance.next_action = "review_target_readiness";
        report.agent_guidance.instruction = "The reviewed deployment target closure passed for this exact candidate and accepted target. This target-scoped receipt does not authorize full-repository PR publication or satisfy unrelated deployment targets.";
    } else if report.ready && report.scope == super::repository_profile::LOCAL_GIT_READINESS_SCOPE {
        report.agent_guidance.next_action = "inspect_local_merge_readiness";
        report.agent_guidance.instruction = "The reviewed local contract passed for this exact candidate and canonical local target. Inspect its native proof and retain human integration authority. Forge publication remains unsupported until target equivalence and independent publication authority are established.";
    }
    report.laya_readiness = Some(decision);
    if let Err(error) = final_proof {
        return Err(invalid(format!(
            "STALE_POST_VALIDATION_DECISION: {error:?}"
        )));
    }
    if report.ready && report.proof_ready {
        let target_proof_scope = project.target_scope.as_ref().map(|scope| {
            super::validation_history::TargetProofScope {
                target: scope.target.clone(),
                resolved_targets: scope.resolved_targets.clone(),
            }
        });
        let mut completed = super::validation_history::CompletedReadinessEvidence::from_runtime(
            &invocation,
            report.scope,
            target_proof_scope,
            &current.identity,
            &initial_governance,
            &trajectory_digest,
            current_profile.plan(),
            &result.evidence,
            report
                .laya_readiness
                .as_ref()
                .ok_or_else(|| invalid("successful readiness lacks a Laya disposition"))?,
            Some(
                super::validation_history::CurrentEvidenceInputs::capture(
                    &project.identity_inputs,
                    &selection,
                )
                .map_err(io::Error::other)?,
            ),
        )
        .map_err(io::Error::other)?;
        if let Some(path) = &result.observed_path
            && path.judgment().process_conformance == super::validation_rules::RuleVerdict::Pass
        {
            completed = completed
                .bind_observed_path(path)
                .map_err(io::Error::other)?;
        }
        let rules = within_terminal_budget(&budget, || {
            super::validation_rules::evaluate_terminal_rules(
                &options.root,
                &completed,
                &current.identity,
                &initial_governance,
                &trajectory_digest,
                &budget,
            )
            .map_err(io::Error::other)
        })?;
        write_new(
            &directory.join("terminal-rules.json"),
            &serde_json::to_vec_pretty(&rules).map_err(io::Error::other)?,
        )?;
        if rules.has_blocking_failures() || rules.has_unverifiable_mandatory() {
            return Err(invalid(format!(
                "TERMINAL_VALIDATION_RULES_FAILED: {:?}",
                rules.results
            )));
        }
        budget.remaining()?;
        write_new(
            &directory.join(super::validation_history::PROOF_FILE),
            &serde_json::to_vec_pretty(&completed).map_err(io::Error::other)?,
        )?;
        report.completed_evidence = Some(completed);
    }
    let verdict_bytes = serde_json::to_vec_pretty(report).map_err(io::Error::other)?;
    // A receipt describes completed proof; it is never imported as authority.
    // Publish verdict and receipt together outside the frozen candidate.
    if report.ready && !selection.policy.uses_remote_preflight() {
        let mut receipt = serde_json::json!({
            "schema_version": "1.0.0",
            "kind": "native_readiness_receipt",
            "status": "ok",
            "scope": report.scope,
            "invocation_id": invocation,
            "material": current.identity,
            "governance_digest": initial_governance,
            "trajectory_digest": trajectory_digest,
            "proof_plan_digest": current_profile.plan().digest().map_err(io::Error::other)?,
            "evidence_digest": evidence::digest(&result.evidence).map_err(io::Error::other)?,
            "observed_path": report.observed_path,
            "laya_readiness_digest": evidence::digest(&report.laya_readiness).map_err(io::Error::other)?,
        });
        if let Some(target_scope) = &project.target_scope {
            receipt["target"] = serde_json::Value::String(target_scope.target.clone());
            receipt["resolved_targets"] =
                serde_json::to_value(&target_scope.resolved_targets).map_err(io::Error::other)?;
        }
        if let Some(dual_root) = &project.dual_root_verification
            && !dual_root.contract_transitions.is_empty()
        {
            receipt["dual_root_contract_transitions"] =
                serde_json::to_value(&dual_root.contract_transitions).map_err(io::Error::other)?;
        }
        receipt["receipt_hash"] = evidence::digest(&receipt).map_err(io::Error::other)?.into();
        write_native_completion(
            &directory,
            &verdict_bytes,
            &serde_json::to_vec_pretty(&receipt).map_err(io::Error::other)?,
            &budget,
            write_new,
        )?;
    } else if report.ready {
        write_ready_verdict(&directory, &verdict_bytes, &budget)?;
    } else {
        write_new(&directory.join("verdict.json"), &verdict_bytes)?;
    }
    Ok(())
}

/// Verify that an exported native readiness receipt matches the expected
/// candidate commit and scope (full-repository vs a specific deployment target).
/// Target-scoped receipts never satisfy full-repository readiness or another target.
pub fn verify_native_receipt_scope(
    receipt: &serde_json::Value,
    expected_candidate_sha: &str,
    expected_target: Option<&str>,
) -> io::Result<()> {
    let mut object = receipt
        .as_object()
        .cloned()
        .ok_or_else(|| invalid("native receipt must be a JSON object"))?;
    let recorded_hash = object
        .remove("receipt_hash")
        .and_then(|value| value.as_str().map(str::to_owned))
        .ok_or_else(|| invalid("native receipt hash is missing"))?;
    let expected_hash =
        evidence::digest(&serde_json::Value::Object(object)).map_err(io::Error::other)?;
    if recorded_hash != expected_hash {
        return Err(invalid("NATIVE_RECEIPT_TAMPERED: receipt_hash mismatch"));
    }
    if receipt.get("kind").and_then(|v| v.as_str()) != Some("native_readiness_receipt")
        || receipt.get("status").and_then(|v| v.as_str()) != Some("ok")
    {
        return Err(invalid("NATIVE_RECEIPT_INVALID: non-ok native receipt"));
    }
    if receipt
        .pointer("/material/head_revision")
        .and_then(|v| v.as_str())
        != Some(expected_candidate_sha)
    {
        return Err(invalid(
            "NATIVE_RECEIPT_CANDIDATE_MISMATCH: receipt candidate SHA differs",
        ));
    }
    let scope = receipt
        .get("scope")
        .and_then(|v| v.as_str())
        .ok_or_else(|| invalid("NATIVE_RECEIPT_SCOPE_MISSING"))?;
    let recorded_target = receipt.get("target").and_then(|v| v.as_str());
    match expected_target {
        None => {
            if recorded_target.is_some()
                || !matches!(
                    scope,
                    super::repository_profile::READINESS_SCOPE | READINESS_SCOPE
                )
            {
                return Err(invalid(
                    "TARGET_RECEIPT_FOR_FULL_REPO: target-scoped or local-git receipt cannot satisfy full-repository PR readiness",
                ));
            }
        }
        Some(target) => {
            if !matches!(
                scope,
                super::repository_profile::TARGET_READINESS_SCOPE
                    | super::repository_profile::LOCAL_GIT_TARGET_READINESS_SCOPE
            ) || recorded_target != Some(target)
                || !receipt
                    .get("resolved_targets")
                    .and_then(|v| v.as_array())
                    .is_some_and(|items| items.iter().any(|item| item.as_str() == Some(target)))
            {
                return Err(invalid(format!(
                    "TARGET_RECEIPT_MISMATCH: receipt does not cover deployment target {target:?}"
                )));
            }
        }
    }
    Ok(())
}

/// Verify that every retired verifier path in `transitions` exists as a regular
/// non-symlink file inside `root` with an exact SHA-256 matching its approved
/// `candidate_sha256` digest, preventing TOCTOU or post-approval edits (#2818).
fn verify_retired_verifiers_on_disk(
    root: &Path,
    transitions: &[super::repository_profile::transition_approval::VerifiedContractTransition],
) -> io::Result<()> {
    for transition in transitions {
        for entry in &transition.retired_verifiers {
            if super::repository_profile::transition_approval::is_forbidden_contract_transition_path(
                &entry.path,
            ) {
                return Err(invalid(format!(
                    "ACCEPTED_BASE_VERIFIER_FAILED: CONTRACT_TRANSITION_FORBIDDEN_PATH: '{}'",
                    entry.path
                )));
            }
            let full = root.join(&entry.path);
            let meta = fs::symlink_metadata(&full).map_err(|err| {
                invalid(format!(
                    "ACCEPTED_BASE_VERIFIER_FAILED: CONTRACT_TRANSITION_CANDIDATE_PATH_MISSING: '{}' ({err})",
                    entry.path
                ))
            })?;
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(invalid(format!(
                    "ACCEPTED_BASE_VERIFIER_FAILED: CONTRACT_TRANSITION_NON_REGULAR_FILE: '{}'",
                    entry.path
                )));
            }
            let mut opts = fs::OpenOptions::new();
            opts.read(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
            }
            let mut file = opts.open(&full)?;
            if !file.metadata()?.is_file() {
                return Err(invalid(format!(
                    "ACCEPTED_BASE_VERIFIER_FAILED: CONTRACT_TRANSITION_NON_REGULAR_FILE: '{}'",
                    entry.path
                )));
            }
            let mut hasher = Sha256::new();
            let mut buf = [0u8; 65536];
            loop {
                let n = file.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
            }
            let actual = format!("sha256:{:x}", hasher.finalize());
            if actual != entry.candidate_sha256 {
                return Err(invalid(format!(
                    "ACCEPTED_BASE_VERIFIER_FAILED: CONTRACT_TRANSITION_DIGEST_MISMATCH: candidate replacement '{}' sha256 '{}' != approved '{}'",
                    entry.path, actual, entry.candidate_sha256
                )));
            }
        }
    }
    Ok(())
}

/// Execute Pass 1 (accepted-base verifier overlay against frozen candidate tree)
/// whenever Layer B detected changes in the accepted command verifier closure
/// (#2294, #1949, #2818). Fails closed with `ACCEPTED_BASE_VERIFIER_FAILED` if any
/// accepted command fails against the candidate tree. Only exact paths bound to
/// an independently verified owner-authorized contract transition are excluded
/// from the Pass 1 overlay; all unlisted modified verifiers and `package.json`
/// scripts remain overlaid, and Pass 2 still runs 100% of required proof commands.
fn execute_dual_root_base_verifiers(
    project: &CurrentProject,
    selection: &ExecutionSelection,
    identity: &evidence::MaterialIdentity,
    evidence_directory: &Path,
    budget: &RuntimeBudget<'_>,
    dual_root: &DualRootBaseVerification,
) -> io::Result<()> {
    if !dual_root.contract_transitions.is_empty() {
        verify_retired_verifiers_on_disk(
            &project.identity_inputs.root,
            &dual_root.contract_transitions,
        )?;
    }
    if !dual_root.contract_transitions.is_empty()
        || !dual_root.rejected_contract_transitions.is_empty()
    {
        let transition_evidence = serde_json::json!({
            "schema_version": "1.0.0",
            "schema": "decapod.dual-root-contract-transition-evidence.v1",
            "accepted_base_sha": dual_root.accepted_base_sha,
            "original_base_verifier_paths": dual_root.original_base_verifier_paths,
            "retired_verifier_paths": dual_root.retired_verifier_paths,
            "retained_overlay_paths": dual_root.base_verifier_paths,
            "overlay_package_json_scripts": dual_root.overlay_package_json_scripts,
            "applied_transitions": dual_root.contract_transitions,
            "rejected_transitions": dual_root.rejected_contract_transitions,
        });
        write_new(
            &evidence_directory.join("dual-root-contract-transition.json"),
            &serde_json::to_vec_pretty(&transition_evidence).map_err(io::Error::other)?,
        )?;
    }
    if dual_root.base_verifier_paths.is_empty() && !dual_root.overlay_package_json_scripts {
        // Every changed verifier path was explicitly retired by an independently
        // verified owner-authorized contract transition, and package.json scripts
        // are unchanged. Pass 2 still executes 100% of required proof commands
        // against the frozen candidate snapshot containing the replacement verifier.
        return Ok(());
    }

    let limits = native_proof::snapshot::SnapshotLimits {
        timeout: budget.remaining()?,
        max_snapshot_bytes: 4 * 1024 * 1024 * 1024,
        max_files: 200_000,
        max_io_bytes: 32 * 1024 * 1024 * 1024,
        git_output_limit: budget.max_output_bytes,
    };
    let pass1_snapshot = native_proof::snapshot::prepare_snapshot(
        &project.identity_inputs,
        &native_proof::snapshot::SnapshotReview::frozen(identity, BTreeSet::new()),
        limits,
        evidence_directory,
        budget.cancel,
    )?;
    if !dual_root.contract_transitions.is_empty() {
        verify_retired_verifiers_on_disk(pass1_snapshot.root(), &dual_root.contract_transitions)?;
    }
    native_proof::snapshot::overlay_accepted_base_verifiers(
        &pass1_snapshot,
        &project.identity_inputs,
        &dual_root.accepted_base_sha,
        &dual_root.base_verifier_paths,
        &dual_root.exclude_candidate_only_paths,
        dual_root.overlay_package_json_scripts,
        limits,
        budget.cancel,
    )?;

    for (number, accepted_cmd) in dual_root.accepted_commands.iter().enumerate() {
        budget.remaining()?;
        let found = selection
            .native_invocations
            .iter()
            .find(|(key, _)| key.job == accepted_cmd.name);
        let Some((key, base_invocation)) = found else {
            if project.target_scope.is_some() {
                continue;
            }
            return Err(invalid(format!(
                "ACCEPTED_BASE_VERIFIER_FAILED: accepted command '{}' is missing from execution selection",
                accepted_cmd.name
            )));
        };
        let mut invocation = base_invocation.clone();
        if let Some(acc_timeout_ms) = dual_root
            .accepted_contract
            .as_ref()
            .and_then(|c| c.executions.get(&accepted_cmd.name))
            .map(|e| e.timeout_seconds.saturating_mul(1000))
        {
            invocation.timeout_ms = invocation.timeout_ms.min(acc_timeout_ms);
        }
        let scratch = private_tempdir(evidence_directory, "dual-root-base-scratch-")?;
        if invocation.capabilities
            == native_proof::ReviewedCapabilities::RepositoryDeclaredLocalCheck
        {
            fs::create_dir(scratch.path().join("home"))?;
        }
        let diag = native_proof::capture_diagnostic(
            &invocation,
            &project.identity_inputs,
            &pass1_snapshot,
            &scratch,
            SuiteLimits {
                timeout: budget.remaining()?,
                max_checks: 1024,
                max_hashed_bytes: 32 * 1024 * 1024 * 1024,
                max_output_bytes: budget.max_output_bytes,
                git_output_limit: budget.max_output_bytes,
            },
            budget.cancel,
        )?;
        write_new(
            &evidence_directory.join(format!("dual-root-base-{number}.stdout")),
            &diag.capture.output.stdout,
        )?;
        write_new(
            &evidence_directory.join(format!("dual-root-base-{number}.stderr")),
            &diag.capture.output.stderr,
        )?;
        let termination = match diag.capture.termination {
            Termination::Exited => "exited",
            Termination::TimedOut => "timed_out",
            Termination::Cancelled => "cancelled",
            Termination::OutputLimit => "output_limit",
        };
        let metadata = serde_json::json!({
            "schema_version": "1.0.0",
            "pass": "accepted_base_verifier_overlay",
            "check": key,
            "accepted_base_sha": dual_root.accepted_base_sha,
            "overlaid_paths": dual_root.base_verifier_paths,
            "excluded_candidate_only_paths": dual_root.exclude_candidate_only_paths,
            "retired_verifier_paths": dual_root.retired_verifier_paths,
            "overlay_package_json_scripts": dual_root.overlay_package_json_scripts,
            "contract_transitions": dual_root.contract_transitions,
            "rejected_contract_transitions": dual_root.rejected_contract_transitions,
            "exit_code": diag.capture.output.status.code(),
            "termination": termination,
            "error": diag.error,
            "stdout": format!("dual-root-base-{number}.stdout"),
            "stderr": format!("dual-root-base-{number}.stderr"),
        });
        write_new(
            &evidence_directory.join(format!("dual-root-base-{number}.diagnostic.json")),
            &serde_json::to_vec_pretty(&metadata).map_err(io::Error::other)?,
        )?;
        let passed = diag.capture.termination == Termination::Exited
            && diag.capture.output.status.success()
            && diag.error.is_none();
        if !passed {
            let rejected_note = if dual_root.rejected_contract_transitions.is_empty() {
                String::new()
            } else {
                format!(
                    ", rejected_contract_transitions={:?}",
                    dual_root.rejected_contract_transitions
                )
            };
            // #2915: bounded, fail-closed parity diagnostic. Re-run the same
            // accepted verifier against the reconstructed, unmodified accepted
            // base tree. This only classifies the failure; it never waives it.
            let parity = diagnose_accepted_base_parity(
                project,
                identity,
                evidence_directory,
                budget,
                dual_root,
                &invocation,
                number,
            );
            let classification = classify_dual_root_pass1_failure(parity);
            return Err(invalid(format_dual_root_pass1_failure(
                classification,
                &accepted_cmd.name,
                &dual_root.accepted_base_sha,
                diag.capture.output.status.code(),
                &format!("{:?}", diag.capture.termination),
                &dual_root.base_verifier_paths,
                dual_root.overlay_package_json_scripts,
                &rejected_note,
            )));
        }
    }
    Ok(())
}

/// Outcome of re-running a failed Pass 1 accepted verifier against the
/// unmodified accepted base tree (#2915).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcceptedBaseParity {
    /// The unmodified accepted base passed the same verifier.
    BasePassed,
    /// The unmodified accepted base failed the same verifier.
    BaseFailed,
    /// The parity run could not be completed (budget, unsupported tree objects,
    /// snapshot error). Never upgrades confidence.
    Inconclusive,
}

/// Typed classification of a dual-root Pass 1 failure (#2915). Every variant
/// remains a publication blocker; classification only improves the diagnosis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DualRootPass1Failure {
    /// The accepted base passes but the candidate fails the accepted verifier:
    /// a genuine candidate regression or verifier weakening.
    CandidateRegression,
    /// The accepted base itself fails the same verifier, so no candidate can
    /// pass Pass 1 until the accepted base is repaired by legitimate authority.
    BrokenOnAcceptedBase,
    /// Parity could not be established; treated as a candidate failure.
    ParityInconclusive,
}

impl DualRootPass1Failure {
    pub fn code(self) -> &'static str {
        match self {
            DualRootPass1Failure::CandidateRegression
            | DualRootPass1Failure::ParityInconclusive => "ACCEPTED_BASE_VERIFIER_FAILED",
            DualRootPass1Failure::BrokenOnAcceptedBase => "BASE_VERIFIER_BROKEN_ON_ACCEPTED_BASE",
        }
    }
}

pub fn classify_dual_root_pass1_failure(parity: AcceptedBaseParity) -> DualRootPass1Failure {
    match parity {
        AcceptedBaseParity::BasePassed => DualRootPass1Failure::CandidateRegression,
        AcceptedBaseParity::BaseFailed => DualRootPass1Failure::BrokenOnAcceptedBase,
        AcceptedBaseParity::Inconclusive => DualRootPass1Failure::ParityInconclusive,
    }
}

/// Format the fail-closed Pass 1 error. The message always keeps the
/// `ACCEPTED_BASE_VERIFIER_FAILED` prefix so existing repair guidance and
/// blocker routing stay intact; a broken base adds the typed subcode.
#[allow(clippy::too_many_arguments)]
pub fn format_dual_root_pass1_failure(
    classification: DualRootPass1Failure,
    command: &str,
    accepted_base_sha: &str,
    exit_code: Option<i32>,
    termination: &str,
    overlaid_paths: &BTreeSet<String>,
    overlay_package_json_scripts: bool,
    rejected_note: &str,
) -> String {
    match classification {
        DualRootPass1Failure::BrokenOnAcceptedBase => format!(
            "ACCEPTED_BASE_VERIFIER_FAILED: BASE_VERIFIER_BROKEN_ON_ACCEPTED_BASE: accepted base verifier '{command}' fails identically on the unmodified accepted base {accepted_base_sha} (candidate exit={exit_code:?}, termination={termination}, overlaid_paths={overlaid_paths:?}, overlay_package_json_scripts={overlay_package_json_scripts}{rejected_note}). The gate remains closed: repair the accepted base through its legitimate owner or authority, then re-merge it into this candidate and rerun `decapod validate`."
        ),
        DualRootPass1Failure::CandidateRegression | DualRootPass1Failure::ParityInconclusive => {
            let parity = if classification == DualRootPass1Failure::CandidateRegression {
                "passed"
            } else {
                "inconclusive"
            };
            format!(
                "ACCEPTED_BASE_VERIFIER_FAILED: accepted base verifier '{command}' failed against candidate tree (exit={exit_code:?}, termination={termination}, overlaid_paths={overlaid_paths:?}, overlay_package_json_scripts={overlay_package_json_scripts}{rejected_note}, accepted_base_parity={parity})"
            )
        }
    }
}

/// Re-run one accepted verifier against a fresh snapshot whose every divergent
/// path is overlaid from the accepted base, reconstructing the unmodified base
/// tree. Any error yields `Inconclusive`; this never mutates source state.
fn diagnose_accepted_base_parity(
    project: &CurrentProject,
    identity: &evidence::MaterialIdentity,
    evidence_directory: &Path,
    budget: &RuntimeBudget<'_>,
    dual_root: &DualRootBaseVerification,
    invocation: &Invocation,
    number: usize,
) -> AcceptedBaseParity {
    let run = || -> io::Result<bool> {
        let limits = native_proof::snapshot::SnapshotLimits {
            timeout: budget.remaining()?,
            max_snapshot_bytes: 4 * 1024 * 1024 * 1024,
            max_files: 200_000,
            max_io_bytes: 32 * 1024 * 1024 * 1024,
            git_output_limit: budget.max_output_bytes,
        };
        let snapshot = native_proof::snapshot::prepare_snapshot(
            &project.identity_inputs,
            &native_proof::snapshot::SnapshotReview::frozen(identity, BTreeSet::new()),
            limits,
            evidence_directory,
            budget.cancel,
        )?;
        let divergent = native_proof::snapshot::accepted_base_divergent_paths(
            &snapshot,
            &project.identity_inputs,
            &dual_root.accepted_base_sha,
            limits,
            budget.cancel,
        )?;
        native_proof::snapshot::overlay_accepted_base_verifiers(
            &snapshot,
            &project.identity_inputs,
            &dual_root.accepted_base_sha,
            &divergent,
            &BTreeSet::new(),
            false,
            limits,
            budget.cancel,
        )?;
        let scratch = private_tempdir(evidence_directory, "dual-root-parity-scratch-")?;
        if invocation.capabilities
            == native_proof::ReviewedCapabilities::RepositoryDeclaredLocalCheck
        {
            fs::create_dir(scratch.path().join("home"))?;
        }
        let diag = native_proof::capture_diagnostic(
            invocation,
            &project.identity_inputs,
            &snapshot,
            &scratch,
            SuiteLimits {
                timeout: budget.remaining()?,
                max_checks: 1024,
                max_hashed_bytes: 32 * 1024 * 1024 * 1024,
                max_output_bytes: budget.max_output_bytes,
                git_output_limit: budget.max_output_bytes,
            },
            budget.cancel,
        )?;
        write_new(
            &evidence_directory.join(format!(
                "dual-root-base-{number}.accepted-base-parity.stdout"
            )),
            &diag.capture.output.stdout,
        )?;
        write_new(
            &evidence_directory.join(format!(
                "dual-root-base-{number}.accepted-base-parity.stderr"
            )),
            &diag.capture.output.stderr,
        )?;
        if diag.capture.termination != Termination::Exited {
            // A timeout or cancellation on the base is not proof that it is broken.
            return Err(invalid("accepted-base parity run did not exit normally"));
        }
        Ok(!(diag.capture.output.status.success() && diag.error.is_none()))
    };
    let parity = match run() {
        Ok(true) => AcceptedBaseParity::BaseFailed,
        Ok(false) => AcceptedBaseParity::BasePassed,
        Err(_) => AcceptedBaseParity::Inconclusive,
    };
    let record = serde_json::json!({
        "schema_version": "1.0.0",
        "pass": "accepted_base_parity",
        "accepted_base_sha": dual_root.accepted_base_sha,
        "parity": format!("{parity:?}"),
        "classification": classify_dual_root_pass1_failure(parity).code(),
    });
    if let Ok(bytes) = serde_json::to_vec_pretty(&record) {
        let _ = write_new(
            &evidence_directory.join(format!("dual-root-base-{number}.accepted-base-parity.json")),
            &bytes,
        );
    }
    parity
}

/// Concrete execution for a complete reviewed native selection. Missing adapters
/// fail during selection before this runs; one Linux process cannot supply Mac
/// evidence. The snapshots and scratch are owned, source refs remain untouched.
pub fn execute_native(
    project: &CurrentProject,
    selection: &ExecutionSelection,
    plan: &evidence::ExpectedPlan,
    identity: &evidence::MaterialIdentity,
    evidence_directory: &Path,
    budget: &RuntimeBudget<'_>,
) -> io::Result<ExecutedSuite> {
    if selection.policy.uses_remote_preflight() {
        return Err(invalid("remote policy cannot use native-only execution"));
    }
    // Layer B Pass 1: when verifier scripts or invoked package.json scripts changed,
    // verify the candidate tree against the accepted base verifier overlay first so
    // circular verifier weakening cannot pass broken code.
    if let Some(dual_root) = &project.dual_root_verification {
        execute_dual_root_base_verifiers(
            project,
            selection,
            identity,
            evidence_directory,
            budget,
            dual_root,
        )?;
    }
    let limits = native_proof::snapshot::SnapshotLimits {
        timeout: budget.remaining()?,
        max_snapshot_bytes: 4 * 1024 * 1024 * 1024,
        max_files: 200_000,
        max_io_bytes: 32 * 1024 * 1024 * 1024,
        git_output_limit: budget.max_output_bytes,
    };
    let snapshot = native_proof::snapshot::prepare_snapshot(
        &project.identity_inputs,
        &native_proof::snapshot::SnapshotReview::frozen(identity, BTreeSet::new()),
        limits,
        evidence_directory,
        budget.cancel,
    )?;
    let run = native_proof::run_native(
        plan,
        &selection.native_invocations,
        &project.identity_inputs,
        &project.facts,
        SuiteLimits {
            timeout: budget.remaining()?,
            max_checks: 1024,
            max_hashed_bytes: 32 * 1024 * 1024 * 1024,
            max_output_bytes: budget.max_output_bytes,
            git_output_limit: budget.max_output_bytes,
        },
        &snapshot,
        budget.cancel,
    )?;
    for (number, diagnostic) in run.diagnostics.iter().enumerate() {
        write_new(
            &evidence_directory.join(format!("native-{number}.stdout")),
            &diagnostic.stdout,
        )?;
        write_new(
            &evidence_directory.join(format!("native-{number}.stderr")),
            &diagnostic.stderr,
        )?;
        write_new(
            &evidence_directory.join(format!("native-{number}.steps.json")),
            &serde_json::to_vec_pretty(&diagnostic.steps).map_err(io::Error::other)?,
        )?;
        // Diagnostic files are private recovery aids, not proof authority. Bind
        // each numbered capture to its actual check and preserve failures that
        // are not present in either process stream (for example cleanup errors).
        let termination = match diagnostic.termination {
            Termination::Exited => "exited",
            Termination::TimedOut => "timed_out",
            Termination::Cancelled => "cancelled",
            Termination::OutputLimit => "output_limit",
        };
        let metadata = serde_json::json!({
            "schema_version": "1.0.0",
            "check": diagnostic.key,
            "duration_ms": diagnostic.duration.as_millis(),
            "termination": termination,
            "error": diagnostic.error,
            "stdout": format!("native-{number}.stdout"),
            "stderr": format!("native-{number}.stderr"),
            "steps": format!("native-{number}.steps.json"),
        });
        write_new(
            &evidence_directory.join(format!("native-{number}.diagnostic.json")),
            &serde_json::to_vec_pretty(&metadata).map_err(io::Error::other)?,
        )?;
    }
    Ok(ExecutedSuite {
        observed_path: None,
        evidence: run.evidence,
        failure: run.failure,
    })
}

fn begin_native_path(
    project: &CurrentProject,
    identity: &evidence::MaterialIdentity,
    plan: &evidence::ExpectedPlan,
    directory: &Path,
) -> io::Result<Option<super::trajectory::path::ObservedPath>> {
    let Some(policy) = &project.configuration.observed_path else {
        return Ok(None);
    };
    let run = directory
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("OBSERVED_PATH_NOT_PROVEN: missing runtime evidence identity"))?;
    match super::trajectory::path::capture(
        &project.identity_inputs.root,
        identity,
        run,
        &plan.digest().map_err(io::Error::other)?,
    ) {
        Ok(binding) => Ok(Some(super::trajectory::path::ObservedPath::new(binding))),
        Err(_) if !policy.required => Ok(None),
        Err(error) => Err(invalid(format!(
            "OBSERVED_PATH_NOT_PROVEN: current native custody is unavailable: {error}"
        ))),
    }
}

fn finish_native_path(
    project: &CurrentProject,
    identity: &evidence::MaterialIdentity,
    plan: &evidence::ExpectedPlan,
    directory: &Path,
    path: Option<super::trajectory::path::ObservedPath>,
    result: &mut ExecutedSuite,
) -> io::Result<()> {
    let Some(observed) = path else { return Ok(()) };
    let required = project
        .configuration
        .observed_path
        .as_ref()
        .is_some_and(|p| p.required);
    let run = directory
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("OBSERVED_PATH_NOT_PROVEN: missing runtime evidence identity"))?;
    result.observed_path = match super::trajectory::path::capture(
        &project.identity_inputs.root,
        identity,
        run,
        &plan.digest().map_err(io::Error::other)?,
    ) {
        Ok(current) => Some(observed.completed(&result.evidence, current, required)?),
        Err(error) => Some(observed.lost(required, error.to_string())),
    };
    Ok(())
}

/// A finite inventory report for hosts without the complete execution adapters.
/// This is an actionable fail-closed default, never a partial readiness route.
pub fn missing_adapters(project: &CurrentProject) -> Vec<Blocker> {
    project.catalog.obligations().iter().map(|obligation| {
        let detail = match obligation.role {
            InvocationRole::DerivedRelease => "wire real derivative generation, every configured target, package/archive/artifact verification and measured toolchains",
            InvocationRole::CandidateBuild => "build the current candidate and measure the produced executable/package bytes",
            InvocationRole::ProjectPrerequisites => "execute the reviewed source project-check instance; an outer/legacy receipt is not execution evidence",
            _ if project.configuration.uses_remote_preflight() => "authenticate this exact source-provider job/matrix and measure actual execution toolchain/log/artifact inputs",
            _ => "supply the exact reviewed native equivalent, including required platform and complete measured toolchain closure",
        };
        Blocker::missing(obligation.key.clone(), detail)
    }).collect()
}

/// A reviewed local tool installation, not user JSON. The host must inventory
/// the full compiler/linker/runtime closure and isolate Cargo home/cache from
/// credentials. Files are measured again around execution. No installation or
/// ambient tool lookup is performed by this adapter.
pub struct ReviewedNativeTools {
    pub programs: BTreeMap<String, PathBuf>,
    pub closure: BTreeMap<String, PathBuf>,
    pub environment: BTreeMap<String, native_proof::Value>,
}

/// Select a real finite direct-command source adapter. Docker, foreign-platform
/// and workflow-owned obligations without reviewed adapters remain explicit errors.
pub fn source_invocation(
    check_id: &str,
    facts: &ApplicabilityFacts,
    tools: &ReviewedNativeTools,
    timeout: Duration,
    output_limit: usize,
) -> io::Result<Invocation> {
    let paths: Vec<_> = facts.changed_paths.iter().cloned().collect();
    let mut following_commands = Vec::new();
    let (program, arguments, directory, command_env, platform, purpose, artifacts) = if check_id
        == "candidate-build"
    {
        (
            "cargo",
            vec![
                native_proof::Value::Literal("build".into()),
                native_proof::Value::Literal("--locked".into()),
                native_proof::Value::Literal("--release".into()),
                native_proof::Value::Literal("--bin".into()),
                native_proof::Value::Literal("decapod".into()),
                native_proof::Value::Literal("--target-dir".into()),
                native_proof::Value::ScratchPath("target".into()),
            ],
            PathBuf::from("."),
            Vec::new(),
            native_proof::NativePlatform::current()?,
            native_proof::ExecutionPurpose::CandidateBuild,
            BTreeSet::from(["target/release/decapod".into()]),
        )
    } else {
        let check = source::find_check(check_id)?;
        if !check
            .platform
            .matches(std::env::consts::OS, std::env::consts::ARCH)
        {
            return Err(invalid(format!(
                "MISSING_NATIVE_PLATFORM: {} requires {}",
                check_id,
                check.platform.name()
            )));
        }
        let commands = source::commands(check, &paths)?;
        if commands.is_empty()
            || commands.len() > 64
            || commands
                .iter()
                .any(|command| !matches!(command.program, "cargo" | "mdbook"))
        {
            return Err(invalid(format!(
                "MISSING_NATIVE_SEQUENCE_ADAPTER: {check_id}"
            )));
        }
        for capability in check.capabilities {
            if let Some(version) = capability.strip_prefix("rustc:") {
                let resolution = tools.closure.get("resolution:rustc-version")
                        .ok_or_else(|| invalid("MISSING_NATIVE_RUST_RESOLUTION: perform authenticated local tool preparation first"))?;
                let bytes = fs::read(resolution)?;
                if bytes.len() > 64 * 1024
                    || !String::from_utf8_lossy(&bytes).starts_with(&format!("rustc {version} "))
                {
                    return Err(invalid(format!(
                        "NATIVE_RUST_VERSION_MISMATCH: source contract requires {version}"
                    )));
                }
            }
            if capability.starts_with("mdbook:") {
                return Err(invalid(
                    "MISSING_NATIVE_MDBOOK_RESOLUTION: independently measure the declared mdbook version before execution",
                ));
            }
            if !capability.contains(':') && !tools.programs.contains_key(*capability) {
                return Err(invalid(format!("MISSING_NATIVE_TOOL: {capability}")));
            }
            if let Some(target) = capability.strip_prefix("rust-target:")
                && !tools
                    .closure
                    .keys()
                    .any(|key| key.starts_with(&format!("rust-target:{target}:")))
            {
                return Err(invalid(format!("MISSING_NATIVE_TARGET: {target}")));
            }
        }
        let command = &commands[0];
        following_commands.extend_from_slice(&commands[1..]);
        (
            command.program,
            command
                .args
                .iter()
                .map(|s| native_proof::Value::Literal((*s).into()))
                .collect(),
            PathBuf::from(command.cwd),
            command.env.clone(),
            native_proof::NativePlatform::current()?,
            native_proof::ExecutionPurpose::SourceCheck,
            BTreeSet::new(),
        )
    };
    let executable = tools
        .programs
        .get(program)
        .ok_or_else(|| invalid(format!("MISSING_NATIVE_TOOL: {program}")))?
        .clone();
    let mut toolchain_files = tools.closure.clone();
    for (name, executable) in &tools.programs {
        toolchain_files.insert(format!("tool:{name}"), executable.clone());
    }
    if !tools.programs.contains_key("rustc") || tools.closure.is_empty() {
        return Err(invalid(
            "MISSING_NATIVE_TOOLCHAIN_CLOSURE: compiler/linker/runtime inputs must be reviewed and measured",
        ));
    }
    let mut environment = tools.environment.clone();
    for (key, value) in command_env {
        if let Some(value) = value {
            environment.insert(key.into(), native_proof::Value::Literal(value.into()));
        } else {
            environment.remove(key);
        }
    }
    // Every Cargo check writes output only to owned scratch, including native
    // candidate builds. The reviewed tool environment supplies isolated caches.
    environment.insert(
        "CARGO_TARGET_DIR".into(),
        native_proof::Value::ScratchPath("target".into()),
    );
    environment.insert(
        "RUSTC".into(),
        native_proof::Value::Literal(tools.programs["rustc"].to_string_lossy().into_owned()),
    );
    let mut following = Vec::new();
    for command in following_commands {
        let mut step_environment = tools.environment.clone();
        for (key, value) in command.env {
            if let Some(value) = value {
                step_environment.insert(key.into(), native_proof::Value::Literal(value.into()));
            } else {
                step_environment.remove(key);
            }
        }
        for key in ["CARGO_TARGET_DIR", "RUSTC"] {
            step_environment.insert(key.into(), environment[key].clone());
        }
        following.push(native_proof::InvocationStep {
            program: tools
                .programs
                .get(command.program)
                .ok_or_else(|| invalid(format!("MISSING_NATIVE_TOOL: {}", command.program)))?
                .clone(),
            arguments: command
                .args
                .into_iter()
                .map(|argument| native_proof::Value::Literal(argument.into()))
                .collect(),
            directory: command.cwd.into(),
            environment: step_environment,
        });
    }
    Ok(Invocation {
        platform,
        program: executable,
        toolchain_files,
        arguments,
        directory,
        environment,
        purpose,
        capabilities: native_proof::ReviewedCapabilities::LocalCheckWithOwnedScratch,
        timeout_ms: timeout
            .as_millis()
            .try_into()
            .map_err(|_| invalid("native timeout overflow"))?,
        output_limit,
        artifacts,
        following,
    })
}

#[derive(Debug, Serialize)]
pub struct NativeSliceCheck {
    pub check: String,
    pub exit_code: Option<i32>,
    pub termination: String,
    pub invocation_digest: String,
    pub measured_toolchain_digest: String,
    pub output_digest: String,
    pub artifact_digest: Option<String>,
    pub execution_error: Option<String>,
}
#[derive(Debug, Serialize)]
pub struct NativeSliceReport {
    /// Always false. A useful partial execution is not whole PR readiness.
    pub ready: bool,
    pub checks: Vec<NativeSliceCheck>,
    pub blockers: Vec<Blocker>,
}
/// Useful partial execution when the full matrix is unavailable. This is never
/// returned as `ExecutedSuite`; it cannot satisfy the public readiness gate.
/// The owned snapshot executes actual current source. The caller must authorize
/// every invocation using the existing external_action gate in `authorize`.
#[allow(clippy::too_many_arguments)]
pub fn run_native_source_slice(
    inputs: &IdentityInputs,
    facts: &ApplicabilityFacts,
    check_ids: &[String],
    tools: &ReviewedNativeTools,
    external_directory: &Path,
    limits: SuiteLimits,
    cancel: &Cancellation,
    authorize: &mut dyn FnMut(&Invocation) -> io::Result<()>,
) -> io::Result<NativeSliceReport> {
    if check_ids.is_empty() || check_ids.len() > limits.max_checks {
        return Err(invalid("empty or excessive native slice"));
    }
    let deadline = Instant::now() + limits.timeout;
    let remaining = || {
        deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::TimedOut, "native slice deadline exceeded")
            })
    };
    let mut report = NativeSliceReport {
        ready: false,
        checks: Vec::new(),
        blockers: Vec::new(),
    };
    let empty = BTreeMap::new();
    let before = native_proof::capture_current_identity(inputs, &empty, limits, cancel)?;
    let snapshot = native_proof::snapshot::prepare_snapshot(
        inputs,
        &native_proof::snapshot::SnapshotReview::frozen(&before, BTreeSet::new()),
        native_proof::snapshot::SnapshotLimits {
            timeout: remaining()?,
            max_snapshot_bytes: limits.max_hashed_bytes,
            max_files: 200_000,
            max_io_bytes: limits.max_hashed_bytes,
            git_output_limit: limits.git_output_limit,
        },
        external_directory,
        cancel,
    )?;
    for (index, id) in check_ids.iter().enumerate() {
        let invocation =
            match source_invocation(id, facts, tools, remaining()?, limits.max_output_bytes) {
                Ok(invocation) => invocation,
                Err(error) => {
                    report.blockers.push(Blocker::new(
                        "UNSUPPORTED_NATIVE_SLICE",
                        format!("{id}: {error}"),
                    ));
                    continue;
                }
            };
        authorize(&invocation)?;
        let scratch = private_tempdir(external_directory, "native-slice-")?;
        // Diagnostic slices share the full runner's command execution and
        // validation. They cannot silently execute only a sequence's first step.
        let diagnostic = native_proof::capture_diagnostic(
            &invocation,
            inputs,
            &snapshot,
            &scratch,
            SuiteLimits {
                timeout: remaining()?,
                ..limits
            },
            cancel,
        )?;
        let capture = diagnostic.capture;
        write_new(
            &external_directory.join(format!("slice-{index}.stdout")),
            &capture.output.stdout,
        )?;
        write_new(
            &external_directory.join(format!("slice-{index}.stderr")),
            &capture.output.stderr,
        )?;
        write_new(
            &external_directory.join(format!("slice-{index}.steps.json")),
            &serde_json::to_vec_pretty(&diagnostic.steps).map_err(io::Error::other)?,
        )?;
        let mut artifact_hashes = BTreeMap::new();
        if capture.output.status.success() && capture.termination == Termination::Exited {
            for artifact in &invocation.artifacts {
                let path = scratch.path().join(artifact);
                if !path.is_file()
                    || fs::symlink_metadata(&path)?.file_type().is_symlink()
                    || path.metadata()?.len() == 0
                {
                    return Err(invalid("candidate artifact missing/empty/unsafe"));
                }
                artifact_hashes.insert(artifact, native_proof::executable_digest(&path)?);
            }
        }
        if !capture.output.status.success()
            || capture.termination != Termination::Exited
            || diagnostic.error.is_some()
        {
            report
                .blockers
                .push(Blocker::new("NATIVE_SLICE_FAILED", id.clone()));
        }
        report.checks.push(NativeSliceCheck {
            check: id.clone(),
            exit_code: capture.output.status.code(),
            termination: format!("{:?}", capture.termination),
            invocation_digest: invocation.digest()?,
            measured_toolchain_digest: diagnostic.toolchain_digest,
            output_digest: evidence::digest(&(
                &capture.output.stdout,
                &capture.output.stderr,
                &diagnostic.steps,
            ))
            .map_err(io::Error::other)?,
            artifact_digest: if artifact_hashes.is_empty() {
                None
            } else {
                Some(evidence::digest(&artifact_hashes).map_err(io::Error::other)?)
            },
            execution_error: diagnostic.error,
        });
    }
    let after = native_proof::capture_current_identity(
        inputs,
        &empty,
        SuiteLimits {
            timeout: remaining()?,
            ..limits
        },
        cancel,
    )?;
    if before != after {
        return Err(invalid("SOURCE_CHANGED_DURING_NATIVE_SLICE"));
    }
    report.blockers.push(Blocker::new(
        "PARTIAL_NATIVE_PROOF",
        "whole source-provider matrix, derived release and final readiness remain required",
    ));
    Ok(report)
}

/// Requests presented to the existing external-action authorization boundary.
/// This enum does not grant authority or persist an authorization decision.
pub enum NativeAction<'a> {
    ToolProbe {
        program: &'a Path,
        arguments: &'a [String],
    },
    TargetRead {
        program: &'a Path,
        remote_url: &'a str,
        full_ref: &'a str,
    },
    SourceCheck {
        invocation: &'a Invocation,
    },
    RepositoryCheck {
        invocation: &'a Invocation,
        seal: &'a repository_host::AuthorizedRepositoryProof,
    },
}
type PrerequisiteCallback<'a> =
    Box<dyn FnMut(&RuntimeBudget<'_>) -> io::Result<ProjectPrerequisites> + 'a>;
type NativeAuthorizer<'a> = Box<dyn FnMut(NativeAction<'_>) -> io::Result<()> + 'a>;

/// Concrete safe default for the installed local route. It always retains all
/// unsupported obligations, but runs actual supported source/candidate checks
/// as useful partial evidence. Remote mode is an explicit missing provider host,
/// never silently replaced with a partial native result.
pub struct NativeHost<'a> {
    options: Options,
    tools: ReviewedNativeTools,
    remote_url: String,
    project_check: PrerequisiteCallback<'a>,
    authorize: NativeAuthorizer<'a>,
    partial_evidence: Option<PathBuf>,
    tool_storage: Option<tempfile::TempDir>,
}
impl<'a> NativeHost<'a> {
    pub fn new<P, A>(
        options: Options,
        tools: ReviewedNativeTools,
        remote_url: String,
        project_check: P,
        authorize: A,
    ) -> io::Result<Self>
    where
        P: FnMut(&RuntimeBudget<'_>) -> io::Result<ProjectPrerequisites> + 'a,
        A: FnMut(NativeAction<'_>) -> io::Result<()> + 'a,
    {
        let repository = remote_url
            .strip_prefix("https://github.com/")
            .and_then(|s| s.strip_suffix(".git"))
            .ok_or_else(|| invalid("expected canonical HTTPS GitHub remote"))?;
        let parts: Vec<_> = repository.split('/').collect();
        if parts.len() != 2
            || parts.iter().any(|part| {
                part.is_empty()
                    || part.starts_with('-')
                    || *part == "."
                    || *part == ".."
                    || !part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
            })
            || ![repository, remote_url.as_str()].contains(&options.repository.as_str())
        {
            return Err(invalid(
                "canonical remote differs from independently resolved repository",
            ));
        }
        Ok(Self {
            options,
            tools,
            remote_url,
            project_check: Box::new(project_check),
            authorize: Box::new(authorize),
            partial_evidence: None,
            tool_storage: None,
        })
    }
    #[allow(clippy::too_many_arguments)]
    pub fn discover<P, A>(
        options: Options,
        required_rust_version: &str,
        remote_url: String,
        project_check: P,
        mut authorize: A,
        cancel: &Cancellation,
    ) -> io::Result<Self>
    where
        P: FnMut(&RuntimeBudget<'_>) -> io::Result<ProjectPrerequisites> + 'a,
        A: FnMut(NativeAction<'_>) -> io::Result<()> + 'a,
    {
        let discovered =
            discover_rust_tools(&options, required_rust_version, cancel, &mut authorize)?;
        let mut host = Self::new(
            options,
            discovered.tools,
            remote_url,
            project_check,
            authorize,
        )?;
        host.tool_storage = Some(discovered.storage);
        Ok(host)
    }
    pub fn partial_evidence(&self) -> Option<&Path> {
        self.partial_evidence.as_deref()
    }
    fn source_check_invocation(
        &self,
        id: &str,
        facts: &ApplicabilityFacts,
        budget: &RuntimeBudget<'_>,
    ) -> io::Result<Invocation> {
        budget.remaining()?;
        // Bind the declared policy limit, not wall-clock time remaining at
        // selection. Actual execution is still capped by the original budget.
        // Otherwise a fresh final selection changes its own invocation digest.
        source_invocation(
            id,
            facts,
            &self.tools,
            self.options.timeout,
            budget.max_output_bytes,
        )
    }
}
impl Host for NativeHost<'_> {
    fn authorize_rust_worker(&mut self, action: NativeAction<'_>) -> io::Result<()> {
        (self.authorize)(action)
    }
    fn evidence_directory(&self) -> Option<&Path> {
        self.partial_evidence.as_deref()
    }
    fn project_check(&mut self, budget: &RuntimeBudget<'_>) -> io::Result<ProjectPrerequisites> {
        (self.project_check)(budget)
    }
    fn accepted_target(
        &mut self,
        repository: &str,
        branch: &str,
        budget: &RuntimeBudget<'_>,
    ) -> io::Result<String> {
        if repository != self.options.repository || branch != self.options.base_branch {
            return Err(invalid("target query identity changed"));
        }
        let full_ref = format!("refs/heads/{branch}");
        (self.authorize)(NativeAction::TargetRead {
            program: &self.options.git,
            remote_url: &self.remote_url,
            full_ref: &full_ref,
        })?;
        let scratch = private_tempdir(&self.options.evidence_parent, "accepted-target-")?;
        let mut command = Command::new(&self.options.git);
        command
            .current_dir(scratch.path())
            .env_clear()
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_CEILING_DIRECTORIES", &self.options.evidence_parent)
            .env("GIT_CONFIG_COUNT", "0")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .args([
                "-c",
                "credential.helper=",
                "-c",
                "protocol.allow=never",
                "-c",
                "protocol.https.allow=always",
                "-c",
                "http.followRedirects=false",
                "ls-remote",
                "--exit-code",
                "--refs",
                &self.remote_url,
                &full_ref,
            ]);
        // Preserve routing opaquely; values are neither inspected nor logged.
        for name in [
            "HTTPS_PROXY",
            "HTTP_PROXY",
            "ALL_PROXY",
            "NO_PROXY",
            "https_proxy",
            "http_proxy",
            "all_proxy",
            "no_proxy",
        ] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        let capture = command.bounded_capture(
            ProcessLimits {
                timeout: budget.remaining()?.min(Duration::from_secs(30)),
                max_output_bytes: budget.max_output_bytes,
            },
            budget.cancel,
        )?;
        if capture.termination != Termination::Exited || !capture.output.status.success() {
            return Err(invalid(
                "ACCEPTED_TARGET_UNAVAILABLE: explicit public HTTPS target read failed; no authentication fallback was attempted",
            ));
        }
        let value = text(capture.output.stdout)?;
        let rows: Vec<_> = value.lines().collect();
        let (oid, observed_ref) = rows
            .first()
            .and_then(|line| line.split_once('\t'))
            .ok_or_else(|| invalid("malformed accepted-target response"))?;
        if rows.len() != 1
            || observed_ref != full_ref
            || !matches!(oid.len(), 40 | 64)
            || !oid
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || oid.bytes().all(|b| b == b'0')
        {
            return Err(invalid("accepted-target query was ambiguous or mismatched"));
        }
        Ok(oid.into())
    }
    fn select(
        &mut self,
        project: &CurrentProject,
        budget: &RuntimeBudget<'_>,
    ) -> Result<ExecutionSelection, Vec<Blocker>> {
        let mut blockers = Vec::new();
        let mut invocations = BTreeMap::new();
        let mut bindings = BTreeMap::new();
        let mut executors = BTreeMap::new();
        let mut slice_ids = BTreeSet::new();
        let mut measured_closures = BTreeMap::<String, String>::new();
        for obligation in project.catalog.obligations() {
            if project.configuration.uses_remote_preflight() {
                blockers.push(Blocker::missing(obligation.key.clone(), "SNAPSHOT_HOST_REQUIRED: use the independently configured current-workbranch host; CLI credentials are not account-rights discovery"));
                continue;
            }
            let id = if obligation.role == InvocationRole::CandidateBuild {
                "candidate-build"
            } else {
                obligation.key.profile.rsplit('/').next().unwrap_or("")
            };
            let selected = if matches!(
                obligation.role,
                InvocationRole::DerivedRelease
                    | InvocationRole::ProjectPrerequisites
                    | InvocationRole::FullValidator
            ) {
                Err(invalid(
                    "reviewed typed derivative/project-check adapter is required",
                ))
            } else {
                self.source_check_invocation(id, &project.facts, budget)
            };
            let invocation = match selected {
                Ok(invocation) => invocation,
                Err(error) => {
                    blockers.push(Blocker::missing(obligation.key.clone(), error.to_string()));
                    continue;
                }
            };
            if let Err(error) = budget.remaining() {
                blockers.push(Blocker::new("NATIVE_SELECTION_DEADLINE", error.to_string()));
                break;
            }
            let closure_key = evidence::digest(&(
                &invocation.program,
                &invocation.toolchain_files,
                invocation
                    .following
                    .iter()
                    .map(|step| &step.program)
                    .collect::<Vec<_>>(),
            ))
            .map_err(io::Error::other);
            let toolchain = closure_key.and_then(|key| {
                if let Some(measured) = measured_closures.get(&key) {
                    return Ok(measured.clone());
                }
                let measured = native_proof::toolchain_digest_bounded(
                    &invocation,
                    budget.remaining()?,
                    budget.cancel,
                )?;
                measured_closures.insert(key, measured.clone());
                Ok(measured)
            });
            let measured = match (invocation.digest(), toolchain) {
                (Ok(invocation_digest), Ok(toolchain_digest)) => {
                    (invocation_digest, toolchain_digest)
                }
                _ => {
                    blockers.push(Blocker::missing(
                        obligation.key.clone(),
                        "actual installed toolchain cannot be measured",
                    ));
                    continue;
                }
            };
            bindings.insert(
                obligation.key.clone(),
                ExecutionBinding {
                    role: obligation.role,
                    definition_digest: obligation.definition_digest.clone(),
                    invocation_digest: measured.0,
                    toolchain_digest: measured.1,
                    executor: evidence::Provider::Native,
                    dependencies: Vec::new(),
                },
            );
            executors.insert(obligation.key.clone(), evidence::Provider::Native);
            invocations.insert(obligation.key.clone(), invocation);
            slice_ids.insert(id.to_owned());
        }
        if blockers.is_empty() {
            return Ok(ExecutionSelection {
                policy: ExecutionPolicy {
                    buildkite_preflights: false,
                    github_actions_preflights: false,
                    executors,
                },
                bindings,
                native_invocations: invocations,
            });
        }
        if !slice_ids.is_empty() {
            let partial = (|| -> io::Result<()> {
                let directory =
                    private_tempdir(&self.options.evidence_parent, "decapod-native-partial-")?
                        .keep();
                self.partial_evidence = Some(directory.clone());
                let limits = suite_limits(&self.options, budget)?;
                let ids: Vec<_> = slice_ids.into_iter().collect();
                let authorize = &mut self.authorize;
                let report = run_native_source_slice(
                    &project.identity_inputs,
                    &project.facts,
                    &ids,
                    &self.tools,
                    &directory,
                    limits,
                    budget.cancel,
                    &mut |invocation| authorize(NativeAction::SourceCheck { invocation }),
                )?;
                write_new(
                    &directory.join("partial-native.json"),
                    &serde_json::to_vec_pretty(&report).map_err(io::Error::other)?,
                )?;
                for blocker in report.blockers {
                    blockers.push(blocker);
                }
                blockers.push(Blocker::new(
                    "PARTIAL_NATIVE_EVIDENCE",
                    directory.to_string_lossy(),
                ));
                Ok(())
            })();
            if let Err(error) = partial {
                blockers.push(Blocker::new("NATIVE_EXECUTION_BLOCKED", error.to_string()));
            }
        }
        Err(blockers)
    }
    fn execute(
        &mut self,
        project: &CurrentProject,
        selection: &ExecutionSelection,
        plan: &evidence::ExpectedPlan,
        identity: &evidence::MaterialIdentity,
        directory: &Path,
        budget: &RuntimeBudget<'_>,
    ) -> io::Result<ExecutedSuite> {
        let mut path = begin_native_path(project, identity, plan, directory)?;
        for (key, invocation) in &selection.native_invocations {
            (self.authorize)(NativeAction::SourceCheck { invocation })?;
            if let Some(observed) = &mut path {
                observed.authorized(key, &invocation.digest()?)?;
            }
        }
        let mut result = execute_native(project, selection, plan, identity, directory, budget)?;
        finish_native_path(project, identity, plan, directory, path, &mut result)?;
        Ok(result)
    }
}

/// Owns fresh tool state, never copies an authenticated Cargo home. Use
/// NativeHost::discover to keep this storage alive through execution.
pub struct PreparedNativeTools {
    pub tools: ReviewedNativeTools,
    storage: tempfile::TempDir,
}

/// Resolve installed tools through explicit absolute paths in PATH and the
/// standard installed rustup directory. No rustup/install manager is executed.
/// Rust version comes from independently parsed project Cargo metadata.
pub fn discover_rust_tools(
    options: &Options,
    required_version: &str,
    cancel: &Cancellation,
    authorize: &mut dyn FnMut(NativeAction<'_>) -> io::Result<()>,
) -> io::Result<PreparedNativeTools> {
    discover_rust_tools_until(
        options,
        required_version,
        Instant::now() + options.timeout.min(Duration::from_secs(120)),
        cancel,
        authorize,
    )
}

/// Supplemental discovery shares the invocation's absolute deadline. Its local
/// discovery cap may shorten that deadline, but must never restart the budget.
fn discover_rust_tools_until(
    options: &Options,
    required_version: &str,
    deadline: Instant,
    cancel: &Cancellation,
    authorize: &mut dyn FnMut(NativeAction<'_>) -> io::Result<()>,
) -> io::Result<PreparedNativeTools> {
    if required_version.is_empty()
        || !required_version
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'.')
    {
        return Err(invalid("invalid required Rust version"));
    }
    let mut budget = RuntimeBudget {
        deadline: deadline.min(Instant::now() + options.timeout.min(Duration::from_secs(120))),
        cancel,
        max_output_bytes: options.max_output_bytes.min(4 * 1024 * 1024),
        bytes_left: options.max_input_bytes,
    };
    validate_options(options, &budget)?;
    let storage = private_tempdir(&options.evidence_parent, "decapod-native-tools-")?;
    for directory in ["home", "cargo"] {
        private_directory(&storage.path().join(directory))?;
    }
    let search: Vec<_> = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .filter(|path| path.is_absolute() && !path.starts_with(&options.root))
        .collect();
    let locate = |name: &str| -> Option<PathBuf> {
        search
            .iter()
            .filter_map(|directory| directory.join(name).canonicalize().ok())
            .find(|path| {
                path.is_file()
                    && !path.starts_with(&options.root)
                    && path.file_name().and_then(|n| n.to_str()) != Some("rustup")
            })
    };
    let mut compiler_candidates = locate("rustc").into_iter().collect::<Vec<_>>();
    let rustup_home = std::env::var_os("RUSTUP_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".rustup")));
    if let Some(home) = rustup_home.filter(|p| p.is_absolute() && !p.starts_with(&options.root))
        && let Ok(entries) = fs::read_dir(home.join("toolchains"))
    {
        for entry in entries {
            let entry = entry?;
            if entry
                .file_name()
                .to_string_lossy()
                .starts_with(&format!("{required_version}-"))
            {
                let path = entry.path().join("bin/rustc");
                if path.is_file() {
                    compiler_candidates.push(path.canonicalize()?);
                }
            }
        }
    }
    compiler_candidates.sort();
    compiler_candidates.dedup();
    let probe = |program: &Path,
                 args: &[&str],
                 budget: &RuntimeBudget<'_>,
                 authorize: &mut dyn FnMut(NativeAction<'_>) -> io::Result<()>|
     -> io::Result<Vec<u8>> {
        if !program.is_absolute()
            || !program.is_file()
            || program.canonicalize()? != program
            || program.starts_with(&options.root)
        {
            return Err(invalid("untrusted or missing installed native tool"));
        }
        let arguments: Vec<_> = args.iter().map(|s| (*s).to_owned()).collect();
        authorize(NativeAction::ToolProbe {
            program,
            arguments: &arguments,
        })?;
        let mut command = Command::new(program);
        command
            .current_dir(storage.path())
            .env_clear()
            .env("HOME", storage.path().join("home"))
            .env("CARGO_HOME", storage.path().join("cargo"))
            .args(args);
        let capture = command.bounded_capture(
            ProcessLimits {
                timeout: budget.remaining()?.min(Duration::from_secs(15)),
                max_output_bytes: budget.max_output_bytes,
            },
            cancel,
        )?;
        if capture.termination != Termination::Exited || !capture.output.status.success() {
            return Err(invalid("installed tool probe failed"));
        }
        Ok(capture.output.stdout)
    };
    let mut compiler = None;
    for candidate in compiler_candidates {
        let version = probe(&candidate, &["--version", "--verbose"], &budget, authorize)?;
        if String::from_utf8_lossy(&version).starts_with(&format!("rustc {required_version} ")) {
            if compiler.is_some() {
                return Err(invalid(
                    "ambiguous installed Rust toolchains; use explicit PATH/RUSTUP_HOME",
                ));
            }
            compiler = Some((candidate, version));
        }
    }
    let (rustc, version) = compiler.ok_or_else(|| invalid(format!("MISSING_NATIVE_RUST: install/select the existing project toolchain {required_version}; validation does not install it")))?;
    let sysroot = PathBuf::from(text(probe(
        &rustc,
        &["--print", "sysroot"],
        &budget,
        authorize,
    )?)?)
    .canonicalize()?;
    if sysroot.starts_with(&options.root) || sysroot.join("bin/rustc").canonicalize()? != rustc {
        return Err(invalid("Rust compiler/sysroot identity mismatch"));
    }
    let host = String::from_utf8_lossy(&version)
        .lines()
        .find_map(|line| line.strip_prefix("host: ").map(str::to_owned))
        .ok_or_else(|| invalid("Rust compiler did not report host"))?;
    let mut programs = BTreeMap::from([("rustc".into(), rustc)]);
    for name in [
        "cargo",
        "rustfmt",
        "cargo-fmt",
        "cargo-clippy",
        "clippy-driver",
        "rustdoc",
    ] {
        let path = sysroot.join("bin").join(name);
        if path.is_file() {
            programs.insert(name.into(), path.canonicalize()?);
        }
    }
    if !programs.contains_key("cargo") {
        return Err(invalid(
            "MISSING_NATIVE_CARGO: pinned installation has no Cargo",
        ));
    }
    let cargo_version = probe(
        &programs["cargo"],
        &["--version", "--verbose"],
        &budget,
        authorize,
    )?;
    if !String::from_utf8_lossy(&cargo_version).starts_with(&format!("cargo {required_version} ")) {
        return Err(invalid("Cargo differs from required production toolchain"));
    }
    for name in [
        "cc",
        "ld",
        "as",
        "ar",
        "musl-gcc",
        "cargo-machete",
        "cargo-deny",
        "mdbook",
    ] {
        if let Some(path) = locate(name) {
            programs.insert(name.into(), path);
        }
    }
    if !programs.contains_key("cc") || !programs.contains_key("ld") {
        return Err(invalid(
            "MISSING_NATIVE_LINKER: cc and ld must be installed and explicitly measured",
        ));
    }
    let linker_version = probe(&programs["cc"], &["--version"], &budget, authorize)?;
    let mut closure = BTreeMap::new();
    for (name, bytes) in [
        ("rustc-version", version),
        ("cargo-version", cargo_version),
        ("linker-version", linker_version),
        (
            "platform",
            format!(
                "{}:{}:{host}\n",
                std::env::consts::OS,
                std::env::consts::ARCH
            )
            .into_bytes(),
        ),
    ] {
        let path = storage.path().join(name);
        write_new(&path, &bytes)?;
        closure.insert(format!("resolution:{name}"), path);
    }
    // Installation manifests and actual declared compiler runtime/standard
    // library bytes, without trying to fingerprint every operating-system file.
    let rustlib = sysroot.join("lib/rustlib");
    for entry in fs::read_dir(&rustlib)? {
        budget.remaining()?;
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.file_type()?.is_file() {
            closure.insert(format!("sysroot:{name}"), entry.path().canonicalize()?);
        }
    }
    for entry in fs::read_dir(sysroot.join("lib"))? {
        budget.remaining()?;
        let entry = entry?;
        let path = entry.path();
        if path.is_file() {
            closure.insert(
                format!("compiler-runtime:{}", entry.file_name().to_string_lossy()),
                path.canonicalize()?,
            );
        }
    }
    for target in [
        host.as_str(),
        "x86_64-unknown-linux-musl",
        "aarch64-unknown-linux-musl",
    ] {
        let directory = rustlib.join(target).join("lib");
        if !directory.is_dir() {
            continue;
        }
        for entry in fs::read_dir(directory)? {
            budget.remaining()?;
            let entry = entry?;
            if entry.path().is_file() {
                closure.insert(
                    format!(
                        "rust-target:{target}:{}",
                        entry.file_name().to_string_lossy()
                    ),
                    entry.path().canonicalize()?,
                );
            }
        }
    }
    if !closure
        .keys()
        .any(|name| name.starts_with(&format!("rust-target:{host}:")))
    {
        return Err(invalid(
            "missing installed host Rust standard-library closure",
        ));
    }
    if closure.len() > options.max_files {
        return Err(invalid("native toolchain inventory exceeds limit"));
    }
    // Verify all supplied files are bounded regular material before returning.
    // Execution and before/after captures will hash them again independently.
    for path in closure.values().chain(programs.values()) {
        let metadata = fs::symlink_metadata(path)?;
        if !metadata.is_file()
            || metadata.file_type().is_symlink()
            || metadata.len() > budget.bytes_left
        {
            return Err(invalid("native toolchain closure exceeds material limits"));
        }
        budget.bytes_left -= metadata.len();
    }
    let mut directories = BTreeSet::new();
    directories.insert(sysroot.join("bin"));
    for path in programs.values() {
        if let Some(parent) = path.parent() {
            directories.insert(parent.to_path_buf());
        }
    }
    let path = std::env::join_paths(directories)
        .map_err(io::Error::other)?
        .to_string_lossy()
        .into_owned();
    let environment = BTreeMap::from([
        ("PATH".into(), native_proof::Value::Literal(path)),
        (
            "HOME".into(),
            native_proof::Value::Literal(
                storage.path().join("home").to_string_lossy().into_owned(),
            ),
        ),
        (
            "CARGO_HOME".into(),
            native_proof::Value::Literal(
                storage.path().join("cargo").to_string_lossy().into_owned(),
            ),
        ),
        (
            "RUSTFLAGS".into(),
            native_proof::Value::Literal(format!("-C linker={}", programs["cc"].display())),
        ),
    ]);
    Ok(PreparedNativeTools {
        tools: ReviewedNativeTools {
            programs,
            closure,
            environment,
        },
        storage,
    })
}

#[cfg(test)]
mod tests;

pub(crate) mod local_preflight;
pub mod snapshot;

mod executor_contract;
mod publication_privacy;

pub mod repository_host;
pub mod rust_worker;
