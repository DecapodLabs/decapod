//! Independent deterministic verification lane (#2380).
//!
//! Establishes deterministic verification (machine-checked formal proof and
//! bounded replayable model exploration) as a distinct, explicitly invoked,
//! local-first capability of Decapod — strictly orthogonal to `decapod validate`,
//! `decapod init`, release readiness, CI check discovery, and required proof
//! profiles.
//!
//! Architectural invariants:
//! - **6-class non-collapsing assurance taxonomy**: `MachineCheckedTheorem`,
//!   `BoundedDeterministicExploration`, `ObservedCounterexample`,
//!   `IncompleteOrUnsupported`, `InfrastructureOrCheckerFailure`, and
//!   `StaleOrInapplicable` are never collapsed into a generic green `verified`
//!   flag. A bounded deterministic exploration never acquires the same assurance
//!   class as a machine-checked theorem.
//! - **Canonical subject & provenance binding**: Every obligation and evidence
//!   record binds exact repository, commit/tree (or immutable candidate capture),
//!   accepted intent/specification/property revision, declared scope, pinned
//!   upstream provider revision, checker version, toolchain digest, execution
//!   environment, input digests, determinism boundary, assumptions, limitations,
//!   replay handle, and evidence references.
//! - **Single canonical custody**: Persists evidence in `.decapod/data/decapod.db`
//!   via the existing `events::VERIFICATION` stream. No new database, separate
//!   verification ledger, background daemon, or vendor cloud integration.
//! - **Anti-self-authorization**: Candidate-authored code/config cannot define a
//!   trusted checker, weaken accepted property/specification digests, silently
//!   shrink exploration budgets, self-attest success without trusted runner
//!   verification, or silently replace prior evidence with weaker assumptions.
//! - **Strict orthogonality**: Ordinary `decapod validate` passes never imply
//!   formal or bounded verification; verifier success never grants validation or
//!   release readiness (`grants_validation_or_release_readiness: false`).

use crate::core::anneal_pilot::{
    self, AnnealAssuranceDisposition, AnnealEvidenceEnvelope, AnnealExecutablePin,
    AnnealVerificationContext,
};
use crate::core::error::DecapodError;
use crate::core::events;
use crate::core::formal_obligations::{
    FormalObligationRecord, FormalVerificationResult, FormalVerificationStatus, sha256_hex,
};
use crate::core::tear_pilot::{
    self, TearAssuranceDisposition, TearDeterminismBoundary, TearExplorationConfig,
    TearExplorationResult,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

/// Versioned schema identifier for the deterministic verification lane (#2380).
pub const VERIFICATION_LANE_SCHEMA: &str = "decapod.verification-lane.v1";
/// Canonical event type written to `events::VERIFICATION` in `decapod.db`.
pub const VERIFICATION_LANE_EVENT_TYPE: &str = "verification.lane.evidence";
/// Canonical event type written on replay verification events.
pub const VERIFICATION_LANE_REPLAY_EVENT_TYPE: &str = "verification.lane.replay";
/// Domain separator for trusted runner attestation digests.
pub const VERIFICATION_LANE_ATTESTATION_DOMAIN: &str =
    "decapod.verification-lane.runner-attestation.v1";

/// Canonical provider ID for Google Anneal (Lean 4 Rust verification).
pub const ANNEAL_PROVIDER_ID: &str = "anneal";
/// Immutable pinned upstream commit for Google Anneal (#2380 / #2381).
pub const ANNEAL_PINNED_REVISION: &str = "f0489d845663878455604fc70e83fcebf484de7a";
/// Canonical upstream repository URL for Google Anneal.
pub const ANNEAL_UPSTREAM_REPO: &str = "https://github.com/google/anneal";

/// Canonical provider ID for Anomaly Tear (bounded deterministic simulation/exploration).
pub const TEAR_PROVIDER_ID: &str = "tear";
/// Immutable pinned upstream commit for Anomaly Tear (#2380 / #2382).
pub const TEAR_PINNED_REVISION: &str = "0ec1fd441f5b0ab795ccaf195c20804da3d31a1a";
/// Canonical upstream repository URL for Anomaly Tear.
pub const TEAR_UPSTREAM_REPO: &str = "https://github.com/anomalyco/tear";

/// Bounded default and hard maximum execution ceilings.
pub const DEFAULT_TIMEOUT_SECS: u64 = 120;
pub const MAX_TIMEOUT_SECS: u64 = 600;
pub const DEFAULT_MAX_MEMORY_MIB: u64 = 2048;
pub const MAX_MEMORY_MIB: u64 = 8192;
pub const DEFAULT_MAX_OUTPUT_BYTES: u64 = 2 * 1024 * 1024;
pub const MAX_OUTPUT_BYTES: u64 = 16 * 1024 * 1024;

/// Supported open-source deterministic verification providers (#2380).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum VerificationProviderId {
    Anneal,
    Tear,
}

impl VerificationProviderId {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Anneal => ANNEAL_PROVIDER_ID,
            Self::Tear => TEAR_PROVIDER_ID,
        }
    }

    pub fn parse(raw: &str) -> Result<Self, DecapodError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            ANNEAL_PROVIDER_ID => Ok(Self::Anneal),
            TEAR_PROVIDER_ID => Ok(Self::Tear),
            other => Err(DecapodError::ValidationError(format!(
                "VERIFICATION_PROVIDER_UNSUPPORTED: unknown provider '{other}' (supported: anneal, tear)"
            ))),
        }
    }

    /// Immutable pinned upstream Git commit for this provider.
    pub fn pinned_revision(&self) -> &'static str {
        match self {
            Self::Anneal => ANNEAL_PINNED_REVISION,
            Self::Tear => TEAR_PINNED_REVISION,
        }
    }

    /// Upstream repository URL (informational provenance only; never auto-fetched).
    pub fn upstream_repo(&self) -> &'static str {
        match self {
            Self::Anneal => ANNEAL_UPSTREAM_REPO,
            Self::Tear => TEAR_UPSTREAM_REPO,
        }
    }

    /// The highest positive assurance class this provider can produce.
    /// Anneal produces conditional machine-checked theorems; Tear produces
    /// bounded deterministic exploration only and can never emit a theorem.
    pub fn primary_positive_assurance_class(&self) -> VerificationAssuranceClass {
        match self {
            Self::Anneal => VerificationAssuranceClass::MachineCheckedTheorem,
            Self::Tear => VerificationAssuranceClass::BoundedDeterministicExploration,
        }
    }

    pub fn license_spdx(&self) -> &'static str {
        match self {
            Self::Anneal => "Apache-2.0",
            Self::Tear => "MIT",
        }
    }

    pub fn default_supported_platforms(&self) -> Vec<String> {
        match self {
            Self::Anneal => vec!["linux-x86_64".to_string(), "linux-aarch64".to_string()],
            Self::Tear => vec![
                "linux-x86_64".to_string(),
                "linux-aarch64".to_string(),
                "macos-aarch64".to_string(),
            ],
        }
    }

    pub fn baseline_limitations(&self) -> Vec<String> {
        match self {
            Self::Anneal => vec![
                "Anneal alpha supports only a restricted Rust subset; unsupported constructs fail closed as incomplete_or_unsupported.".to_string(),
                "Machine-checked theorem is conditional on accepted specification semantics and an independent TCB/soundness audit (upstream alpha disclaims production security/soundness guarantees pending TCB audit).".to_string(),
                "A function or module proof never establishes whole-program correctness.".to_string(),
            ],
            Self::Tear => vec![
                "Bounded deterministic exploration with measured coverage is NOT a universal mathematical proof; absence of counterexamples holds only within declared bounds and explored schedules.".to_string(),
                "Observed determinism boundary and host coverage limitations (per upstream DETERMINISM.md) remain part of the evidence record.".to_string(),
                "Reproducibility of a simulation run is distinct from behavioral correctness.".to_string(),
            ],
        }
    }
}

/// Six-class non-collapsing verification assurance taxonomy (#2380).
///
/// Distinct assurance states are never collapsed into a single boolean or
/// generic green `verified` flag.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum VerificationAssuranceClass {
    /// Machine-checked theorem conditional on accepted specification and TCB audit.
    MachineCheckedTheorem,
    /// Deterministic bounded exploration with measured coverage and no
    /// counterexample within declared bounds — explicitly NOT a universal proof.
    BoundedDeterministicExploration,
    /// Minimized and deterministically replayable counterexample.
    ObservedCounterexample,
    /// Unsupported language subset, platform, target, bounds, or inconclusive.
    IncompleteOrUnsupported,
    /// Missing/unpinned binary, timeout, resource ceiling exceeded, sandbox
    /// unavailable, or checker crash.
    InfrastructureOrCheckerFailure,
    /// Invalidated by changed commit/tree/spec/model/toolchain/provider or
    /// revoked custody.
    StaleOrInapplicable,
}

impl VerificationAssuranceClass {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::MachineCheckedTheorem => "machine_checked_theorem",
            Self::BoundedDeterministicExploration => "bounded_deterministic_exploration",
            Self::ObservedCounterexample => "observed_counterexample",
            Self::IncompleteOrUnsupported => "incomplete_or_unsupported",
            Self::InfrastructureOrCheckerFailure => "infrastructure_or_checker_failure",
            Self::StaleOrInapplicable => "stale_or_inapplicable",
        }
    }

    /// No class in this taxonomy is an unconditional universal mathematical proof.
    /// Even `MachineCheckedTheorem` is conditional on accepted specification and TCB audit.
    pub fn is_universal_proof_unconditional(&self) -> bool {
        false
    }

    /// No verification assurance class ever grants ordinary `decapod validate` or
    /// release readiness.
    pub fn grants_validation_or_release_readiness(&self) -> bool {
        false
    }

    pub fn is_machine_checked_theorem(&self) -> bool {
        matches!(self, Self::MachineCheckedTheorem)
    }

    pub fn is_bounded_exploration(&self) -> bool {
        matches!(self, Self::BoundedDeterministicExploration)
    }

    pub fn is_negative_or_incomplete(&self) -> bool {
        matches!(
            self,
            Self::ObservedCounterexample
                | Self::IncompleteOrUnsupported
                | Self::InfrastructureOrCheckerFailure
                | Self::StaleOrInapplicable
        )
    }
}

/// Independent review/audit state for specification semantics and checker TCB.
/// Unestablished reviews MUST remain explicit rather than fabricated.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReviewAuditStatus {
    #[default]
    Unreviewed,
    PendingIndependentReview,
    IndependentlyReviewed,
    Revoked,
}

/// Explicit verification claim scope (whole-program claims are forbidden).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VerificationScopeKind {
    FunctionOrModuleSubset,
    ModelOnly,
    ImplementationLinkedSubset,
    BoundedStateMachineExploration,
}

/// Bounded resource ceiling for isolated verifier execution.
#[cfg_attr(test, derive(Debug, Serialize, PartialEq, Eq))]
#[derive(Clone, Deserialize)]
pub struct ResourceCeiling {
    pub timeout_secs: u64,
    pub max_memory_mib: u64,
    pub max_output_bytes: u64,
}

impl Default for ResourceCeiling {
    fn default() -> Self {
        Self {
            timeout_secs: DEFAULT_TIMEOUT_SECS,
            max_memory_mib: DEFAULT_MAX_MEMORY_MIB,
            max_output_bytes: DEFAULT_MAX_OUTPUT_BYTES,
        }
    }
}

impl ResourceCeiling {
    pub fn validate(&self) -> Result<(), String> {
        if self.timeout_secs == 0 || self.timeout_secs > MAX_TIMEOUT_SECS {
            return Err(format!(
                "timeout_secs {} out of allowed bounds 1..={MAX_TIMEOUT_SECS}",
                self.timeout_secs
            ));
        }
        if self.max_memory_mib == 0 || self.max_memory_mib > MAX_MEMORY_MIB {
            return Err(format!(
                "max_memory_mib {} out of allowed bounds 1..={MAX_MEMORY_MIB}",
                self.max_memory_mib
            ));
        }
        if self.max_output_bytes == 0 || self.max_output_bytes > MAX_OUTPUT_BYTES {
            return Err(format!(
                "max_output_bytes {} out of allowed bounds 1..={MAX_OUTPUT_BYTES}",
                self.max_output_bytes
            ));
        }
        Ok(())
    }
}

/// Pinned optional provider binary configuration.
#[cfg_attr(test, derive(Debug, Serialize, PartialEq, Eq))]
#[derive(Clone, Deserialize)]
pub struct PinnedProviderBinary {
    pub provider: VerificationProviderId,
    /// Must match the canonical immutable pinned upstream commit for `provider`.
    pub pinned_revision: String,
    pub checker_version: String,
    pub executable_path: String,
    pub executable_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lockfile_sha256: Option<String>,
    #[serde(default)]
    pub allowed_flags: Vec<String>,
    #[serde(default)]
    pub supported_platforms: Vec<String>,
    #[serde(default)]
    pub license_reviewed: bool,
    #[serde(default)]
    pub supply_chain_reviewed: bool,
    #[serde(default)]
    pub tcb_audit_status: ReviewAuditStatus,
    #[serde(default)]
    pub spec_review_status: ReviewAuditStatus,
}

/// Optional verification-lane configuration (disabled by default; never required
/// by `decapod init` or `decapod validate`).
#[cfg_attr(test, derive(Debug, Serialize, PartialEq, Eq))]
#[derive(Clone, Default, Deserialize)]
pub struct VerificationLaneConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub providers: Vec<PinnedProviderBinary>,
    #[serde(default)]
    pub resource_ceiling: ResourceCeiling,
    /// Network installation/auto-download is forbidden in the verification lane.
    #[serde(default)]
    pub allow_network_install: bool,
    /// Production credentials are forbidden inside isolated verifier execution.
    #[serde(default)]
    pub allow_production_credentials: bool,
}

/// Live offline probe facts returned by a real provider adapter
/// (`anneal_pilot::discover_anneal_capability` or `tear_pilot::discover_tear_capability`).
#[cfg_attr(test, derive(Debug))]
#[derive(Clone, Serialize)]
pub struct ProviderLiveProbeSummary {
    pub adapter: String,
    pub host_target: String,
    pub available: bool,
    pub binary_present: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binary_digest_verified: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed_version: Option<String>,
    pub pinned_version: String,
    pub pinned_commit: String,
    pub disposition: String,
    pub reason: String,
}

/// Optional live provider-specific execution/ingestion input routed through
/// `run_verification_obligation`, `decapod qa verify lane run`, and RPC `verify.lane.run`.
#[cfg_attr(test, derive(Debug, Serialize, PartialEq))]
#[derive(Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProviderRunInput {
    /// Execute real Anomaly Tear custody exploration (`tear_pilot::run_custody_exploration`)
    /// and translate via `bridge_tear_exploration_result`.
    TearCustody { config: Box<TearExplorationConfig> },
    /// Parse and adjudicate a Google Anneal Receipt Schema v3 JSON document
    /// (`anneal_pilot::parse_anneal_receipt_v3` + `evaluate_anneal_receipt_evidence`)
    /// and translate via `bridge_anneal_evidence_envelope`.
    AnnealReceiptV3 {
        /// Exact raw UTF-8 JSON bytes of the Anneal Receipt Schema v3 document,
        /// preserved verbatim so `receipt_sha256` matches runner attestation.
        receipt_json: String,
        context: Box<AnnealVerificationContext>,
    },
}

/// Capability discovery descriptor for a single pinned provider.
#[cfg_attr(test, derive(Debug))]
#[derive(Clone, Serialize)]
pub struct ProviderCapabilityDescriptor {
    pub provider_id: VerificationProviderId,
    pub pinned_revision: String,
    pub upstream_repo: String,
    pub license_spdx: String,
    pub primary_positive_assurance_class: VerificationAssuranceClass,
    pub experimental: bool,
    pub configured: bool,
    pub revision_pin_matches: bool,
    pub executable_present: bool,
    pub executable_sha256_verified: bool,
    pub platform_supported: bool,
    pub license_reviewed: bool,
    pub supply_chain_reviewed: bool,
    pub tcb_audit_status: ReviewAuditStatus,
    pub spec_review_status: ReviewAuditStatus,
    pub available_for_execution: bool,
    pub blockers: Vec<String>,
    pub limitations: Vec<String>,
    /// Live offline adapter probe facts from `anneal_pilot` / `tear_pilot`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_probe: Option<ProviderLiveProbeSummary>,
}

/// Offline capability discovery report for the verification lane.
#[cfg_attr(test, derive(Debug))]
#[derive(Clone, Serialize)]
pub struct VerificationCapabilitiesReport {
    pub schema: String,
    pub host_platform: String,
    pub lane_enabled: bool,
    pub ordinary_validate_impact: String,
    pub network_install_performed: bool,
    pub requires_new_database: bool,
    pub requires_background_daemon: bool,
    pub grants_validation_or_release_readiness: bool,
    pub providers: Vec<ProviderCapabilityDescriptor>,
}

/// Canonical exact subject binding for every verification obligation and result.
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
#[derive(Clone, Serialize, Deserialize)]
pub struct VerificationSubjectBinding {
    pub repository_id: String,
    pub commit_sha: String,
    pub tree_sha: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub immutable_candidate_capture: Option<String>,
    pub accepted_intent_ref: String,
    pub specification_revision: String,
    pub property_digest: String,
    pub declared_scope: String,
    pub scope_kind: VerificationScopeKind,
    /// Must always remain `false`; whole-program correctness cannot be claimed
    /// from function/module/model verification.
    #[serde(default)]
    pub claims_whole_program_correctness: bool,
}

/// Exact digests of verification inputs (model, fixture, config, schedules).
#[cfg_attr(test, derive(Debug))]
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VerificationInputDigests {
    pub model_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixture_digest: Option<String>,
    pub config_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_digest: Option<String>,
    #[serde(default)]
    pub additional_digests: BTreeMap<String, String>,
}

/// Explicit determinism boundary distinguishing controlled from uncontrolled
/// effects and separating reproducibility from correctness.
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
#[derive(Clone, Serialize, Deserialize)]
pub struct DeterminismBoundary {
    #[serde(default)]
    pub controlled_effects: Vec<String>,
    #[serde(default)]
    pub uncontrolled_effects: Vec<String>,
    #[serde(default)]
    pub host_coverage_notes: Vec<String>,
    /// Reproducibility of execution is always distinct from correctness.
    #[serde(default = "default_true")]
    pub reproducibility_distinct_from_correctness: bool,
}

fn default_true() -> bool {
    true
}

impl Default for DeterminismBoundary {
    fn default() -> Self {
        Self {
            controlled_effects: Vec::new(),
            uncontrolled_effects: Vec::new(),
            host_coverage_notes: Vec::new(),
            reproducibility_distinct_from_correctness: true,
        }
    }
}

/// Exploration budget and measured coverage for bounded exploration providers.
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
#[derive(Clone, Serialize, Deserialize)]
pub struct ExplorationBudget {
    pub max_steps: u64,
    pub max_schedules: u64,
    pub max_depth: u64,
    pub seed_count: u64,
    #[serde(default)]
    pub observed_states_explored: u64,
    #[serde(default)]
    pub observed_transitions_covered: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_branches_covered: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimum_required_steps: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimum_required_schedules: Option<u64>,
}

/// Prior accepted evidence baseline used to reject silent downgrades (reduced
/// exploration budget, weakened property digest, or broader/weaker assumptions).
#[cfg_attr(test, derive(Debug, Serialize, PartialEq, Eq))]
#[derive(Clone, Deserialize)]
pub struct PriorEvidenceBaseline {
    pub evidence_id: String,
    pub property_digest: String,
    #[serde(default)]
    pub assumptions: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_steps: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_schedules: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_depth: Option<u64>,
}

/// Governed verification obligation submitted to the independent verification lane.
#[cfg_attr(test, derive(Debug, Serialize, PartialEq, Eq))]
#[derive(Clone, Deserialize)]
pub struct VerificationObligation {
    pub schema: String,
    pub obligation_id: String,
    pub property_name: String,
    pub provider: VerificationProviderId,
    pub subject: VerificationSubjectBinding,
    pub expected_provider_revision: String,
    pub expected_checker_version: String,
    pub expected_toolchain_digest: String,
    pub input_digests: VerificationInputDigests,
    #[serde(default)]
    pub determinism_boundary: DeterminismBoundary,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exploration_budget: Option<ExplorationBudget>,
    #[serde(default)]
    pub assumptions: Vec<String>,
    #[serde(default)]
    pub limitations: Vec<String>,
    #[serde(default)]
    pub resource_ceiling: ResourceCeiling,
    /// Must be independently accepted under current Decapod authority; candidate
    /// unaccepted property revisions fail closed.
    #[serde(default)]
    pub accepted_by_authority: bool,
    /// Candidate-authored code/config may never define a trusted checker.
    #[serde(default)]
    pub candidate_defined_checker: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prior_evidence_baseline: Option<PriorEvidenceBaseline>,
}

/// Execution environment identity captured by the isolated execution boundary.
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
#[derive(Clone, Serialize, Deserialize)]
pub struct VerificationExecutionEnvironment {
    pub platform: String,
    pub isolation_boundary: String,
    pub production_credentials_present: bool,
    pub network_access_disabled: bool,
    pub toolchain_digest: String,
}

/// Deterministic replay handle bound to exact subject, provider, and trace/seed.
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
#[derive(Clone, Serialize, Deserialize)]
pub struct VerificationReplayHandle {
    pub replay_id: String,
    pub provider: VerificationProviderId,
    pub provider_revision: String,
    pub commit_sha: String,
    pub tree_sha: String,
    pub property_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_seed: Option<u64>,
    #[serde(default)]
    pub minimized_trace: Vec<String>,
    #[serde(default)]
    pub replay_args: Vec<String>,
    pub deterministic_replay_digest: String,
}

/// Observed output from the isolated trusted verification runner.
///
/// A digest or producer assertion alone is never independent verification:
/// `produced_by_trusted_runner` must be true and `runner_attestation_sha256`
/// must match the exact kernel-computed binding over obligation, executable,
/// subject/input digests, exit code, and diagnostics.
#[cfg_attr(test, derive(Debug, Serialize, PartialEq, Eq))]
#[derive(Clone, Deserialize)]
pub struct VerificationRunnerObservation {
    pub provider: VerificationProviderId,
    pub provider_revision: String,
    pub checker_version: String,
    pub observed_executable_sha256: String,
    pub observed_toolchain_digest: String,
    pub observed_property_digest: String,
    pub observed_input_digests: VerificationInputDigests,
    pub execution_environment: VerificationExecutionEnvironment,
    pub exit_code: i32,
    #[serde(default)]
    pub timed_out: bool,
    #[serde(default)]
    pub resource_ceiling_exceeded: bool,
    #[serde(default)]
    pub sandbox_unavailable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsupported_reason: Option<String>,
    #[serde(default)]
    pub counterexample_found: bool,
    #[serde(default)]
    pub counterexample_trace: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counterexample_seed: Option<u64>,
    #[serde(default)]
    pub stdout: String,
    #[serde(default)]
    pub stderr: String,
    #[serde(default)]
    pub runtime_ms: u64,
    #[serde(default)]
    pub memory_mib: u64,
    #[serde(default)]
    pub output_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_budget: Option<ExplorationBudget>,
    #[serde(default)]
    pub produced_by_trusted_runner: bool,
    pub runner_attestation_sha256: String,
    #[serde(default)]
    pub evidence_refs: Vec<String>,
    #[serde(default)]
    pub vacuous_or_admitted_hole_detected: bool,
}

/// Canonical persisted and returned verification evidence record (#2380).
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
#[derive(Clone, Serialize, Deserialize)]
pub struct VerificationEvidenceRecord {
    pub schema: String,
    pub evidence_id: String,
    pub obligation_id: String,
    pub property_name: String,
    pub recorded_at: String,
    pub assurance_class: VerificationAssuranceClass,
    /// Always `false`: even a machine-checked theorem is conditional on accepted
    /// specification semantics and TCB audit.
    pub is_universal_proof_unconditional: bool,
    /// Always `false`: function/module/model proofs never establish whole-program correctness.
    pub claims_whole_program_correctness: bool,
    /// Always `false`: verifier outcomes never grant ordinary validation or release readiness.
    pub grants_validation_or_release_readiness: bool,
    pub tcb_audit_status: ReviewAuditStatus,
    pub spec_review_status: ReviewAuditStatus,
    pub subject: VerificationSubjectBinding,
    pub provider_id: VerificationProviderId,
    pub provider_revision: String,
    pub checker_version: String,
    pub executable_sha256: String,
    pub toolchain_digest: String,
    pub execution_environment: VerificationExecutionEnvironment,
    pub input_digests: VerificationInputDigests,
    pub determinism_boundary: DeterminismBoundary,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exploration_budget: Option<ExplorationBudget>,
    #[serde(default)]
    pub assumptions: Vec<String>,
    #[serde(default)]
    pub limitations: Vec<String>,
    #[serde(default)]
    pub rejection_codes: Vec<String>,
    #[serde(default)]
    pub findings: Vec<String>,
    pub replay_handle: VerificationReplayHandle,
    #[serde(default)]
    pub evidence_refs: Vec<String>,
    pub record_digest: String,
    #[serde(default)]
    pub custody_revoked: bool,
}

/// Current repository/specification/toolchain/custody snapshot for dependency
/// invalidation checks.
#[cfg_attr(test, derive(Debug, Serialize, PartialEq, Eq))]
#[derive(Clone, Deserialize)]
pub struct CurrentVerificationContext {
    pub repository_id: String,
    pub commit_sha: String,
    pub tree_sha: String,
    pub property_digest: String,
    pub model_digest: String,
    pub config_digest: String,
    pub toolchain_digest: String,
    pub provider_revision: String,
    #[serde(default)]
    pub custody_revoked: bool,
}

/// Result of checking whether previously recorded verification evidence remains
/// applicable to the exact current candidate/spec/model/toolchain/custody state.
#[cfg_attr(test, derive(Debug))]
#[derive(Clone, Serialize)]
pub struct VerificationApplicability {
    pub evidence_id: String,
    pub recorded_class: VerificationAssuranceClass,
    pub effective_class: VerificationAssuranceClass,
    pub applicable: bool,
    pub invalidation_reasons: Vec<String>,
    pub historical_record_preserved: bool,
}

/// Explicitly accepted proof-obligation requirement that may opt into consuming
/// applicable verifier evidence without altering ordinary `decapod validate`.
#[cfg_attr(test, derive(Debug, Serialize, PartialEq, Eq))]
#[derive(Clone, Deserialize)]
pub struct AcceptedProofObligationRequirement {
    pub obligation_id: String,
    pub explicitly_accepted: bool,
    pub required_assurance_classes: Vec<VerificationAssuranceClass>,
    #[serde(default)]
    pub require_reviewed_tcb: bool,
    #[serde(default)]
    pub require_reviewed_spec: bool,
}

/// Canonical proof-judgment consumption result enforcing strict orthogonality
/// between deterministic verification and ordinary validation/publication.
#[cfg_attr(test, derive(Debug))]
#[derive(Clone, Serialize)]
pub struct ObligationEvidenceJudgment {
    pub schema: String,
    pub obligation_id: String,
    pub evidence_id: String,
    pub satisfied: bool,
    pub effective_assurance_class: VerificationAssuranceClass,
    pub grants_validation_or_release_readiness: bool,
    pub validate_pass_implies_verification: bool,
    pub ordinary_validate_unchanged: bool,
    pub rejection_reasons: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retained_finding: Option<String>,
}

/// Query filter for inspecting persisted canonical verification-lane records.
#[cfg_attr(test, derive(Debug, Serialize, PartialEq, Eq))]
#[derive(Clone, Default, Deserialize)]
pub struct VerificationInspectFilter {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub obligation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<VerificationProviderId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
}

/// Single inspected record with integrity check and optional live applicability.
#[cfg_attr(test, derive(Debug))]
#[derive(Clone, Serialize)]
pub struct InspectedVerificationEvidence {
    pub record: VerificationEvidenceRecord,
    pub record_digest_valid: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applicability: Option<VerificationApplicability>,
}

/// Canonical inspection report over `events::VERIFICATION` in `decapod.db`.
#[cfg_attr(test, derive(Debug))]
#[derive(Clone, Serialize)]
pub struct VerificationInspectReport {
    pub schema: String,
    pub storage_stream: String,
    pub total_matched: usize,
    pub grants_validation_or_release_readiness: bool,
    pub records: Vec<InspectedVerificationEvidence>,
}

/// Deterministic replay verification report.
#[cfg_attr(test, derive(Debug))]
#[derive(Clone, Serialize)]
pub struct VerificationReplayReport {
    pub schema: String,
    pub evidence_id: String,
    pub replay_handle: VerificationReplayHandle,
    pub original_assurance_class: VerificationAssuranceClass,
    pub effective_assurance_class: VerificationAssuranceClass,
    pub replay_executed: bool,
    pub reproducible: bool,
    /// Reproducibility of a replay is always distinct from behavioral correctness.
    pub reproducibility_distinct_from_correctness: bool,
    pub grants_validation_or_release_readiness: bool,
    pub notes: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applicability: Option<VerificationApplicability>,
}

/// Detect the current host platform identifier (`<os>-<arch>`).
pub fn current_host_platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

fn now_epoch_iso() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{secs}Z")
}

fn hash_file_sha256(path: &Path) -> Result<String, DecapodError> {
    let bytes = fs::read(path).map_err(DecapodError::IoError)?;
    Ok(sha256_hex(&bytes))
}

/// Compute the deterministic replay digest binding exact provider, subject,
/// schedule seed, and minimized trace.
pub fn compute_replay_digest(
    provider: VerificationProviderId,
    provider_revision: &str,
    commit_sha: &str,
    tree_sha: &str,
    property_digest: &str,
    schedule_seed: Option<u64>,
    minimized_trace: &[String],
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"decapod.verification-lane.replay.v1\0");
    hasher.update(provider.as_str().as_bytes());
    hasher.update(b"\0");
    hasher.update(provider_revision.as_bytes());
    hasher.update(b"\0");
    hasher.update(commit_sha.as_bytes());
    hasher.update(b"\0");
    hasher.update(tree_sha.as_bytes());
    hasher.update(b"\0");
    hasher.update(property_digest.as_bytes());
    hasher.update(b"\0");
    if let Some(seed) = schedule_seed {
        hasher.update(seed.to_string().as_bytes());
    }
    hasher.update(b"\0");
    for step in minimized_trace {
        hasher.update(step.as_bytes());
        hasher.update(b"\n");
    }
    format!("{:x}", hasher.finalize())
}

/// Compute the canonical trusted runner attestation digest binding exact
/// obligation, pinned provider/executable, subject/input digests, exit status,
/// counterexample flag/trace, and checker output.
#[allow(clippy::too_many_arguments)]
pub fn compute_verification_runner_attestation(
    obligation_id: &str,
    provider: VerificationProviderId,
    provider_revision: &str,
    observed_executable_sha256: &str,
    observed_toolchain_digest: &str,
    observed_property_digest: &str,
    observed_input_digests: &VerificationInputDigests,
    exit_code: i32,
    counterexample_found: bool,
    counterexample_trace: &[String],
    stdout: &str,
    stderr: &str,
) -> String {
    let inputs_json = serde_json::to_string(observed_input_digests).unwrap_or_default();
    let mut hasher = Sha256::new();
    hasher.update(VERIFICATION_LANE_ATTESTATION_DOMAIN.as_bytes());
    hasher.update(b"\0");
    hasher.update(obligation_id.as_bytes());
    hasher.update(b"\0");
    hasher.update(provider.as_str().as_bytes());
    hasher.update(b"\0");
    hasher.update(provider_revision.as_bytes());
    hasher.update(b"\0");
    hasher.update(observed_executable_sha256.as_bytes());
    hasher.update(b"\0");
    hasher.update(observed_toolchain_digest.as_bytes());
    hasher.update(b"\0");
    hasher.update(observed_property_digest.as_bytes());
    hasher.update(b"\0");
    hasher.update(inputs_json.as_bytes());
    hasher.update(b"\0");
    hasher.update(exit_code.to_string().as_bytes());
    hasher.update(b"\0");
    hasher.update(if counterexample_found { b"1" } else { b"0" });
    hasher.update(b"\0");
    for step in counterexample_trace {
        hasher.update(step.as_bytes());
        hasher.update(b"\n");
    }
    hasher.update(b"\0");
    hasher.update(stdout.as_bytes());
    hasher.update(b"\0");
    hasher.update(stderr.as_bytes());
    format!("{:x}", hasher.finalize())
}

/// Compute the canonical content digest for a `VerificationEvidenceRecord`
/// (excluding mutable `record_digest` and `custody_revoked` flags).
pub fn compute_evidence_record_digest(record: &VerificationEvidenceRecord) -> String {
    let mut normalized = record.clone();
    normalized.record_digest = String::new();
    normalized.custody_revoked = false;
    let payload = serde_json::to_vec(&normalized).unwrap_or_default();
    let mut hasher = Sha256::new();
    hasher.update(b"decapod.verification-lane.record.v1\0");
    hasher.update(&payload);
    format!("{:x}", hasher.finalize())
}

fn contains_token(haystack: &str, needle: &str) -> bool {
    let lower = haystack.to_ascii_lowercase();
    let needle_lower = needle.to_ascii_lowercase();
    let mut start = 0;
    while let Some(rel) = lower[start..].find(&needle_lower) {
        let idx = start + rel;
        let before_ok = idx == 0
            || !lower[..idx]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        let end = idx + needle_lower.len();
        let after_ok = end == lower.len()
            || !lower[end..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        if before_ok && after_ok {
            return true;
        }
        start = idx + 1;
    }
    false
}

fn detect_vacuous_or_admitted_holes(
    provider: VerificationProviderId,
    stdout: &str,
    stderr: &str,
    flagged: bool,
) -> Vec<String> {
    let mut hits = Vec::new();
    if flagged {
        hits.push(
            "Runner flagged vacuous proof or admitted hole in verification artifact.".to_string(),
        );
    }
    let combined = format!("{stdout}\n{stderr}");
    match provider {
        VerificationProviderId::Anneal => {
            for kw in ["sorry", "admit", "implemented_by", "unsafe", "vacuous"] {
                if contains_token(&combined, kw) {
                    hits.push(format!(
                        "Anneal/Lean output contains admitted hole or vacuous proof marker '{kw}'"
                    ));
                }
            }
            if combined
                .to_ascii_lowercase()
                .contains("declaration uses 'sorry'")
            {
                hits.push("Lean diagnostic reports declaration uses 'sorry'".to_string());
            }
        }
        VerificationProviderId::Tear => {
            if combined.to_ascii_lowercase().contains("0 schedules")
                || combined.to_ascii_lowercase().contains("0 transitions")
                || contains_token(&combined, "vacuous")
            {
                hits.push(
                    "Tear output reports zero explored coverage or vacuous property check."
                        .to_string(),
                );
            }
        }
    }
    hits
}

fn platform_to_target_triple(platform: &str) -> String {
    match platform {
        "linux-x86_64" => "x86_64-unknown-linux-gnu".to_string(),
        "linux-aarch64" => "aarch64-unknown-linux-gnu".to_string(),
        "macos-aarch64" => "aarch64-apple-darwin".to_string(),
        "macos-x86_64" => "x86_64-apple-darwin".to_string(),
        "windows-x86_64" => "x86_64-pc-windows-msvc".to_string(),
        other => other.to_string(),
    }
}

fn anneal_disposition_as_str(disposition: AnnealAssuranceDisposition) -> &'static str {
    match disposition {
        AnnealAssuranceDisposition::CheckedTheoremConditional => "checked_theorem_conditional",
        AnnealAssuranceDisposition::ScopedOrIncomplete => "scoped_or_incomplete",
        AnnealAssuranceDisposition::WeakenedOrVacuousSpec => "weakened_or_vacuous_spec",
        AnnealAssuranceDisposition::UnprovedOrUnsupported => "unproved_or_unsupported",
        AnnealAssuranceDisposition::CheckerOrInfrastructureFailure => {
            "checker_or_infrastructure_failure"
        }
        AnnealAssuranceDisposition::StaleOrInapplicable => "stale_or_inapplicable",
    }
}

fn tear_disposition_as_str(disposition: TearAssuranceDisposition) -> &'static str {
    match disposition {
        TearAssuranceDisposition::BoundedExplorationNoCounterexample => {
            "bounded_exploration_no_counterexample"
        }
        TearAssuranceDisposition::CounterexampleObserved => "counterexample_observed",
        TearAssuranceDisposition::InconclusiveOrUnsupported => "inconclusive_or_unsupported",
        TearAssuranceDisposition::InfrastructureOrUsageFailure => "infrastructure_or_usage_failure",
        TearAssuranceDisposition::StaleOrInapplicable => "stale_or_inapplicable",
    }
}

fn live_probe_provider(
    provider: VerificationProviderId,
    pinned_entry: Option<&PinnedProviderBinary>,
    config: Option<&VerificationLaneConfig>,
    platform: &str,
) -> ProviderLiveProbeSummary {
    match provider {
        VerificationProviderId::Anneal => {
            let target_triple = platform_to_target_triple(platform);
            let timeout_secs = config
                .map(|c| c.resource_ceiling.timeout_secs)
                .unwrap_or(DEFAULT_TIMEOUT_SECS);
            let pin = pinned_entry.map(|entry| AnnealExecutablePin {
                executable_path: PathBuf::from(&entry.executable_path),
                expected_sha256: entry.executable_sha256.clone(),
                expected_version: entry.checker_version.clone(),
                timeout_secs,
            });
            let report = anneal_pilot::discover_anneal_capability(pin.as_ref(), &target_triple);
            ProviderLiveProbeSummary {
                adapter: "anneal_pilot::discover_anneal_capability".to_string(),
                host_target: report.host_target,
                available: report.available,
                binary_present: report.binary_present,
                binary_digest_verified: Some(report.binary_digest_verified),
                observed_version: None,
                pinned_version: anneal_pilot::ANNEAL_PINNED_VERSION.to_string(),
                pinned_commit: anneal_pilot::ANNEAL_PINNED_COMMIT.to_string(),
                disposition: anneal_disposition_as_str(report.disposition).to_string(),
                reason: format!("{}: {}", report.reason_code, report.detail),
            }
        }
        VerificationProviderId::Tear => {
            let explicit_bin = pinned_entry
                .filter(|entry| !entry.executable_path.trim().is_empty())
                .map(|entry| Path::new(entry.executable_path.as_str()));
            let discovery = tear_pilot::discover_tear_capability(explicit_bin);
            ProviderLiveProbeSummary {
                adapter: "tear_pilot::discover_tear_capability".to_string(),
                host_target: platform.to_string(),
                available: discovery.available,
                binary_present: discovery.executable_path.is_some(),
                binary_digest_verified: None,
                observed_version: discovery.observed_version,
                pinned_version: discovery.pinned_version,
                pinned_commit: discovery.pinned_commit,
                disposition: tear_disposition_as_str(discovery.disposition).to_string(),
                reason: discovery.reason,
            }
        }
    }
}

/// Offline capability discovery for optional pinned verification providers.
///
/// Performs zero network requests, zero tool installation, zero datastore writes,
/// and leaves unconfigured repositories completely unaffected. Includes live
/// offline probe facts from `anneal_pilot::discover_anneal_capability()` and
/// `tear_pilot::discover_tear_capability()`.
pub fn discover_verification_providers(
    config: Option<&VerificationLaneConfig>,
    host_platform: Option<&str>,
) -> VerificationCapabilitiesReport {
    let platform = host_platform
        .map(ToOwned::to_owned)
        .unwrap_or_else(current_host_platform);
    let lane_enabled = config.is_some_and(|c| c.enabled);

    let mut descriptors = Vec::new();
    for provider in [VerificationProviderId::Anneal, VerificationProviderId::Tear] {
        let mut blockers = Vec::new();
        let mut limitations = provider.baseline_limitations();

        let pinned_entry = config
            .filter(|c| c.enabled)
            .and_then(|c| c.providers.iter().find(|p| p.provider == provider));

        if let Some(cfg) = config {
            if cfg.allow_network_install {
                blockers.push(
                    "NETWORK_INSTALL_FORBIDDEN: allow_network_install must be false".to_string(),
                );
            }
            if cfg.allow_production_credentials {
                blockers.push(
                    "PRODUCTION_CREDENTIALS_FORBIDDEN: allow_production_credentials must be false"
                        .to_string(),
                );
            }
            if let Err(err) = cfg.resource_ceiling.validate() {
                blockers.push(format!("INVALID_RESOURCE_CEILING: {err}"));
            }
        }

        let (
            configured,
            revision_pin_matches,
            executable_present,
            executable_sha256_verified,
            platform_supported,
            license_reviewed,
            supply_chain_reviewed,
            tcb_audit_status,
            spec_review_status,
        ) = if let Some(entry) = pinned_entry {
            let rev_ok = entry.pinned_revision == provider.pinned_revision();
            if !rev_ok {
                blockers.push(format!(
                    "UNPINNED_PROVIDER_REVISION: configured '{}' does not match pinned '{}'",
                    entry.pinned_revision,
                    provider.pinned_revision()
                ));
            }
            let supported_list = if entry.supported_platforms.is_empty() {
                provider.default_supported_platforms()
            } else {
                entry.supported_platforms.clone()
            };
            let plat_ok = supported_list.iter().any(|p| p == &platform);
            if !plat_ok {
                blockers.push(format!(
                    "UNSUPPORTED_HOST_PLATFORM: host '{}' not in {:?}",
                    platform, supported_list
                ));
            }
            let exe_path = Path::new(&entry.executable_path);
            let present = !entry.executable_path.trim().is_empty() && exe_path.is_file();
            let sha_ok = if present {
                match hash_file_sha256(exe_path) {
                    Ok(actual) if actual == entry.executable_sha256 => true,
                    Ok(_) => {
                        blockers.push(
                            "EXECUTABLE_SHA256_MISMATCH: configured binary digest does not match pinned sha256"
                                .to_string(),
                        );
                        false
                    }
                    Err(e) => {
                        blockers.push(format!("EXECUTABLE_UNREADABLE: {e}"));
                        false
                    }
                }
            } else {
                blockers.push(format!(
                    "PROVIDER_BINARY_ABSENT: pinned executable '{}' is not installed on host (auto-download disabled)",
                    entry.executable_path
                ));
                false
            };

            if !entry.license_reviewed {
                blockers.push("LICENSE_REVIEW_MISSING".to_string());
            }
            if !entry.supply_chain_reviewed {
                blockers.push("SUPPLY_CHAIN_REVIEW_MISSING".to_string());
            }
            if entry.tcb_audit_status != ReviewAuditStatus::IndependentlyReviewed {
                limitations.push(format!(
                    "TCB audit status is {:?}; independent TCB review has not been established.",
                    entry.tcb_audit_status
                ));
            }
            if entry.spec_review_status != ReviewAuditStatus::IndependentlyReviewed {
                limitations.push(format!(
                    "Specification review status is {:?}; independent specification review has not been established.",
                    entry.spec_review_status
                ));
            }

            (
                true,
                rev_ok,
                present,
                sha_ok,
                plat_ok,
                entry.license_reviewed,
                entry.supply_chain_reviewed,
                entry.tcb_audit_status,
                entry.spec_review_status,
            )
        } else {
            let default_platforms = provider.default_supported_platforms();
            let plat_ok = default_platforms.iter().any(|p| p == &platform);
            blockers.push(
                "PROVIDER_UNCONFIGURED: optional pinned provider is not configured (local-first default preserves ordinary init/validate with zero extra toolchains)"
                    .to_string(),
            );
            if !plat_ok {
                blockers.push(format!(
                    "UNSUPPORTED_HOST_PLATFORM: host '{}' not in default supported platforms {:?}",
                    platform, default_platforms
                ));
            }
            limitations.push(
                "TCB audit and specification review have not been established for unconfigured provider."
                    .to_string(),
            );
            (
                false,
                true,
                false,
                false,
                plat_ok,
                false,
                false,
                ReviewAuditStatus::Unreviewed,
                ReviewAuditStatus::Unreviewed,
            )
        };

        let available = lane_enabled
            && configured
            && revision_pin_matches
            && executable_present
            && executable_sha256_verified
            && platform_supported
            && license_reviewed
            && supply_chain_reviewed
            && blockers.is_empty();

        let provider_probe = live_probe_provider(provider, pinned_entry, config, &platform);

        descriptors.push(ProviderCapabilityDescriptor {
            provider_id: provider,
            pinned_revision: provider.pinned_revision().to_string(),
            upstream_repo: provider.upstream_repo().to_string(),
            license_spdx: provider.license_spdx().to_string(),
            primary_positive_assurance_class: provider.primary_positive_assurance_class(),
            experimental: true,
            configured,
            revision_pin_matches,
            executable_present,
            executable_sha256_verified,
            platform_supported,
            license_reviewed,
            supply_chain_reviewed,
            tcb_audit_status,
            spec_review_status,
            available_for_execution: available,
            blockers,
            limitations,
            provider_probe: Some(provider_probe),
        });
    }

    VerificationCapabilitiesReport {
        schema: VERIFICATION_LANE_SCHEMA.to_string(),
        host_platform: platform,
        lane_enabled,
        ordinary_validate_impact: "none".to_string(),
        network_install_performed: false,
        requires_new_database: false,
        requires_background_daemon: false,
        grants_validation_or_release_readiness: false,
        providers: descriptors,
    }
}

/// Evaluate a deterministic verification obligation against optional pinned
/// provider config and a trusted isolated runner observation.
///
/// Fails closed on every anti-self-authorization, provenance, budget, assumption,
/// isolation, and coverage invariant without collapsing the 6 assurance classes.
pub fn evaluate_verification_run(
    config: Option<&VerificationLaneConfig>,
    obligation: &VerificationObligation,
    observation: Option<&VerificationRunnerObservation>,
    now_ts: &str,
) -> VerificationEvidenceRecord {
    let evidence_id = format!("vle_{}", crate::core::ulid::new_ulid().to_ascii_lowercase());
    let mut rejection_codes = Vec::new();
    let mut findings = Vec::new();
    let mut limitations = obligation.provider.baseline_limitations();
    for lim in &obligation.limitations {
        if !limitations.contains(lim) {
            limitations.push(lim.clone());
        }
    }

    let mut determinism_boundary = obligation.determinism_boundary.clone();
    determinism_boundary.reproducibility_distinct_from_correctness = true;

    let default_env = observation
        .map(|o| o.execution_environment.clone())
        .unwrap_or_else(|| VerificationExecutionEnvironment {
            platform: current_host_platform(),
            isolation_boundary: "unexecuted_fail_closed".to_string(),
            production_credentials_present: false,
            network_access_disabled: true,
            toolchain_digest: obligation.expected_toolchain_digest.clone(),
        });

    let replay_seed = observation.and_then(|o| o.counterexample_seed);
    let replay_trace = observation
        .map(|o| o.counterexample_trace.clone())
        .unwrap_or_default();
    let replay_digest = compute_replay_digest(
        obligation.provider,
        &obligation.expected_provider_revision,
        &obligation.subject.commit_sha,
        &obligation.subject.tree_sha,
        &obligation.subject.property_digest,
        replay_seed,
        &replay_trace,
    );
    let replay_handle = VerificationReplayHandle {
        replay_id: format!("rpl_{}", &replay_digest[..16]),
        provider: obligation.provider,
        provider_revision: obligation.expected_provider_revision.clone(),
        commit_sha: obligation.subject.commit_sha.clone(),
        tree_sha: obligation.subject.tree_sha.clone(),
        property_digest: obligation.subject.property_digest.clone(),
        schedule_seed: replay_seed,
        minimized_trace: replay_trace,
        replay_args: vec![
            "qa".to_string(),
            "verify".to_string(),
            "lane".to_string(),
            "replay".to_string(),
            "--evidence-id".to_string(),
            evidence_id.clone(),
        ],
        deterministic_replay_digest: replay_digest,
    };

    let build_record = |assurance_class: VerificationAssuranceClass,
                        tcb_audit_status: ReviewAuditStatus,
                        spec_review_status: ReviewAuditStatus,
                        executable_sha256: String,
                        checker_version: String,
                        provider_revision: String,
                        toolchain_digest: String,
                        exploration_budget: Option<ExplorationBudget>,
                        mut limitations: Vec<String>,
                        rejection_codes: Vec<String>,
                        findings: Vec<String>,
                        evidence_refs: Vec<String>| {
        if tcb_audit_status != ReviewAuditStatus::IndependentlyReviewed {
            let note = format!(
                "TCB audit status is {:?}; independent TCB audit has not been established.",
                tcb_audit_status
            );
            if !limitations.contains(&note) {
                limitations.push(note);
            }
        }
        if spec_review_status != ReviewAuditStatus::IndependentlyReviewed {
            let note = format!(
                "Specification review status is {:?}; independent specification review has not been established.",
                spec_review_status
            );
            if !limitations.contains(&note) {
                limitations.push(note);
            }
        }

        let mut subject = obligation.subject.clone();
        // Kernel output never endorses whole-program correctness claims.
        subject.claims_whole_program_correctness = false;

        let mut record = VerificationEvidenceRecord {
            schema: VERIFICATION_LANE_SCHEMA.to_string(),
            evidence_id: evidence_id.clone(),
            obligation_id: obligation.obligation_id.clone(),
            property_name: obligation.property_name.clone(),
            recorded_at: now_ts.to_string(),
            assurance_class,
            is_universal_proof_unconditional: false,
            claims_whole_program_correctness: false,
            grants_validation_or_release_readiness: false,
            tcb_audit_status,
            spec_review_status,
            subject,
            provider_id: obligation.provider,
            provider_revision,
            checker_version,
            executable_sha256,
            toolchain_digest,
            execution_environment: default_env.clone(),
            input_digests: obligation.input_digests.clone(),
            determinism_boundary: determinism_boundary.clone(),
            exploration_budget,
            assumptions: obligation.assumptions.clone(),
            limitations,
            rejection_codes,
            findings,
            replay_handle: replay_handle.clone(),
            evidence_refs,
            record_digest: String::new(),
            custody_revoked: false,
        };
        record.record_digest = compute_evidence_record_digest(&record);
        record
    };

    // 1. Schema & mandatory subject binding validation.
    if obligation.schema != VERIFICATION_LANE_SCHEMA {
        rejection_codes.push("INVALID_SCHEMA".to_string());
        findings.push(format!(
            "Expected schema '{VERIFICATION_LANE_SCHEMA}', got '{}'",
            obligation.schema
        ));
    }
    if obligation.subject.repository_id.trim().is_empty()
        || obligation.subject.commit_sha.trim().is_empty()
        || obligation.subject.tree_sha.trim().is_empty()
        || obligation.subject.accepted_intent_ref.trim().is_empty()
        || obligation.subject.specification_revision.trim().is_empty()
        || obligation.subject.property_digest.trim().is_empty()
        || obligation.subject.declared_scope.trim().is_empty()
    {
        rejection_codes.push("INCOMPLETE_SUBJECT_BINDING".to_string());
        findings.push(
            "Obligation must bind non-empty repository_id, commit_sha, tree_sha, accepted_intent_ref, specification_revision, property_digest, and declared_scope."
                .to_string(),
        );
    }

    // 2. Anti-self-authorization & scope boundary guards.
    if obligation.candidate_defined_checker {
        rejection_codes.push("CANDIDATE_DEFINED_CHECKER_FORBIDDEN".to_string());
        findings.push(
            "Candidate-authored code or configuration cannot define or substitute a trusted verification checker."
                .to_string(),
        );
    }
    if obligation.subject.claims_whole_program_correctness {
        rejection_codes.push("WHOLE_PROGRAM_CLAIM_FORBIDDEN".to_string());
        findings.push(
            "Function, module, or model verification cannot claim whole-program correctness."
                .to_string(),
        );
    }
    if !obligation.accepted_by_authority {
        rejection_codes.push("PROPERTY_NOT_ACCEPTED_BY_AUTHORITY".to_string());
        findings.push(
            "Property/specification revision has not been accepted under current Decapod authority; candidate-authored unaccepted claims fail closed."
                .to_string(),
        );
    }
    if let Err(err) = obligation.resource_ceiling.validate() {
        rejection_codes.push("INVALID_RESOURCE_CEILING".to_string());
        findings.push(err);
    }

    // 3. Optional pinned provider configuration checks.
    let Some(cfg) = config.filter(|c| c.enabled) else {
        rejection_codes.push("PROVIDER_UNCONFIGURED_OR_DISABLED".to_string());
        findings.push(
            "Verification lane is disabled or unconfigured; failing closed without network download or altering ordinary validate."
                .to_string(),
        );
        return build_record(
            VerificationAssuranceClass::InfrastructureOrCheckerFailure,
            ReviewAuditStatus::Unreviewed,
            ReviewAuditStatus::Unreviewed,
            String::new(),
            obligation.expected_checker_version.clone(),
            obligation.expected_provider_revision.clone(),
            obligation.expected_toolchain_digest.clone(),
            obligation.exploration_budget.clone(),
            limitations,
            rejection_codes,
            findings,
            observation
                .map(|o| o.evidence_refs.clone())
                .unwrap_or_default(),
        );
    };

    if cfg.allow_network_install {
        rejection_codes.push("NETWORK_INSTALL_FORBIDDEN".to_string());
        findings.push("Verification lane forbids automatic network installation.".to_string());
    }
    if cfg.allow_production_credentials {
        rejection_codes.push("PRODUCTION_CREDENTIALS_FORBIDDEN".to_string());
        findings.push("Verification lane forbids production credentials.".to_string());
    }
    if let Err(err) = cfg.resource_ceiling.validate() {
        rejection_codes.push("INVALID_CONFIG_RESOURCE_CEILING".to_string());
        findings.push(err);
    }

    let Some(pinned) = cfg
        .providers
        .iter()
        .find(|p| p.provider == obligation.provider)
    else {
        rejection_codes.push("UNPINNED_PROVIDER".to_string());
        findings.push(format!(
            "No pinned provider entry configured for '{}'.",
            obligation.provider.as_str()
        ));
        return build_record(
            VerificationAssuranceClass::InfrastructureOrCheckerFailure,
            ReviewAuditStatus::Unreviewed,
            ReviewAuditStatus::Unreviewed,
            String::new(),
            obligation.expected_checker_version.clone(),
            obligation.expected_provider_revision.clone(),
            obligation.expected_toolchain_digest.clone(),
            obligation.exploration_budget.clone(),
            limitations,
            rejection_codes,
            findings,
            observation
                .map(|o| o.evidence_refs.clone())
                .unwrap_or_default(),
        );
    };

    if !pinned.license_reviewed || !pinned.supply_chain_reviewed {
        rejection_codes.push("SUPPLY_CHAIN_OR_LICENSE_UNREVIEWED".to_string());
        findings.push(
            "Pinned provider requires recorded license and supply-chain review before execution."
                .to_string(),
        );
    }

    let canonical_pin = obligation.provider.pinned_revision();
    if pinned.pinned_revision != canonical_pin
        || obligation.expected_provider_revision != canonical_pin
    {
        rejection_codes.push("UNPINNED_PROVIDER_REVISION".to_string());
        findings.push(format!(
            "Provider revision must match immutable canonical pin '{canonical_pin}'."
        ));
    }

    // 4. Observation presence & isolated trusted runner checks.
    let Some(obs) = observation else {
        rejection_codes.push("CHECKER_NOT_EXECUTED_OR_ABSENT".to_string());
        findings.push(format!(
            "No trusted runner observation available for '{}' (binary absent or not executed in isolated boundary).",
            obligation.provider.as_str()
        ));
        return build_record(
            VerificationAssuranceClass::InfrastructureOrCheckerFailure,
            pinned.tcb_audit_status,
            pinned.spec_review_status,
            pinned.executable_sha256.clone(),
            pinned.checker_version.clone(),
            pinned.pinned_revision.clone(),
            obligation.expected_toolchain_digest.clone(),
            obligation.exploration_budget.clone(),
            limitations,
            rejection_codes,
            findings,
            Vec::new(),
        );
    };

    if obs.provider != obligation.provider {
        rejection_codes.push("PROVIDER_MISMATCH".to_string());
        findings.push(format!(
            "Observation provider '{}' does not match obligation provider '{}'.",
            obs.provider.as_str(),
            obligation.provider.as_str()
        ));
    }

    if obs.execution_environment.production_credentials_present {
        rejection_codes.push("PRODUCTION_CREDENTIALS_FORBIDDEN".to_string());
        findings.push(
            "Observed execution environment exposed production credentials; result rejected."
                .to_string(),
        );
    }
    if !obs.execution_environment.network_access_disabled {
        rejection_codes.push("NETWORK_ISOLATION_REQUIRED".to_string());
        findings.push(
            "Observed execution environment did not disable network access; result rejected."
                .to_string(),
        );
    }

    let supported_platforms = if pinned.supported_platforms.is_empty() {
        obligation.provider.default_supported_platforms()
    } else {
        pinned.supported_platforms.clone()
    };
    let platform_unsupported = !supported_platforms
        .iter()
        .any(|p| p == &obs.execution_environment.platform);
    if platform_unsupported {
        rejection_codes.push("UNSUPPORTED_PLATFORM".to_string());
        findings.push(format!(
            "Observed platform '{}' is outside supported platforms {:?}.",
            obs.execution_environment.platform, supported_platforms
        ));
    }

    if !obs.produced_by_trusted_runner {
        rejection_codes.push("SELF_ATTESTATION_REJECTED".to_string());
        findings.push(
            "Observation was not produced by the trusted isolated verification runner; a digest or producer assertion is not independent verification."
                .to_string(),
        );
    }

    let expected_attestation = compute_verification_runner_attestation(
        &obligation.obligation_id,
        obs.provider,
        &obs.provider_revision,
        &obs.observed_executable_sha256,
        &obs.observed_toolchain_digest,
        &obs.observed_property_digest,
        &obs.observed_input_digests,
        obs.exit_code,
        obs.counterexample_found,
        &obs.counterexample_trace,
        &obs.stdout,
        &obs.stderr,
    );
    if obs.runner_attestation_sha256 != expected_attestation {
        rejection_codes.push("RUNNER_ATTESTATION_MISMATCH".to_string());
        findings.push(
            "Trusted runner attestation digest mismatch; observation cannot be accepted as independent verification."
                .to_string(),
        );
    }

    if obs.observed_executable_sha256 != pinned.executable_sha256 {
        rejection_codes.push("EXECUTABLE_SHA256_MISMATCH".to_string());
        findings.push(
            "Observed checker executable SHA-256 does not match pinned trusted binary digest."
                .to_string(),
        );
    }

    // 5. Resource ceiling & infrastructure checks.
    let eff_timeout_ms = cfg
        .resource_ceiling
        .timeout_secs
        .min(obligation.resource_ceiling.timeout_secs)
        .saturating_mul(1000);
    let eff_memory_mib = cfg
        .resource_ceiling
        .max_memory_mib
        .min(obligation.resource_ceiling.max_memory_mib);
    let eff_output_bytes = cfg
        .resource_ceiling
        .max_output_bytes
        .min(obligation.resource_ceiling.max_output_bytes);

    let mut infra_failure = false;
    if obs.sandbox_unavailable {
        infra_failure = true;
        rejection_codes.push("SANDBOX_UNAVAILABLE".to_string());
        findings.push("Isolated verification sandbox was unavailable on host.".to_string());
    }
    if obs.timed_out || obs.runtime_ms > eff_timeout_ms {
        infra_failure = true;
        rejection_codes.push("TIMEOUT_EXCEEDED".to_string());
        findings.push(format!(
            "Verification run exceeded timeout ceiling ({} ms > {} ms).",
            obs.runtime_ms, eff_timeout_ms
        ));
    }
    if obs.resource_ceiling_exceeded
        || obs.memory_mib > eff_memory_mib
        || obs.output_bytes > eff_output_bytes
    {
        infra_failure = true;
        rejection_codes.push("RESOURCE_CEILING_EXCEEDED".to_string());
        findings.push(format!(
            "Verification run exceeded memory/output ceiling (memory={} MiB / {}, output={} B / {}).",
            obs.memory_mib, eff_memory_mib, obs.output_bytes, eff_output_bytes
        ));
    }

    // 6. Provenance & dependency drift checks (stale/inapplicable).
    let mut drifted = false;
    if obs.provider_revision != canonical_pin {
        drifted = true;
        rejection_codes.push("PROVIDER_REVISION_DRIFT".to_string());
        findings.push(format!(
            "Observed provider revision '{}' does not match pinned '{}'.",
            obs.provider_revision, canonical_pin
        ));
    }
    if obs.checker_version != pinned.checker_version
        || obs.checker_version != obligation.expected_checker_version
    {
        drifted = true;
        rejection_codes.push("CHECKER_VERSION_DRIFT".to_string());
        findings.push(format!(
            "Observed checker version '{}' does not match pinned '{}'.",
            obs.checker_version, pinned.checker_version
        ));
    }
    if obs.observed_toolchain_digest != obligation.expected_toolchain_digest
        || obs.execution_environment.toolchain_digest != obligation.expected_toolchain_digest
    {
        drifted = true;
        rejection_codes.push("TOOLCHAIN_DIGEST_DRIFT".to_string());
        findings.push("Observed toolchain digest drifted from obligation expectation.".to_string());
    }
    if obs.observed_property_digest != obligation.subject.property_digest {
        drifted = true;
        rejection_codes.push("PROPERTY_DIGEST_DRIFT_OR_WEAKENED".to_string());
        findings.push(
            "Observed property/specification digest does not match accepted obligation property_digest."
                .to_string(),
        );
    }
    if obs.observed_input_digests != obligation.input_digests {
        drifted = true;
        rejection_codes.push("INPUT_DIGEST_DRIFT".to_string());
        findings.push(
            "Observed model/fixture/config/schedule digests drifted from obligation.".to_string(),
        );
    }

    // 7. Prior-evidence anti-downgrade checks (assumptions & exploration budget).
    let effective_budget = obs
        .observed_budget
        .clone()
        .or_else(|| obligation.exploration_budget.clone());
    if let Some(prior) = &obligation.prior_evidence_baseline {
        if prior.property_digest != obligation.subject.property_digest {
            rejection_codes.push("PRIOR_PROPERTY_WEAKENED".to_string());
            findings.push(format!(
                "Obligation property digest differs from prior evidence '{}' baseline without explicit supersession.",
                prior.evidence_id
            ));
        }
        let prior_assumptions: BTreeSet<&str> =
            prior.assumptions.iter().map(|s| s.as_str()).collect();
        let added_assumptions: Vec<&String> = obligation
            .assumptions
            .iter()
            .filter(|a| !prior_assumptions.contains(a.as_str()))
            .collect();
        if !added_assumptions.is_empty() {
            rejection_codes.push("ASSUMPTION_DOWNGRADE_REJECTED".to_string());
            findings.push(format!(
                "Candidate introduced {} weaker/additional assumption(s) not present in prior baseline '{}': {:?}",
                added_assumptions.len(),
                prior.evidence_id,
                added_assumptions
            ));
        }
        if let Some(budget) = &effective_budget {
            let step_shrunk = prior
                .min_steps
                .is_some_and(|min_s| budget.max_steps < min_s);
            let sched_shrunk = prior
                .min_schedules
                .is_some_and(|min_sc| budget.max_schedules < min_sc);
            let depth_shrunk = prior
                .min_depth
                .is_some_and(|min_d| budget.max_depth < min_d);
            if step_shrunk || sched_shrunk || depth_shrunk {
                rejection_codes.push("BUDGET_DOWNGRADED_REJECTED".to_string());
                findings.push(format!(
                    "Exploration budget was silently reduced below prior evidence '{}' floor.",
                    prior.evidence_id
                ));
            }
        }
    }

    if let (Some(expected_budget), Some(obs_budget)) =
        (&obligation.exploration_budget, &obs.observed_budget)
    {
        let min_steps = expected_budget
            .minimum_required_steps
            .unwrap_or(expected_budget.max_steps);
        let min_schedules = expected_budget
            .minimum_required_schedules
            .unwrap_or(expected_budget.max_schedules);
        if obs_budget.max_steps < min_steps
            || obs_budget.max_schedules < min_schedules
            || obs_budget.max_depth < expected_budget.max_depth
        {
            rejection_codes.push("BUDGET_DOWNGRADED_REJECTED".to_string());
            findings.push(
                "Observed exploration budget is smaller than the declared obligation minimum budget."
                    .to_string(),
            );
        }
    }

    // 8. Vacuous proof / admitted hole detection.
    let hole_hits = detect_vacuous_or_admitted_holes(
        obligation.provider,
        &obs.stdout,
        &obs.stderr,
        obs.vacuous_or_admitted_hole_detected,
    );
    if !hole_hits.is_empty() {
        rejection_codes.push("VACUOUS_OR_ADMITTED_HOLE_REJECTED".to_string());
        findings.extend(hole_hits);
    }

    // 9. Classify exact outcome into one of the 6 non-collapsing assurance classes.
    // Check integrity / trust / infrastructure failures first so fabricated or
    // unpinned runs can never claim ObservedCounterexample or positive assurance.
    let has_hard_trust_or_infra = infra_failure
        || rejection_codes.iter().any(|c| {
            matches!(
                c.as_str(),
                "INVALID_SCHEMA"
                    | "INCOMPLETE_SUBJECT_BINDING"
                    | "CANDIDATE_DEFINED_CHECKER_FORBIDDEN"
                    | "NETWORK_INSTALL_FORBIDDEN"
                    | "PRODUCTION_CREDENTIALS_FORBIDDEN"
                    | "NETWORK_ISOLATION_REQUIRED"
                    | "INVALID_RESOURCE_CEILING"
                    | "INVALID_CONFIG_RESOURCE_CEILING"
                    | "SUPPLY_CHAIN_OR_LICENSE_UNREVIEWED"
                    | "UNPINNED_PROVIDER_REVISION"
                    | "PROVIDER_MISMATCH"
                    | "SELF_ATTESTATION_REJECTED"
                    | "RUNNER_ATTESTATION_MISMATCH"
                    | "EXECUTABLE_SHA256_MISMATCH"
            )
        });

    if has_hard_trust_or_infra {
        return build_record(
            VerificationAssuranceClass::InfrastructureOrCheckerFailure,
            pinned.tcb_audit_status,
            pinned.spec_review_status,
            obs.observed_executable_sha256.clone(),
            obs.checker_version.clone(),
            obs.provider_revision.clone(),
            obs.observed_toolchain_digest.clone(),
            effective_budget,
            limitations,
            rejection_codes,
            findings,
            obs.evidence_refs.clone(),
        );
    }

    if drifted {
        return build_record(
            VerificationAssuranceClass::StaleOrInapplicable,
            pinned.tcb_audit_status,
            pinned.spec_review_status,
            obs.observed_executable_sha256.clone(),
            obs.checker_version.clone(),
            obs.provider_revision.clone(),
            obs.observed_toolchain_digest.clone(),
            effective_budget,
            limitations,
            rejection_codes,
            findings,
            obs.evidence_refs.clone(),
        );
    }

    // Trusted counterexample takes precedence as an actionable falsification
    // finding (even if exit_code != 0, which checkers often return on violation).
    if obs.counterexample_found {
        if obs.counterexample_trace.is_empty() {
            rejection_codes.push("NON_REPLAYABLE_COUNTEREXAMPLE".to_string());
            findings.push(
                "Counterexample reported without minimized replay trace; classified as incomplete_or_unsupported."
                    .to_string(),
            );
            return build_record(
                VerificationAssuranceClass::IncompleteOrUnsupported,
                pinned.tcb_audit_status,
                pinned.spec_review_status,
                obs.observed_executable_sha256.clone(),
                obs.checker_version.clone(),
                obs.provider_revision.clone(),
                obs.observed_toolchain_digest.clone(),
                effective_budget,
                limitations,
                rejection_codes,
                findings,
                obs.evidence_refs.clone(),
            );
        }
        findings.push(format!(
            "Minimized deterministic counterexample observed ({} trace step(s), replay_id={}).",
            obs.counterexample_trace.len(),
            replay_handle.replay_id
        ));
        return build_record(
            VerificationAssuranceClass::ObservedCounterexample,
            pinned.tcb_audit_status,
            pinned.spec_review_status,
            obs.observed_executable_sha256.clone(),
            obs.checker_version.clone(),
            obs.provider_revision.clone(),
            obs.observed_toolchain_digest.clone(),
            effective_budget,
            limitations,
            rejection_codes,
            findings,
            obs.evidence_refs.clone(),
        );
    }

    if let Some(reason) = &obs.unsupported_reason {
        rejection_codes.push("UNSUPPORTED_SUBSET_OR_TARGET".to_string());
        findings.push(format!(
            "Provider reported unsupported/inconclusive: {reason}"
        ));
        return build_record(
            VerificationAssuranceClass::IncompleteOrUnsupported,
            pinned.tcb_audit_status,
            pinned.spec_review_status,
            obs.observed_executable_sha256.clone(),
            obs.checker_version.clone(),
            obs.provider_revision.clone(),
            obs.observed_toolchain_digest.clone(),
            effective_budget,
            limitations,
            rejection_codes,
            findings,
            obs.evidence_refs.clone(),
        );
    }

    if !rejection_codes.is_empty() {
        return build_record(
            VerificationAssuranceClass::IncompleteOrUnsupported,
            pinned.tcb_audit_status,
            pinned.spec_review_status,
            obs.observed_executable_sha256.clone(),
            obs.checker_version.clone(),
            obs.provider_revision.clone(),
            obs.observed_toolchain_digest.clone(),
            effective_budget,
            limitations,
            rejection_codes,
            findings,
            obs.evidence_refs.clone(),
        );
    }

    if obs.exit_code != 0 {
        rejection_codes.push("CHECKER_NONZERO_EXIT".to_string());
        findings.push(format!(
            "Verification checker exited with non-zero status {} without counterexample.",
            obs.exit_code
        ));
        return build_record(
            VerificationAssuranceClass::InfrastructureOrCheckerFailure,
            pinned.tcb_audit_status,
            pinned.spec_review_status,
            obs.observed_executable_sha256.clone(),
            obs.checker_version.clone(),
            obs.provider_revision.clone(),
            obs.observed_toolchain_digest.clone(),
            effective_budget,
            limitations,
            rejection_codes,
            findings,
            obs.evidence_refs.clone(),
        );
    }

    // Positive assurance path: strictly separate Anneal theorem vs Tear bounded exploration.
    match obligation.provider {
        VerificationProviderId::Anneal => {
            if obs.stdout.trim().is_empty() && obs.stderr.trim().is_empty() {
                rejection_codes.push("EMPTY_CHECKER_DIAGNOSTICS".to_string());
                findings.push(
                    "Exit code 0 without explicit checker diagnostics is insufficient for machine_checked_theorem."
                        .to_string(),
                );
                return build_record(
                    VerificationAssuranceClass::IncompleteOrUnsupported,
                    pinned.tcb_audit_status,
                    pinned.spec_review_status,
                    obs.observed_executable_sha256.clone(),
                    obs.checker_version.clone(),
                    obs.provider_revision.clone(),
                    obs.observed_toolchain_digest.clone(),
                    effective_budget,
                    limitations,
                    rejection_codes,
                    findings,
                    obs.evidence_refs.clone(),
                );
            }
            findings.push(format!(
                "Machine-checked theorem recorded for '{}' under {} declared assumption(s) (conditional on accepted specification & TCB audit; NOT unconditional whole-program proof).",
                obligation.property_name,
                obligation.assumptions.len()
            ));
            build_record(
                VerificationAssuranceClass::MachineCheckedTheorem,
                pinned.tcb_audit_status,
                pinned.spec_review_status,
                obs.observed_executable_sha256.clone(),
                obs.checker_version.clone(),
                obs.provider_revision.clone(),
                obs.observed_toolchain_digest.clone(),
                effective_budget,
                limitations,
                rejection_codes,
                findings,
                obs.evidence_refs.clone(),
            )
        }
        VerificationProviderId::Tear => {
            let Some(budget) = effective_budget.as_ref() else {
                rejection_codes.push("MISSING_EXPLORATION_BUDGET".to_string());
                findings.push(
                    "Bounded deterministic exploration requires explicit exploration budget and measured coverage."
                        .to_string(),
                );
                return build_record(
                    VerificationAssuranceClass::IncompleteOrUnsupported,
                    pinned.tcb_audit_status,
                    pinned.spec_review_status,
                    obs.observed_executable_sha256.clone(),
                    obs.checker_version.clone(),
                    obs.provider_revision.clone(),
                    obs.observed_toolchain_digest.clone(),
                    effective_budget,
                    limitations,
                    rejection_codes,
                    findings,
                    obs.evidence_refs.clone(),
                );
            };
            if budget.observed_states_explored == 0 && budget.observed_transitions_covered == 0 {
                rejection_codes.push("ZERO_EXPLORATION_COVERAGE".to_string());
                findings.push(
                    "Bounded exploration reported zero explored states and zero covered transitions; rejected as incomplete_or_unsupported."
                        .to_string(),
                );
                return build_record(
                    VerificationAssuranceClass::IncompleteOrUnsupported,
                    pinned.tcb_audit_status,
                    pinned.spec_review_status,
                    obs.observed_executable_sha256.clone(),
                    obs.checker_version.clone(),
                    obs.provider_revision.clone(),
                    obs.observed_toolchain_digest.clone(),
                    effective_budget,
                    limitations,
                    rejection_codes,
                    findings,
                    obs.evidence_refs.clone(),
                );
            }
            findings.push(format!(
                "Bounded deterministic exploration completed with no counterexample within bounds (states={}, transitions={}, max_steps={}, max_schedules={}); explicitly NOT a universal mathematical proof.",
                budget.observed_states_explored,
                budget.observed_transitions_covered,
                budget.max_steps,
                budget.max_schedules
            ));
            build_record(
                VerificationAssuranceClass::BoundedDeterministicExploration,
                pinned.tcb_audit_status,
                pinned.spec_review_status,
                obs.observed_executable_sha256.clone(),
                obs.checker_version.clone(),
                obs.provider_revision.clone(),
                obs.observed_toolchain_digest.clone(),
                effective_budget,
                limitations,
                rejection_codes,
                findings,
                obs.evidence_refs.clone(),
            )
        }
    }
}

/// Evaluate dependency-based applicability of a persisted verification evidence
/// record against the current repository, commit/tree, property, model, config,
/// toolchain, provider revision, and custody state.
///
/// Any change transitions the effective class to `StaleOrInapplicable` while
/// preserving the historical evidence record intact.
pub fn evaluate_verification_applicability(
    record: &VerificationEvidenceRecord,
    current: &CurrentVerificationContext,
) -> VerificationApplicability {
    let mut reasons = Vec::new();

    if compute_evidence_record_digest(record) != record.record_digest {
        reasons.push("RECORD_DIGEST_TAMPERED".to_string());
    }
    if record.custody_revoked || current.custody_revoked {
        reasons.push("CUSTODY_REVOKED".to_string());
    }
    if record.subject.repository_id != current.repository_id {
        reasons.push("REPOSITORY_ID_CHANGED".to_string());
    }
    if record.subject.commit_sha != current.commit_sha {
        reasons.push("COMMIT_SHA_CHANGED".to_string());
    }
    if record.subject.tree_sha != current.tree_sha {
        reasons.push("TREE_SHA_CHANGED".to_string());
    }
    if record.subject.property_digest != current.property_digest {
        reasons.push("PROPERTY_DIGEST_CHANGED".to_string());
    }
    if record.input_digests.model_digest != current.model_digest {
        reasons.push("MODEL_DIGEST_CHANGED".to_string());
    }
    if record.input_digests.config_digest != current.config_digest {
        reasons.push("CONFIG_DIGEST_CHANGED".to_string());
    }
    if record.toolchain_digest != current.toolchain_digest {
        reasons.push("TOOLCHAIN_DIGEST_CHANGED".to_string());
    }
    if record.provider_revision != current.provider_revision {
        reasons.push("PROVIDER_REVISION_CHANGED".to_string());
    }

    let applicable = reasons.is_empty();
    let effective_class = if applicable {
        record.assurance_class
    } else {
        VerificationAssuranceClass::StaleOrInapplicable
    };

    VerificationApplicability {
        evidence_id: record.evidence_id.clone(),
        recorded_class: record.assurance_class,
        effective_class,
        applicable,
        invalidation_reasons: reasons,
        historical_record_preserved: true,
    }
}

/// Canonical proof-judgment consumption for an explicitly accepted obligation.
///
/// Preserves strict orthogonality:
/// - `decapod validate` passes never imply verification (`validate_pass_implies_verification = false`)
/// - verifier success never grants validation/release readiness (`grants_validation_or_release_readiness = false`)
/// - unaccepted obligations never automatically consume verifier output
/// - bounded exploration can never satisfy an obligation requiring a machine-checked theorem
/// - failed/incomplete verification is retained as its own finding.
pub fn consume_verification_evidence_for_obligation(
    record: &VerificationEvidenceRecord,
    current: &CurrentVerificationContext,
    accepted: &AcceptedProofObligationRequirement,
) -> ObligationEvidenceJudgment {
    let mut rejection_reasons = Vec::new();
    let applicability = evaluate_verification_applicability(record, current);

    if !accepted.explicitly_accepted {
        rejection_reasons.push(
            "OBLIGATION_NOT_EXPLICITLY_ACCEPTED: verifier output is never automatically accepted"
                .to_string(),
        );
    }
    if accepted.obligation_id != record.obligation_id {
        rejection_reasons.push(format!(
            "OBLIGATION_ID_MISMATCH: expected '{}', got '{}'",
            accepted.obligation_id, record.obligation_id
        ));
    }
    if !applicability.applicable {
        rejection_reasons.extend(applicability.invalidation_reasons.clone());
    }

    let effective_class = applicability.effective_class;
    if !accepted
        .required_assurance_classes
        .contains(&effective_class)
    {
        rejection_reasons.push(format!(
            "ASSURANCE_CLASS_MISMATCH: effective class '{}' is not admitted by accepted obligation requirements {:?}",
            effective_class.as_str(),
            accepted
                .required_assurance_classes
                .iter()
                .map(|c| c.as_str())
                .collect::<Vec<_>>()
        ));
    }
    if effective_class.is_negative_or_incomplete() {
        rejection_reasons.push(format!(
            "NON_POSITIVE_ASSURANCE_CLASS: '{}' cannot satisfy positive proof obligation",
            effective_class.as_str()
        ));
    }
    if accepted.require_reviewed_tcb
        && record.tcb_audit_status != ReviewAuditStatus::IndependentlyReviewed
    {
        rejection_reasons.push(format!(
            "TCB_AUDIT_REQUIRED_NOT_ESTABLISHED: current status is {:?}",
            record.tcb_audit_status
        ));
    }
    if accepted.require_reviewed_spec
        && record.spec_review_status != ReviewAuditStatus::IndependentlyReviewed
    {
        rejection_reasons.push(format!(
            "SPEC_REVIEW_REQUIRED_NOT_ESTABLISHED: current status is {:?}",
            record.spec_review_status
        ));
    }

    let retained_finding = if effective_class.is_negative_or_incomplete() {
        Some(format!(
            "Retained verification finding [{}]: {}",
            effective_class.as_str(),
            if record.findings.is_empty() {
                "no diagnostic summary".to_string()
            } else {
                record.findings.join(" | ")
            }
        ))
    } else {
        None
    };

    ObligationEvidenceJudgment {
        schema: VERIFICATION_LANE_SCHEMA.to_string(),
        obligation_id: accepted.obligation_id.clone(),
        evidence_id: record.evidence_id.clone(),
        satisfied: rejection_reasons.is_empty(),
        effective_assurance_class: effective_class,
        grants_validation_or_release_readiness: false,
        validate_pass_implies_verification: false,
        ordinary_validate_unchanged: true,
        rejection_reasons,
        retained_finding,
    }
}

/// Bridge a `#2381` Google Anneal `AnnealEvidenceEnvelope` onto the canonical
/// `#2380` `VerificationEvidenceRecord` without collapsing assurance semantics.
///
/// Exact mapping:
/// - `CheckedTheoremConditional` -> `MachineCheckedTheorem` (conditional on
///   accepted specification and TCB audit; `is_universal_proof_unconditional: false`)
/// - `ScopedOrIncomplete | UnprovedOrUnsupported | WeakenedOrVacuousSpec` ->
///   `IncompleteOrUnsupported` with explicit disposition reason and limitations
/// - `CheckerOrInfrastructureFailure` -> `InfrastructureOrCheckerFailure`
/// - `StaleOrInapplicable` -> `StaleOrInapplicable`
///
/// Always preserves `tcb_audit_status`, `spec_review_status`, and
/// `grants_validation_or_release_readiness: false`.
pub fn bridge_anneal_evidence_envelope(env: &AnnealEvidenceEnvelope) -> VerificationEvidenceRecord {
    let mut rejection_codes = env.rejection_codes.clone();
    let mut limitations = VerificationProviderId::Anneal.baseline_limitations();

    let assurance_class = match env.disposition {
        AnnealAssuranceDisposition::CheckedTheoremConditional => {
            VerificationAssuranceClass::MachineCheckedTheorem
        }
        AnnealAssuranceDisposition::ScopedOrIncomplete => {
            limitations.push(
                "ANNEAL_SCOPED_OR_INCOMPLETE: proof succeeded only in reduced scope, with taint, or with incomplete coverage; never promoted to MachineCheckedTheorem."
                    .to_string(),
            );
            if rejection_codes.is_empty() {
                rejection_codes.push("ANNEAL_SCOPED_OR_INCOMPLETE".to_string());
            }
            VerificationAssuranceClass::IncompleteOrUnsupported
        }
        AnnealAssuranceDisposition::UnprovedOrUnsupported => {
            limitations.push(
                "ANNEAL_UNPROVED_OR_UNSUPPORTED: theorem was unproved or host/Rust profile is unsupported."
                    .to_string(),
            );
            if rejection_codes.is_empty() {
                rejection_codes.push("ANNEAL_UNPROVED_OR_UNSUPPORTED".to_string());
            }
            VerificationAssuranceClass::IncompleteOrUnsupported
        }
        AnnealAssuranceDisposition::WeakenedOrVacuousSpec => {
            limitations.push(
                "ANNEAL_WEAKENED_OR_VACUOUS_SPEC: specification was weakened, vacuous, or diverged from the independently accepted property specification."
                    .to_string(),
            );
            if rejection_codes.is_empty() {
                rejection_codes.push("ANNEAL_WEAKENED_OR_VACUOUS_SPEC".to_string());
            }
            VerificationAssuranceClass::IncompleteOrUnsupported
        }
        AnnealAssuranceDisposition::CheckerOrInfrastructureFailure => {
            if rejection_codes.is_empty() {
                rejection_codes.push("ANNEAL_CHECKER_OR_INFRASTRUCTURE_FAILURE".to_string());
            }
            VerificationAssuranceClass::InfrastructureOrCheckerFailure
        }
        AnnealAssuranceDisposition::StaleOrInapplicable => {
            if rejection_codes.is_empty() {
                rejection_codes.push("ANNEAL_STALE_OR_INAPPLICABLE".to_string());
            }
            VerificationAssuranceClass::StaleOrInapplicable
        }
    };

    let tcb_audit_status = if env.tcb_audit_completed {
        ReviewAuditStatus::IndependentlyReviewed
    } else {
        limitations.push(
            "TCB audit status is Unreviewed; Google Anneal TCB audit has not been established."
                .to_string(),
        );
        ReviewAuditStatus::Unreviewed
    };
    let spec_review_status = if env.review_surface_complete {
        ReviewAuditStatus::IndependentlyReviewed
    } else {
        limitations.push(
            "Specification review surface is incomplete (Unreviewed); deferred review obligations remain."
                .to_string(),
        );
        ReviewAuditStatus::Unreviewed
    };

    for item in &env.deferred_review_surface {
        limitations.push(format!("deferred_review_surface: {item}"));
    }
    for taint in &env.taint_reasons {
        limitations.push(format!("anneal_taint: {taint}"));
    }

    let scope_kind = match env.verified_scope_kind.as_deref() {
        Some("crate") => VerificationScopeKind::ImplementationLinkedSubset,
        _ => VerificationScopeKind::FunctionOrModuleSubset,
    };
    let commit_sha = env.candidate_commit_sha.clone();
    let tree_sha = env
        .capture_sha256
        .clone()
        .unwrap_or_else(|| commit_sha.clone());
    let property_digest = env
        .specification_manifest_sha256
        .clone()
        .unwrap_or_else(|| env.property_id.clone());
    let model_digest = env.model_manifest_sha256.clone().unwrap_or_default();
    let toolchain_digest = env
        .lean_toolchain
        .clone()
        .unwrap_or_else(|| env.upstream_metadata.lean_toolchain.clone());
    let provider_revision = env.upstream_metadata.pinned_commit.clone();
    let target_platform = env
        .target_triple
        .clone()
        .unwrap_or_else(|| env.upstream_metadata.supported_target.clone());
    let isolation_boundary = env
        .elaboration_sandbox
        .clone()
        .unwrap_or_else(|| "none".to_string());

    let config_digest = sha256_hex(
        format!(
            "anneal.v3|{}|{}|{}",
            target_platform,
            isolation_boundary,
            env.specification_declaration.as_deref().unwrap_or("")
        )
        .as_bytes(),
    );

    let mut additional_digests = BTreeMap::new();
    additional_digests.insert(
        "anneal_disposition".to_string(),
        anneal_disposition_as_str(env.disposition).to_string(),
    );
    additional_digests.insert(
        "anneal_execution_origin".to_string(),
        format!("{:?}", env.execution_origin),
    );
    if let Some(ref receipt_sha) = env.receipt_sha256 {
        additional_digests.insert("anneal_receipt_sha256".to_string(), receipt_sha.clone());
    }
    if let Some(ref theorem_root) = env.canonical_theorem_root {
        additional_digests.insert(
            "anneal_canonical_theorem_root".to_string(),
            theorem_root.clone(),
        );
    }
    if let Some(ref spec_decl) = env.specification_declaration {
        additional_digests.insert(
            "anneal_specification_declaration".to_string(),
            spec_decl.clone(),
        );
    }

    let mut assumptions = env.assumptions.clone();
    for axiom in &env.axioms {
        assumptions.push(format!("lean_axiom:{axiom}"));
    }

    let mut evidence_refs = vec![
        format!("anneal:property:{}", env.property_id),
        format!("anneal:symbol:{}", env.rust_symbol_path),
    ];
    if let Some(ref receipt_sha) = env.receipt_sha256 {
        evidence_refs.push(format!("anneal:receipt:sha256:{receipt_sha}"));
    }

    let replay_id = env
        .receipt_sha256
        .as_ref()
        .map(|sha| format!("anneal_v3_{}", &sha[..16.min(sha.len())]))
        .unwrap_or_else(|| format!("anneal_v3_{}", env.property_id));
    let deterministic_replay_digest = compute_replay_digest(
        VerificationProviderId::Anneal,
        &provider_revision,
        &commit_sha,
        &tree_sha,
        &property_digest,
        None,
        &[],
    );

    let evidence_id = format!("vle_{}", crate::core::ulid::new_ulid().to_ascii_lowercase());
    let mut record = VerificationEvidenceRecord {
        schema: VERIFICATION_LANE_SCHEMA.to_string(),
        evidence_id,
        obligation_id: env.property_id.clone(),
        property_name: env.rust_symbol_path.clone(),
        recorded_at: now_epoch_iso(),
        assurance_class,
        is_universal_proof_unconditional: false,
        claims_whole_program_correctness: false,
        grants_validation_or_release_readiness: false,
        tcb_audit_status,
        spec_review_status,
        subject: VerificationSubjectBinding {
            repository_id: "decapod".to_string(),
            commit_sha: commit_sha.clone(),
            tree_sha: tree_sha.clone(),
            immutable_candidate_capture: env.capture_sha256.clone(),
            accepted_intent_ref: format!("anneal:spec:{}", env.property_id),
            specification_revision: env
                .specification_declaration
                .clone()
                .unwrap_or_else(|| env.property_id.clone()),
            property_digest: property_digest.clone(),
            declared_scope: env
                .verified_scope_kind
                .clone()
                .unwrap_or_else(|| env.rust_symbol_path.clone()),
            scope_kind,
            claims_whole_program_correctness: false,
        },
        provider_id: VerificationProviderId::Anneal,
        provider_revision: provider_revision.clone(),
        checker_version: format!("anneal-{}", env.upstream_metadata.pinned_version),
        executable_sha256: env
            .capture_binary_sha256
            .clone()
            .unwrap_or_else(|| "unconfigured".to_string()),
        toolchain_digest: toolchain_digest.clone(),
        execution_environment: VerificationExecutionEnvironment {
            platform: target_platform,
            isolation_boundary,
            production_credentials_present: false,
            network_access_disabled: true,
            toolchain_digest,
        },
        input_digests: VerificationInputDigests {
            model_digest,
            fixture_digest: env.receipt_sha256.clone(),
            config_digest,
            schedule_digest: None,
            additional_digests,
        },
        determinism_boundary: DeterminismBoundary {
            controlled_effects: vec![
                "lean4_kernel_replay".to_string(),
                "pinned_specification_manifest_sha256".to_string(),
            ],
            uncontrolled_effects: Vec::new(),
            host_coverage_notes: vec![format!(
                "Anneal supported profile: {} (origin={:?})",
                env.upstream_metadata.supported_profile, env.execution_origin
            )],
            reproducibility_distinct_from_correctness: true,
        },
        exploration_budget: None,
        assumptions,
        limitations,
        rejection_codes,
        findings: env.details.clone(),
        replay_handle: VerificationReplayHandle {
            replay_id,
            provider: VerificationProviderId::Anneal,
            provider_revision,
            commit_sha,
            tree_sha,
            property_digest,
            schedule_seed: None,
            minimized_trace: Vec::new(),
            replay_args: vec![
                "anneal".to_string(),
                "--property".to_string(),
                env.property_id.clone(),
            ],
            deterministic_replay_digest,
        },
        evidence_refs,
        record_digest: String::new(),
        custody_revoked: false,
    };
    record.record_digest = compute_evidence_record_digest(&record);
    record
}

/// Bridge a `#2382` Anomaly Tear `TearExplorationResult` onto the canonical
/// `#2380` `VerificationEvidenceRecord` without collapsing assurance semantics.
///
/// Exact mapping:
/// - `BoundedExplorationNoCounterexample` -> `BoundedDeterministicExploration`
/// - `CounterexampleObserved` -> `ObservedCounterexample` carrying the exact
///   `tpbt1_decapod_` replay handle
/// - `InconclusiveOrUnsupported` -> `IncompleteOrUnsupported`
/// - `InfrastructureOrUsageFailure` -> `InfrastructureOrCheckerFailure`
/// - `StaleOrInapplicable` -> `StaleOrInapplicable`
///
/// Always preserves `DeterminismBoundary`, `ExplorationBudget`, and
/// `grants_validation_or_release_readiness: false`.
pub fn bridge_tear_exploration_result(res: &TearExplorationResult) -> VerificationEvidenceRecord {
    let mut rejection_codes = res.rejection_reasons.clone();
    let mut limitations = VerificationProviderId::Tear.baseline_limitations();
    limitations.push(
        "TEAR_BOUNDED_EXPLORATION_ONLY: bounded deterministic exploration is not an exhaustive or universal proof (is_exhaustive_proof=false)."
            .to_string(),
    );

    let assurance_class = match res.disposition {
        TearAssuranceDisposition::BoundedExplorationNoCounterexample => {
            VerificationAssuranceClass::BoundedDeterministicExploration
        }
        TearAssuranceDisposition::CounterexampleObserved => {
            VerificationAssuranceClass::ObservedCounterexample
        }
        TearAssuranceDisposition::InconclusiveOrUnsupported => {
            if rejection_codes.is_empty() {
                rejection_codes.push("TEAR_INCONCLUSIVE_OR_UNSUPPORTED".to_string());
            }
            VerificationAssuranceClass::IncompleteOrUnsupported
        }
        TearAssuranceDisposition::InfrastructureOrUsageFailure => {
            if rejection_codes.is_empty() {
                rejection_codes.push("TEAR_INFRASTRUCTURE_OR_USAGE_FAILURE".to_string());
            }
            VerificationAssuranceClass::InfrastructureOrCheckerFailure
        }
        TearAssuranceDisposition::StaleOrInapplicable => {
            if rejection_codes.is_empty() {
                rejection_codes.push("TEAR_STALE_OR_INAPPLICABLE".to_string());
            }
            VerificationAssuranceClass::StaleOrInapplicable
        }
    };

    let mut controlled_effects = Vec::new();
    let mut uncontrolled_effects = res.boundary.uncontrolled_external_effects.clone();
    for entry in &res.boundary.controlled_boundaries {
        let label = format!("{:?}:{}:{}", entry.ring, entry.domain, entry.mechanism);
        if entry.controlled {
            controlled_effects.push(label);
        } else {
            uncontrolled_effects.push(label);
        }
    }

    let mut host_coverage_notes = Vec::new();
    for op in &res.boundary.real_exercised_operations {
        host_coverage_notes.push(format!("real_exercised: {op}"));
    }
    for stand_in in &res.boundary.external_stand_ins {
        host_coverage_notes.push(format!("external_stand_in: {stand_in}"));
    }
    for expectation in &res.boundary.reference_model_expectations {
        host_coverage_notes.push(format!("reference_model: {expectation}"));
    }

    let determinism_boundary = DeterminismBoundary {
        controlled_effects,
        uncontrolled_effects,
        host_coverage_notes,
        reproducibility_distinct_from_correctness: true,
    };

    let exploration_budget = ExplorationBudget {
        max_steps: res.run_bounds.max_steps_per_schedule as u64,
        max_schedules: res.run_bounds.max_schedules as u64,
        max_depth: res.run_bounds.max_steps_per_schedule as u64,
        seed_count: 1,
        observed_states_explored: res.coverage.reached_states as u64,
        observed_transitions_covered: res.coverage.transitions_executed as u64,
        observed_branches_covered: Some(res.coverage.distinct_operation_kinds.len() as u64),
        minimum_required_steps: None,
        minimum_required_schedules: None,
    };

    let commit_sha = res.candidate_sha.clone();
    let tree_sha = res.candidate_sha.clone();
    let property_digest = res.model_digest.clone();
    let provider_revision = res.provider_pinned_commit.clone();
    let toolchain_digest = format!("tear-cli-{}-{}", res.provider_version, provider_revision);
    let config_digest = sha256_hex(
        format!(
            "tear|{}|{}|{}|{}|{}",
            res.scheduler,
            res.seed,
            res.run_bounds.max_schedules,
            res.run_bounds.max_steps_per_schedule,
            res.run_bounds.max_shrink_trials
        )
        .as_bytes(),
    );

    let mut findings = Vec::new();
    let mut evidence_refs = res.evidence_refs.clone();
    let mut additional_digests = BTreeMap::new();
    additional_digests.insert(
        "tear_disposition".to_string(),
        tear_disposition_as_str(res.disposition).to_string(),
    );
    additional_digests.insert("tear_scheduler".to_string(), res.scheduler.clone());
    additional_digests.insert("tear_seed".to_string(), res.seed.to_string());

    let (replay_id, schedule_seed, minimized_trace, replay_args) =
        if let Some(ref cx) = res.counterexample {
            let trace: Vec<String> = cx
                .minimized_operations
                .iter()
                .map(|op| format!("{op:?}"))
                .collect();
            findings.push(format!(
                "COUNTEREXAMPLE [{}]: {} (minimized {} -> {} steps, replay_token={})",
                cx.violated_invariant_id,
                cx.violation_detail,
                cx.original_step_count,
                cx.minimized_step_count,
                cx.replay_token.token
            ));
            evidence_refs.push(format!("tear:replay_token:{}", cx.replay_token.token));
            additional_digests.insert(
                "tear_violated_invariant_id".to_string(),
                cx.violated_invariant_id.clone(),
            );
            additional_digests.insert(
                "tear_replay_token_digest".to_string(),
                cx.replay_token.digest_sha256.clone(),
            );
            (
                cx.replay_token.token.clone(),
                Some(cx.replay_token.seed),
                trace,
                vec![
                    "replay".to_string(),
                    "--token".to_string(),
                    cx.replay_token.token.clone(),
                ],
            )
        } else {
            let short_model = &res.model_digest[..12.min(res.model_digest.len())];
            (
                format!("tear_seed_{}_{}", res.seed, short_model),
                Some(res.seed),
                Vec::new(),
                vec![
                    "explore".to_string(),
                    "--seed".to_string(),
                    res.seed.to_string(),
                    "--scheduler".to_string(),
                    res.scheduler.clone(),
                ],
            )
        };

    let schedule_digest = Some(sha256_hex(
        format!("{}:{}:{}", res.scheduler, res.seed, replay_id).as_bytes(),
    ));
    let deterministic_replay_digest = compute_replay_digest(
        VerificationProviderId::Tear,
        &provider_revision,
        &commit_sha,
        &tree_sha,
        &property_digest,
        schedule_seed,
        &minimized_trace,
    );

    let evidence_id = format!("vle_{}", crate::core::ulid::new_ulid().to_ascii_lowercase());
    let mut record = VerificationEvidenceRecord {
        schema: VERIFICATION_LANE_SCHEMA.to_string(),
        evidence_id,
        obligation_id: format!("tear:{}", res.scope),
        property_name: res.scope.clone(),
        recorded_at: now_epoch_iso(),
        assurance_class,
        is_universal_proof_unconditional: false,
        claims_whole_program_correctness: false,
        grants_validation_or_release_readiness: false,
        tcb_audit_status: ReviewAuditStatus::Unreviewed,
        spec_review_status: ReviewAuditStatus::Unreviewed,
        subject: VerificationSubjectBinding {
            repository_id: "decapod".to_string(),
            commit_sha: commit_sha.clone(),
            tree_sha: tree_sha.clone(),
            immutable_candidate_capture: None,
            accepted_intent_ref: format!("tear:scope:{}", res.scope),
            specification_revision: res.model_digest.clone(),
            property_digest: property_digest.clone(),
            declared_scope: res.scope.clone(),
            scope_kind: VerificationScopeKind::BoundedStateMachineExploration,
            claims_whole_program_correctness: false,
        },
        provider_id: VerificationProviderId::Tear,
        provider_revision: provider_revision.clone(),
        checker_version: format!("tear-{}", res.provider_version),
        executable_sha256: "in_process_decapod_tear_pilot".to_string(),
        toolchain_digest: toolchain_digest.clone(),
        execution_environment: VerificationExecutionEnvironment {
            platform: current_host_platform(),
            isolation_boundary: "disposable_tempdir_sqlite_ring3".to_string(),
            production_credentials_present: false,
            network_access_disabled: true,
            toolchain_digest,
        },
        input_digests: VerificationInputDigests {
            model_digest: res.model_digest.clone(),
            fixture_digest: None,
            config_digest,
            schedule_digest,
            additional_digests,
        },
        determinism_boundary,
        exploration_budget: Some(exploration_budget),
        assumptions: vec![
            format!("scheduler={}", res.scheduler),
            format!("seed={}", res.seed),
            format!("max_schedules={}", res.run_bounds.max_schedules),
            format!(
                "max_steps_per_schedule={}",
                res.run_bounds.max_steps_per_schedule
            ),
        ],
        limitations,
        rejection_codes,
        findings,
        replay_handle: VerificationReplayHandle {
            replay_id,
            provider: VerificationProviderId::Tear,
            provider_revision,
            commit_sha,
            tree_sha,
            property_digest,
            schedule_seed,
            minimized_trace,
            replay_args,
            deterministic_replay_digest,
        },
        evidence_refs,
        record_digest: String::new(),
        custody_revoked: false,
    };
    record.record_digest = compute_evidence_record_digest(&record);
    record
}

/// Bind a provider-bridged `VerificationEvidenceRecord` onto the invoking
/// `VerificationObligation` without collapsing assurance semantics or hiding
/// anti-self-authorization / provenance drift.
fn bind_provider_record_to_obligation(
    mut record: VerificationEvidenceRecord,
    obligation: &VerificationObligation,
    config: Option<&VerificationLaneConfig>,
    preserve_observed_provenance: bool,
) -> VerificationEvidenceRecord {
    let mut gate_rejections = Vec::new();
    if let Some(cfg) = config {
        if cfg.allow_network_install {
            gate_rejections.push("NETWORK_INSTALL_FORBIDDEN".to_string());
        }
        if cfg.allow_production_credentials {
            gate_rejections.push("PRODUCTION_CREDENTIALS_FORBIDDEN".to_string());
        }
        if let Err(err) = cfg.resource_ceiling.validate() {
            gate_rejections.push(format!("INVALID_RESOURCE_CEILING: {err}"));
        }
    }
    if let Err(err) = obligation.resource_ceiling.validate() {
        gate_rejections.push(format!("INVALID_OBLIGATION_RESOURCE_CEILING: {err}"));
    }
    if !obligation.accepted_by_authority {
        gate_rejections.push("PROPERTY_NOT_ACCEPTED_BY_AUTHORITY".to_string());
    }
    if obligation.candidate_defined_checker {
        gate_rejections.push("CANDIDATE_DEFINED_CHECKER_FORBIDDEN".to_string());
    }
    if obligation.subject.claims_whole_program_correctness {
        gate_rejections.push("WHOLE_PROGRAM_CLAIM_FORBIDDEN".to_string());
    }

    record.obligation_id = obligation.obligation_id.clone();
    record.property_name = obligation.property_name.clone();
    record.subject.repository_id = obligation.subject.repository_id.clone();
    record.subject.accepted_intent_ref = obligation.subject.accepted_intent_ref.clone();
    record.subject.specification_revision = obligation.subject.specification_revision.clone();
    if !obligation.subject.tree_sha.trim().is_empty() {
        record.subject.tree_sha = obligation.subject.tree_sha.clone();
        record.replay_handle.tree_sha = obligation.subject.tree_sha.clone();
    }
    if !preserve_observed_provenance {
        if !obligation.subject.property_digest.trim().is_empty() {
            record.subject.property_digest = obligation.subject.property_digest.clone();
            record.replay_handle.property_digest = obligation.subject.property_digest.clone();
        }
        if !obligation.input_digests.config_digest.trim().is_empty() {
            record.input_digests.config_digest = obligation.input_digests.config_digest.clone();
        }
        if !obligation.expected_toolchain_digest.trim().is_empty() {
            record.toolchain_digest = obligation.expected_toolchain_digest.clone();
            record.execution_environment.toolchain_digest =
                obligation.expected_toolchain_digest.clone();
        }
    } else if !obligation.input_digests.config_digest.trim().is_empty() {
        record.input_digests.config_digest = obligation.input_digests.config_digest.clone();
    }

    if !gate_rejections.is_empty() {
        record.rejection_codes.extend(gate_rejections);
        record.assurance_class = VerificationAssuranceClass::IncompleteOrUnsupported;
    }

    record.grants_validation_or_release_readiness = false;
    record.is_universal_proof_unconditional = false;
    record.claims_whole_program_correctness = false;
    record.replay_handle.deterministic_replay_digest = compute_replay_digest(
        record.provider_id,
        &record.provider_revision,
        &record.subject.commit_sha,
        &record.subject.tree_sha,
        &record.subject.property_digest,
        record.replay_handle.schedule_seed,
        &record.replay_handle.minimized_trace,
    );
    record.record_digest = compute_evidence_record_digest(&record);
    record
}

/// Bridge existing `#1907` (`formal_obligations.rs`) verdicts into the `#2380`
/// 6-class assurance taxonomy without altering `#1907` behavior or types.
pub fn bridge_formal_obligation_verdict(
    _record: &FormalObligationRecord,
    verdict: &FormalVerificationResult,
) -> VerificationAssuranceClass {
    match verdict.status {
        FormalVerificationStatus::VerifiedModelOnly
        | FormalVerificationStatus::VerifiedImplementationLinked => {
            VerificationAssuranceClass::MachineCheckedTheorem
        }
        FormalVerificationStatus::Stale => VerificationAssuranceClass::StaleOrInapplicable,
        FormalVerificationStatus::Disabled => VerificationAssuranceClass::IncompleteOrUnsupported,
        FormalVerificationStatus::Rejected => {
            if verdict.rejection_codes.iter().any(|c| {
                matches!(
                    c.as_str(),
                    "UNPINNED_CHECKER"
                        | "UNTRUSTED_EXECUTABLE_SUBSTITUTION"
                        | "FABRICATED_TRANSCRIPT"
                        | "FABRICATED_TRANSCRIPT_DIGEST"
                        | "CHECKER_NONZERO_EXIT"
                )
            }) {
                VerificationAssuranceClass::InfrastructureOrCheckerFailure
            } else {
                VerificationAssuranceClass::IncompleteOrUnsupported
            }
        }
    }
}

/// Persist a canonical `VerificationEvidenceRecord` into `.decapod/data/decapod.db`
/// using the existing `events::VERIFICATION` stream (no new database/table).
pub fn persist_verification_evidence(
    store_root: &Path,
    record: &VerificationEvidenceRecord,
) -> Result<u64, DecapodError> {
    if compute_evidence_record_digest(record) != record.record_digest {
        return Err(DecapodError::ValidationError(
            "VERIFICATION_RECORD_DIGEST_INVALID: refusing to persist tampered verification evidence"
                .to_string(),
        ));
    }
    let payload = serde_json::json!({
        "event_type": VERIFICATION_LANE_EVENT_TYPE,
        "schema": VERIFICATION_LANE_SCHEMA,
        "evidence_id": record.evidence_id,
        "obligation_id": record.obligation_id,
        "provider_id": record.provider_id.as_str(),
        "assurance_class": record.assurance_class.as_str(),
        "commit_sha": record.subject.commit_sha,
        "record": record,
    });
    events::append(store_root, events::VERIFICATION, &payload)
}

/// Execute the bounded verification adjudication flow and optionally persist
/// canonical evidence into `.decapod/data/decapod.db` (`events::VERIFICATION`).
///
/// When `provider_input` is supplied:
/// - `ProviderRunInput::TearCustody` executes real `tear_pilot::run_custody_exploration`,
///   translates via `bridge_tear_exploration_result`, and persists the canonical record.
/// - `ProviderRunInput::AnnealReceiptV3` validates via `anneal_pilot::parse_anneal_receipt_v3`
///   and `anneal_pilot::evaluate_anneal_receipt_evidence`, translates via
///   `bridge_anneal_evidence_envelope`, and persists the canonical record.
pub fn run_verification_obligation(
    store_root: &Path,
    config: Option<&VerificationLaneConfig>,
    obligation: &VerificationObligation,
    observation: Option<&VerificationRunnerObservation>,
    persist: bool,
) -> Result<VerificationEvidenceRecord, DecapodError> {
    run_verification_obligation_with_provider(
        store_root,
        config,
        obligation,
        observation,
        None,
        persist,
    )
}

/// Execute a bounded verification obligation with an optional live provider
/// adapter input (`TearCustody` or `AnnealReceiptV3`) and optionally persist
/// canonical evidence into `.decapod/data/decapod.db` (`events::VERIFICATION`).
pub fn run_verification_obligation_with_provider(
    store_root: &Path,
    config: Option<&VerificationLaneConfig>,
    obligation: &VerificationObligation,
    observation: Option<&VerificationRunnerObservation>,
    provider_input: Option<&ProviderRunInput>,
    persist: bool,
) -> Result<VerificationEvidenceRecord, DecapodError> {
    let record = match provider_input {
        Some(ProviderRunInput::TearCustody { config: tear_cfg }) => {
            if obligation.provider != VerificationProviderId::Tear {
                return Err(DecapodError::ValidationError(format!(
                    "VERIFICATION_PROVIDER_MISMATCH: obligation expects '{}' but TearCustody input targets 'tear'",
                    obligation.provider.as_str()
                )));
            }
            let tear_result = tear_pilot::run_custody_exploration(tear_cfg.as_ref());
            let bridged = bridge_tear_exploration_result(&tear_result);
            bind_provider_record_to_obligation(bridged, obligation, config, false)
        }
        Some(ProviderRunInput::AnnealReceiptV3 {
            receipt_json,
            context,
        }) => {
            if obligation.provider != VerificationProviderId::Anneal {
                return Err(DecapodError::ValidationError(format!(
                    "VERIFICATION_PROVIDER_MISMATCH: obligation expects '{}' but AnnealReceiptV3 input targets 'anneal'",
                    obligation.provider.as_str()
                )));
            }
            let raw_bytes = receipt_json.as_bytes();
            let _parse_check = anneal_pilot::parse_anneal_receipt_v3(raw_bytes);
            let envelope =
                anneal_pilot::evaluate_anneal_receipt_evidence(raw_bytes, context.as_ref());
            let bridged = bridge_anneal_evidence_envelope(&envelope);
            bind_provider_record_to_obligation(bridged, obligation, config, true)
        }
        None => {
            let now = now_epoch_iso();
            evaluate_verification_run(config, obligation, observation, &now)
        }
    };
    if persist {
        persist_verification_evidence(store_root, &record)?;
    }
    Ok(record)
}

/// Inspect canonical verification-lane evidence stored in `events::VERIFICATION`.
pub fn inspect_verification_evidence(
    store_root: &Path,
    filter: &VerificationInspectFilter,
    current_context: Option<&CurrentVerificationContext>,
) -> Result<VerificationInspectReport, DecapodError> {
    let limit = filter.limit.unwrap_or(100).clamp(1, 500);
    let stored = events::query(store_root, events::VERIFICATION, 1024)?;
    let mut records = Vec::new();

    for ev in stored {
        if ev.payload.get("event_type").and_then(|v| v.as_str())
            != Some(VERIFICATION_LANE_EVENT_TYPE)
        {
            continue;
        }
        let Some(record_val) = ev.payload.get("record") else {
            continue;
        };
        let Ok(record) = serde_json::from_value::<VerificationEvidenceRecord>(record_val.clone())
        else {
            continue;
        };
        if let Some(id) = &filter.evidence_id
            && &record.evidence_id != id
        {
            continue;
        }
        if let Some(ob) = &filter.obligation_id
            && &record.obligation_id != ob
        {
            continue;
        }
        if let Some(prov) = filter.provider
            && record.provider_id != prov
        {
            continue;
        }
        if let Some(commit) = &filter.commit_sha
            && &record.subject.commit_sha != commit
        {
            continue;
        }

        let record_digest_valid = compute_evidence_record_digest(&record) == record.record_digest;
        let applicability =
            current_context.map(|ctx| evaluate_verification_applicability(&record, ctx));
        records.push(InspectedVerificationEvidence {
            record,
            record_digest_valid,
            applicability,
        });
        if records.len() >= limit {
            break;
        }
    }

    Ok(VerificationInspectReport {
        schema: VERIFICATION_LANE_SCHEMA.to_string(),
        storage_stream: format!("decapod.db:events/{}", events::VERIFICATION),
        total_matched: records.len(),
        grants_validation_or_release_readiness: false,
        records,
    })
}

/// Deterministically replay or verify replayability of a recorded verification
/// evidence artifact by `evidence_id`.
///
/// Explicitly separates reproducibility (`reproducible`) from behavioral
/// correctness (`reproducibility_distinct_from_correctness: true`) and never
/// grants validation or release readiness.
pub fn replay_verification_evidence(
    store_root: &Path,
    evidence_id: &str,
    replay_observation: Option<&VerificationRunnerObservation>,
    current_context: Option<&CurrentVerificationContext>,
) -> Result<VerificationReplayReport, DecapodError> {
    let inspect = inspect_verification_evidence(
        store_root,
        &VerificationInspectFilter {
            evidence_id: Some(evidence_id.to_string()),
            ..Default::default()
        },
        current_context,
    )?;

    let Some(entry) = inspect.records.into_iter().next() else {
        return Err(DecapodError::NotFound(format!(
            "VERIFICATION_EVIDENCE_NOT_FOUND: no verification lane record for evidence_id '{evidence_id}'"
        )));
    };

    let record = entry.record;
    let applicability = entry.applicability;
    let mut notes = Vec::new();

    if !entry.record_digest_valid {
        return Ok(VerificationReplayReport {
            schema: VERIFICATION_LANE_SCHEMA.to_string(),
            evidence_id: record.evidence_id,
            replay_handle: record.replay_handle,
            original_assurance_class: record.assurance_class,
            effective_assurance_class: VerificationAssuranceClass::StaleOrInapplicable,
            replay_executed: false,
            reproducible: false,
            reproducibility_distinct_from_correctness: true,
            grants_validation_or_release_readiness: false,
            notes: vec![
                "RECORD_DIGEST_TAMPERED: stored evidence digest failed integrity verification."
                    .to_string(),
            ],
            applicability,
        });
    }

    let effective_class = applicability
        .as_ref()
        .map(|a| a.effective_class)
        .unwrap_or(record.assurance_class);

    let Some(obs) = replay_observation else {
        // When a persisted Tear record carries a real `tpbt1_decapod_` replay token,
        // execute real `tear_pilot::replay_from_token` inside a brand-new isolated
        // disposable SQLite store and confirm exact counterexample reproduction.
        if record.provider_id == VerificationProviderId::Tear
            && record
                .replay_handle
                .replay_id
                .starts_with(tear_pilot::TEAR_PILOT_TOKEN_PREFIX)
        {
            let boundary = TearDeterminismBoundary::decapod_local_custody_pilot();
            match tear_pilot::replay_from_token(&record.replay_handle.replay_id, &boundary) {
                Ok(replay_res) => {
                    let reproduced = replay_res.disposition
                        == TearAssuranceDisposition::CounterexampleObserved
                        && record.assurance_class
                            == VerificationAssuranceClass::ObservedCounterexample
                        && replay_res.counterexample.as_ref().is_some_and(|cx| {
                            cx.reproduced_on_fresh_replay
                                && cx.replay_token.token == record.replay_handle.replay_id
                        });
                    if let Some(ref cx) = replay_res.counterexample
                        && reproduced
                    {
                        notes.push(format!(
                            "LIVE_TEAR_REPLAY_REPRODUCED: replayed {} in a fresh isolated disposable SQLite store; invariant {} reproduced in {} steps (reproducibility remains distinct from behavioral correctness and never grants validation/release readiness).",
                            cx.replay_token.token,
                            cx.violated_invariant_id,
                            cx.minimized_step_count
                        ));
                    } else {
                        notes.push(format!(
                            "LIVE_TEAR_REPLAY_NOT_REPRODUCED: replay disposition was {:?}; rejection_reasons={:?}",
                            replay_res.disposition, replay_res.rejection_reasons
                        ));
                    }
                    return Ok(VerificationReplayReport {
                        schema: VERIFICATION_LANE_SCHEMA.to_string(),
                        evidence_id: record.evidence_id,
                        replay_handle: record.replay_handle,
                        original_assurance_class: record.assurance_class,
                        effective_assurance_class: effective_class,
                        replay_executed: true,
                        reproducible: reproduced,
                        reproducibility_distinct_from_correctness: true,
                        grants_validation_or_release_readiness: false,
                        notes,
                        applicability,
                    });
                }
                Err(err) => {
                    notes.push(format!("LIVE_TEAR_REPLAY_FAILED: {err}"));
                    return Ok(VerificationReplayReport {
                        schema: VERIFICATION_LANE_SCHEMA.to_string(),
                        evidence_id: record.evidence_id,
                        replay_handle: record.replay_handle,
                        original_assurance_class: record.assurance_class,
                        effective_assurance_class: effective_class,
                        replay_executed: true,
                        reproducible: false,
                        reproducibility_distinct_from_correctness: true,
                        grants_validation_or_release_readiness: false,
                        notes,
                        applicability,
                    });
                }
            }
        }

        notes.push(
            "Replay handle verified from canonical custody; no live replay runner observation supplied (fail-closed when optional pinned provider is absent on host)."
                .to_string(),
        );
        return Ok(VerificationReplayReport {
            schema: VERIFICATION_LANE_SCHEMA.to_string(),
            evidence_id: record.evidence_id,
            replay_handle: record.replay_handle,
            original_assurance_class: record.assurance_class,
            effective_assurance_class: effective_class,
            replay_executed: false,
            reproducible: false,
            reproducibility_distinct_from_correctness: true,
            grants_validation_or_release_readiness: false,
            notes,
            applicability,
        });
    };

    // Independently verify trusted runner attestation on the replay observation.
    let expected_att = compute_verification_runner_attestation(
        &record.obligation_id,
        obs.provider,
        &obs.provider_revision,
        &obs.observed_executable_sha256,
        &obs.observed_toolchain_digest,
        &obs.observed_property_digest,
        &obs.observed_input_digests,
        obs.exit_code,
        obs.counterexample_found,
        &obs.counterexample_trace,
        &obs.stdout,
        &obs.stderr,
    );

    let mut reproducible = true;
    if !obs.produced_by_trusted_runner || obs.runner_attestation_sha256 != expected_att {
        reproducible = false;
        notes.push(
            "REPLAY_SELF_ATTESTATION_REJECTED: replay observation lacked valid trusted runner attestation."
                .to_string(),
        );
    }
    if obs.provider != record.provider_id || obs.provider_revision != record.provider_revision {
        reproducible = false;
        notes.push(
            "REPLAY_PROVIDER_DRIFT: replay provider or pinned revision differed.".to_string(),
        );
    }
    if obs.observed_property_digest != record.subject.property_digest
        || obs.observed_input_digests != record.input_digests
        || obs.observed_toolchain_digest != record.toolchain_digest
    {
        reproducible = false;
        notes.push(
            "REPLAY_SUBJECT_OR_TOOLCHAIN_DRIFT: replay inputs or toolchain differed.".to_string(),
        );
    }
    let replay_digest = compute_replay_digest(
        obs.provider,
        &obs.provider_revision,
        &record.subject.commit_sha,
        &record.subject.tree_sha,
        &obs.observed_property_digest,
        obs.counterexample_seed,
        &obs.counterexample_trace,
    );
    if replay_digest != record.replay_handle.deterministic_replay_digest {
        reproducible = false;
        notes.push(
            "REPLAY_DIGEST_MISMATCH: observed replay seed/trace diverged from recorded deterministic replay handle."
                .to_string(),
        );
    }
    if reproducible {
        notes.push(
            "Deterministic replay matched recorded digest, subject, provider revision, and minimized trace (reproducibility remains distinct from behavioral correctness)."
                .to_string(),
        );
    }

    Ok(VerificationReplayReport {
        schema: VERIFICATION_LANE_SCHEMA.to_string(),
        evidence_id: record.evidence_id,
        replay_handle: record.replay_handle,
        original_assurance_class: record.assurance_class,
        effective_assurance_class: effective_class,
        replay_executed: true,
        reproducible,
        reproducibility_distinct_from_correctness: true,
        grants_validation_or_release_readiness: false,
        notes,
        applicability,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn sample_config(provider: VerificationProviderId, exe_sha: &str) -> VerificationLaneConfig {
        VerificationLaneConfig {
            enabled: true,
            providers: vec![PinnedProviderBinary {
                provider,
                pinned_revision: provider.pinned_revision().to_string(),
                checker_version: match provider {
                    VerificationProviderId::Anneal => "anneal-0.1.0-alpha+lean4.16".to_string(),
                    VerificationProviderId::Tear => "tear-0.1.0".to_string(),
                },
                executable_path: "/opt/verified/checker".to_string(),
                executable_sha256: exe_sha.to_string(),
                lockfile_sha256: Some("lockfile-sha256-pinned".to_string()),
                allowed_flags: vec!["--deterministic".to_string()],
                supported_platforms: vec![
                    "linux-x86_64".to_string(),
                    "linux-aarch64".to_string(),
                    "macos-aarch64".to_string(),
                ],
                license_reviewed: true,
                supply_chain_reviewed: true,
                tcb_audit_status: ReviewAuditStatus::PendingIndependentReview,
                spec_review_status: ReviewAuditStatus::PendingIndependentReview,
            }],
            resource_ceiling: ResourceCeiling::default(),
            allow_network_install: false,
            allow_production_credentials: false,
        }
    }

    fn sample_obligation(provider: VerificationProviderId) -> VerificationObligation {
        VerificationObligation {
            schema: VERIFICATION_LANE_SCHEMA.to_string(),
            obligation_id: "ob_2380_sample".to_string(),
            property_name: "capacity_conservation_invariant".to_string(),
            provider,
            subject: VerificationSubjectBinding {
                repository_id: "DecapodLabs/decapod".to_string(),
                commit_sha: "8fd6a0de18a8313d4df6d4c3aa486204e1cff19f".to_string(),
                tree_sha: "tree_8fd6a0de18a8313d".to_string(),
                immutable_candidate_capture: None,
                accepted_intent_ref: "issue:2380".to_string(),
                specification_revision: "spec-rev-1".to_string(),
                property_digest: "prop_sha256_accepted_v1".to_string(),
                declared_scope: "src/decapod/core/formal_obligations.rs::CapacityAccountingState"
                    .to_string(),
                scope_kind: match provider {
                    VerificationProviderId::Anneal => VerificationScopeKind::FunctionOrModuleSubset,
                    VerificationProviderId::Tear => {
                        VerificationScopeKind::BoundedStateMachineExploration
                    }
                },
                claims_whole_program_correctness: false,
            },
            expected_provider_revision: provider.pinned_revision().to_string(),
            expected_checker_version: match provider {
                VerificationProviderId::Anneal => "anneal-0.1.0-alpha+lean4.16".to_string(),
                VerificationProviderId::Tear => "tear-0.1.0".to_string(),
            },
            expected_toolchain_digest: "toolchain_sha256_v1".to_string(),
            input_digests: VerificationInputDigests {
                model_digest: "model_sha256_v1".to_string(),
                fixture_digest: Some("fixture_sha256_v1".to_string()),
                config_digest: "config_sha256_v1".to_string(),
                schedule_digest: Some("schedule_sha256_v1".to_string()),
                additional_digests: BTreeMap::new(),
            },
            determinism_boundary: DeterminismBoundary {
                controlled_effects: vec![
                    "logical_clock".to_string(),
                    "seeded_scheduler".to_string(),
                ],
                uncontrolled_effects: vec!["host_os_page_cache".to_string()],
                host_coverage_notes: vec!["darwin-arm64 host".to_string()],
                reproducibility_distinct_from_correctness: true,
            },
            exploration_budget: (provider == VerificationProviderId::Tear).then_some(
                ExplorationBudget {
                    max_steps: 256,
                    max_schedules: 128,
                    max_depth: 16,
                    seed_count: 32,
                    observed_states_explored: 0,
                    observed_transitions_covered: 0,
                    observed_branches_covered: None,
                    minimum_required_steps: Some(256),
                    minimum_required_schedules: Some(128),
                },
            ),
            assumptions: vec!["bounded_u64_arithmetic".to_string()],
            limitations: vec!["scope_restricted_to_accounting_state".to_string()],
            resource_ceiling: ResourceCeiling::default(),
            accepted_by_authority: true,
            candidate_defined_checker: false,
            prior_evidence_baseline: None,
        }
    }

    fn signed_observation(
        ob: &VerificationObligation,
        exe_sha: &str,
        exit_code: i32,
        counterexample_found: bool,
        counterexample_trace: Vec<String>,
        stdout: &str,
        observed_budget: Option<ExplorationBudget>,
    ) -> VerificationRunnerObservation {
        let att = compute_verification_runner_attestation(
            &ob.obligation_id,
            ob.provider,
            &ob.expected_provider_revision,
            exe_sha,
            &ob.expected_toolchain_digest,
            &ob.subject.property_digest,
            &ob.input_digests,
            exit_code,
            counterexample_found,
            &counterexample_trace,
            stdout,
            "",
        );
        VerificationRunnerObservation {
            provider: ob.provider,
            provider_revision: ob.expected_provider_revision.clone(),
            checker_version: ob.expected_checker_version.clone(),
            observed_executable_sha256: exe_sha.to_string(),
            observed_toolchain_digest: ob.expected_toolchain_digest.clone(),
            observed_property_digest: ob.subject.property_digest.clone(),
            observed_input_digests: ob.input_digests.clone(),
            execution_environment: VerificationExecutionEnvironment {
                platform: "linux-x86_64".to_string(),
                isolation_boundary: "rootless_oci_container".to_string(),
                production_credentials_present: false,
                network_access_disabled: true,
                toolchain_digest: ob.expected_toolchain_digest.clone(),
            },
            exit_code,
            timed_out: false,
            resource_ceiling_exceeded: false,
            sandbox_unavailable: false,
            unsupported_reason: None,
            counterexample_found,
            counterexample_trace,
            counterexample_seed: counterexample_found.then_some(42),
            stdout: stdout.to_string(),
            stderr: String::new(),
            runtime_ms: 150,
            memory_mib: 256,
            output_bytes: 1024,
            observed_budget,
            produced_by_trusted_runner: true,
            runner_attestation_sha256: att,
            evidence_refs: vec!["artifact://verification/transcript-1".to_string()],
            vacuous_or_admitted_hole_detected: false,
        }
    }

    #[test]
    fn six_assurance_classes_never_collapse() {
        let exe_sha = "sha256_pinned_bin";

        // 1. MachineCheckedTheorem (Anneal)
        let anneal_cfg = sample_config(VerificationProviderId::Anneal, exe_sha);
        let anneal_ob = sample_obligation(VerificationProviderId::Anneal);
        let anneal_obs = signed_observation(
            &anneal_ob,
            exe_sha,
            0,
            false,
            vec![],
            "lean4: theorem capacity_conservation verified",
            None,
        );
        let theorem =
            evaluate_verification_run(Some(&anneal_cfg), &anneal_ob, Some(&anneal_obs), "100Z");
        assert_eq!(
            theorem.assurance_class,
            VerificationAssuranceClass::MachineCheckedTheorem
        );
        assert!(!theorem.is_universal_proof_unconditional);
        assert!(!theorem.claims_whole_program_correctness);
        assert!(!theorem.grants_validation_or_release_readiness);
        assert_eq!(
            theorem.tcb_audit_status,
            ReviewAuditStatus::PendingIndependentReview
        );

        // 2. BoundedDeterministicExploration (Tear)
        let tear_cfg = sample_config(VerificationProviderId::Tear, exe_sha);
        let tear_ob = sample_obligation(VerificationProviderId::Tear);
        let mut tear_budget = tear_ob.exploration_budget.clone().unwrap();
        tear_budget.observed_states_explored = 412;
        tear_budget.observed_transitions_covered = 29;
        let tear_obs = signed_observation(
            &tear_ob,
            exe_sha,
            0,
            false,
            vec![],
            "tear: explored 412 states, 0 violations",
            Some(tear_budget),
        );
        let bounded = evaluate_verification_run(Some(&tear_cfg), &tear_ob, Some(&tear_obs), "100Z");
        assert_eq!(
            bounded.assurance_class,
            VerificationAssuranceClass::BoundedDeterministicExploration
        );
        assert_ne!(theorem.assurance_class, bounded.assurance_class);
        assert!(!bounded.grants_validation_or_release_readiness);

        // 3. ObservedCounterexample (Tear)
        let cx_obs = signed_observation(
            &tear_ob,
            exe_sha,
            1,
            true,
            vec![
                "step1:Claim(A)".to_string(),
                "step2:DoubleRelease(A)".to_string(),
            ],
            "tear: counterexample minimized to 2 steps",
            None,
        );
        let cx = evaluate_verification_run(Some(&tear_cfg), &tear_ob, Some(&cx_obs), "100Z");
        assert_eq!(
            cx.assurance_class,
            VerificationAssuranceClass::ObservedCounterexample
        );

        // 4. IncompleteOrUnsupported
        let mut unsup_obs = anneal_obs.clone();
        unsup_obs.unsupported_reason = Some("unsafe raw pointer subset unsupported".to_string());
        let unsup =
            evaluate_verification_run(Some(&anneal_cfg), &anneal_ob, Some(&unsup_obs), "100Z");
        assert_eq!(
            unsup.assurance_class,
            VerificationAssuranceClass::IncompleteOrUnsupported
        );

        // 5. InfrastructureOrCheckerFailure (unconfigured / missing binary)
        let infra = evaluate_verification_run(None, &anneal_ob, None, "100Z");
        assert_eq!(
            infra.assurance_class,
            VerificationAssuranceClass::InfrastructureOrCheckerFailure
        );

        // 6. StaleOrInapplicable (dependency changed)
        let mut current = CurrentVerificationContext {
            repository_id: theorem.subject.repository_id.clone(),
            commit_sha: "different_commit_sha".to_string(),
            tree_sha: theorem.subject.tree_sha.clone(),
            property_digest: theorem.subject.property_digest.clone(),
            model_digest: theorem.input_digests.model_digest.clone(),
            config_digest: theorem.input_digests.config_digest.clone(),
            toolchain_digest: theorem.toolchain_digest.clone(),
            provider_revision: theorem.provider_revision.clone(),
            custody_revoked: false,
        };
        let app = evaluate_verification_applicability(&theorem, &current);
        assert_eq!(
            app.effective_class,
            VerificationAssuranceClass::StaleOrInapplicable
        );
        assert!(!app.applicable);
        assert!(
            app.invalidation_reasons
                .contains(&"COMMIT_SHA_CHANGED".to_string())
        );

        // Custody revocation also invalidates.
        current.commit_sha = theorem.subject.commit_sha.clone();
        current.custody_revoked = true;
        let revoked = evaluate_verification_applicability(&theorem, &current);
        assert_eq!(
            revoked.effective_class,
            VerificationAssuranceClass::StaleOrInapplicable
        );
        assert!(
            revoked
                .invalidation_reasons
                .contains(&"CUSTODY_REVOKED".to_string())
        );
    }

    #[test]
    fn anti_self_authorization_and_downgrade_fail_closed() {
        let exe_sha = "sha256_pinned_bin";
        let tear_cfg = sample_config(VerificationProviderId::Tear, exe_sha);
        let mut ob = sample_obligation(VerificationProviderId::Tear);

        // Candidate-defined checker rejected.
        ob.candidate_defined_checker = true;
        let obs = signed_observation(
            &ob,
            exe_sha,
            0,
            false,
            vec![],
            "ok",
            ob.exploration_budget.clone(),
        );
        let r1 = evaluate_verification_run(Some(&tear_cfg), &ob, Some(&obs), "100Z");
        assert_eq!(
            r1.assurance_class,
            VerificationAssuranceClass::InfrastructureOrCheckerFailure
        );
        assert!(
            r1.rejection_codes
                .contains(&"CANDIDATE_DEFINED_CHECKER_FORBIDDEN".to_string())
        );
        ob.candidate_defined_checker = false;

        // Self-attested observation rejected.
        let mut fake_obs = obs.clone();
        fake_obs.produced_by_trusted_runner = false;
        let r2 = evaluate_verification_run(Some(&tear_cfg), &ob, Some(&fake_obs), "100Z");
        assert_eq!(
            r2.assurance_class,
            VerificationAssuranceClass::InfrastructureOrCheckerFailure
        );
        assert!(
            r2.rejection_codes
                .contains(&"SELF_ATTESTATION_REJECTED".to_string())
        );

        // Silently reduced exploration budget rejected.
        let mut small_budget = ob.exploration_budget.clone().unwrap();
        small_budget.max_steps = 16; // < 256 minimum
        small_budget.observed_states_explored = 10;
        let shrunk_obs =
            signed_observation(&ob, exe_sha, 0, false, vec![], "ok", Some(small_budget));
        let r3 = evaluate_verification_run(Some(&tear_cfg), &ob, Some(&shrunk_obs), "100Z");
        assert_eq!(
            r3.assurance_class,
            VerificationAssuranceClass::IncompleteOrUnsupported
        );
        assert!(
            r3.rejection_codes
                .contains(&"BUDGET_DOWNGRADED_REJECTED".to_string())
        );

        // Weaker assumption downgrade vs prior evidence baseline rejected.
        ob.prior_evidence_baseline = Some(PriorEvidenceBaseline {
            evidence_id: "vle_prior".to_string(),
            property_digest: ob.subject.property_digest.clone(),
            assumptions: vec!["bounded_u64_arithmetic".to_string()],
            min_steps: Some(256),
            min_schedules: Some(128),
            min_depth: Some(16),
        });
        ob.assumptions.push("assume_no_crashes".to_string());
        let mut full_budget = ob.exploration_budget.clone().unwrap();
        full_budget.observed_states_explored = 500;
        let obs4 = signed_observation(&ob, exe_sha, 0, false, vec![], "ok", Some(full_budget));
        let r4 = evaluate_verification_run(Some(&tear_cfg), &ob, Some(&obs4), "100Z");
        assert_eq!(
            r4.assurance_class,
            VerificationAssuranceClass::IncompleteOrUnsupported
        );
        assert!(
            r4.rejection_codes
                .contains(&"ASSUMPTION_DOWNGRADE_REJECTED".to_string())
        );
    }

    #[test]
    fn canonical_db_persist_inspect_and_replay_roundtrip() {
        let tmp = tempdir().expect("tempdir");
        let store_root = tmp.path().join(".decapod/data");
        fs::create_dir_all(&store_root).expect("store dir");

        let exe_sha = "sha256_pinned_tear";
        let cfg = sample_config(VerificationProviderId::Tear, exe_sha);
        let ob = sample_obligation(VerificationProviderId::Tear);
        let cx_obs = signed_observation(
            &ob,
            exe_sha,
            1,
            true,
            vec![
                "step1:Allocate(10)".to_string(),
                "step2:DoubleFree(10)".to_string(),
            ],
            "tear: minimized counterexample",
            None,
        );

        let persisted =
            run_verification_obligation(&store_root, Some(&cfg), &ob, Some(&cx_obs), true)
                .expect("persist record");
        assert_eq!(
            persisted.assurance_class,
            VerificationAssuranceClass::ObservedCounterexample
        );

        let inspected = inspect_verification_evidence(
            &store_root,
            &VerificationInspectFilter {
                evidence_id: Some(persisted.evidence_id.clone()),
                ..Default::default()
            },
            None,
        )
        .expect("inspect");
        assert_eq!(inspected.total_matched, 1);
        assert!(inspected.records[0].record_digest_valid);
        assert!(!inspected.grants_validation_or_release_readiness);

        let replayed =
            replay_verification_evidence(&store_root, &persisted.evidence_id, Some(&cx_obs), None)
                .expect("replay");
        assert!(replayed.replay_executed);
        assert!(replayed.reproducible);
        assert!(replayed.reproducibility_distinct_from_correctness);
        assert!(!replayed.grants_validation_or_release_readiness);
    }

    #[test]
    fn bridge_anneal_evidence_envelope_preserves_all_dispositions_without_conflation() {
        let (receipt, ctx) = anneal_pilot::build_synthetic_valid_receipt_and_context();
        let bytes = serde_json::to_vec(&receipt).expect("receipt bytes");
        let base_env = anneal_pilot::evaluate_anneal_receipt_evidence(&bytes, &ctx);
        assert_eq!(
            base_env.disposition,
            AnnealAssuranceDisposition::CheckedTheoremConditional
        );

        let checked = bridge_anneal_evidence_envelope(&base_env);
        assert_eq!(
            checked.assurance_class,
            VerificationAssuranceClass::MachineCheckedTheorem
        );
        assert!(!checked.is_universal_proof_unconditional);
        assert!(!checked.grants_validation_or_release_readiness);
        assert_eq!(checked.tcb_audit_status, ReviewAuditStatus::Unreviewed);
        assert_eq!(checked.spec_review_status, ReviewAuditStatus::Unreviewed);
        assert_eq!(
            compute_evidence_record_digest(&checked),
            checked.record_digest
        );

        for (disp, expected) in [
            (
                AnnealAssuranceDisposition::ScopedOrIncomplete,
                VerificationAssuranceClass::IncompleteOrUnsupported,
            ),
            (
                AnnealAssuranceDisposition::UnprovedOrUnsupported,
                VerificationAssuranceClass::IncompleteOrUnsupported,
            ),
            (
                AnnealAssuranceDisposition::WeakenedOrVacuousSpec,
                VerificationAssuranceClass::IncompleteOrUnsupported,
            ),
            (
                AnnealAssuranceDisposition::CheckerOrInfrastructureFailure,
                VerificationAssuranceClass::InfrastructureOrCheckerFailure,
            ),
            (
                AnnealAssuranceDisposition::StaleOrInapplicable,
                VerificationAssuranceClass::StaleOrInapplicable,
            ),
        ] {
            let mut env = base_env.clone();
            env.disposition = disp;
            let bridged = bridge_anneal_evidence_envelope(&env);
            assert_eq!(bridged.assurance_class, expected);
            assert!(!bridged.grants_validation_or_release_readiness);
            assert!(!bridged.is_universal_proof_unconditional);
            assert_eq!(
                compute_evidence_record_digest(&bridged),
                bridged.record_digest
            );
        }
    }

    #[test]
    fn bridge_tear_exploration_result_preserves_all_dispositions_and_replay_handle() {
        let mut clean_cfg = TearExplorationConfig::canonical_custody_pilot("deadbeef0001", 7);
        clean_cfg.bounds.max_schedules = 2;
        clean_cfg.bounds.max_steps_per_schedule = 6;
        let clean_res = tear_pilot::run_custody_exploration(&clean_cfg);
        assert_eq!(
            clean_res.disposition,
            TearAssuranceDisposition::BoundedExplorationNoCounterexample
        );

        let bridged_clean = bridge_tear_exploration_result(&clean_res);
        assert_eq!(
            bridged_clean.assurance_class,
            VerificationAssuranceClass::BoundedDeterministicExploration
        );
        assert!(!bridged_clean.grants_validation_or_release_readiness);
        assert!(bridged_clean.exploration_budget.is_some());
        assert!(
            bridged_clean
                .determinism_boundary
                .reproducibility_distinct_from_correctness
        );
        assert_eq!(
            compute_evidence_record_digest(&bridged_clean),
            bridged_clean.record_digest
        );

        let mut fault_cfg = TearExplorationConfig::canonical_custody_pilot("deadbeef0001", 11);
        fault_cfg.bounds.max_schedules = 4;
        fault_cfg.bounds.max_steps_per_schedule = 8;
        fault_cfg.fault_injection = tear_pilot::TearFaultInjection::BypassStaleGenerationFence;
        let fault_res = tear_pilot::run_custody_exploration(&fault_cfg);
        assert_eq!(
            fault_res.disposition,
            TearAssuranceDisposition::CounterexampleObserved
        );

        let bridged_cx = bridge_tear_exploration_result(&fault_res);
        assert_eq!(
            bridged_cx.assurance_class,
            VerificationAssuranceClass::ObservedCounterexample
        );
        assert!(
            bridged_cx
                .replay_handle
                .replay_id
                .starts_with(tear_pilot::TEAR_PILOT_TOKEN_PREFIX)
        );
        assert!(!bridged_cx.grants_validation_or_release_readiness);

        for (disp, expected) in [
            (
                TearAssuranceDisposition::InconclusiveOrUnsupported,
                VerificationAssuranceClass::IncompleteOrUnsupported,
            ),
            (
                TearAssuranceDisposition::InfrastructureOrUsageFailure,
                VerificationAssuranceClass::InfrastructureOrCheckerFailure,
            ),
            (
                TearAssuranceDisposition::StaleOrInapplicable,
                VerificationAssuranceClass::StaleOrInapplicable,
            ),
        ] {
            let mut res = clean_res.clone();
            res.disposition = disp;
            let bridged = bridge_tear_exploration_result(&res);
            assert_eq!(bridged.assurance_class, expected);
            assert!(!bridged.grants_validation_or_release_readiness);
            assert_eq!(
                compute_evidence_record_digest(&bridged),
                bridged.record_digest
            );
        }
    }

    #[test]
    fn discover_verification_providers_includes_live_anneal_and_tear_probes() {
        let report = discover_verification_providers(None, Some("macos-aarch64"));
        let anneal = report
            .providers
            .iter()
            .find(|p| p.provider_id == VerificationProviderId::Anneal)
            .expect("anneal descriptor");
        let anneal_probe = anneal.provider_probe.as_ref().expect("anneal probe");
        assert_eq!(
            anneal_probe.adapter,
            "anneal_pilot::discover_anneal_capability"
        );
        assert_eq!(anneal_probe.pinned_commit, ANNEAL_PINNED_REVISION);
        assert!(!anneal_probe.available);

        let tear = report
            .providers
            .iter()
            .find(|p| p.provider_id == VerificationProviderId::Tear)
            .expect("tear descriptor");
        let tear_probe = tear.provider_probe.as_ref().expect("tear probe");
        assert_eq!(tear_probe.adapter, "tear_pilot::discover_tear_capability");
        assert_eq!(tear_probe.pinned_commit, TEAR_PINNED_REVISION);
    }
}
