//! Versioned bounded executable counterexample producer/consumer contract (#2010).
//!
//! Counterexamples are evidence proposals, never self-authorizing proofs or a new
//! agent runtime. Independent observed checks and Decapod's existing admission
//! policy determine what can be called complete.
//!
//! Design invariants:
//! - Every artifact is cryptographically bound to exact requirement origin/revision,
//!   repository/worktree/tenant/task/plan/lease, candidate commit/tree, accepted base,
//!   policy/check profile, runner/containment trust class, bounded input, oracle source,
//!   reproduction steps, execution trace digests, and timing.
//! - A finding becomes `confirmed_regression` ONLY after trustworthy contained execution
//!   against an accepted requirement / independent invariant / finite sound reference
//!   oracle establishes a violation on the exact applicable candidate and (where
//!   meaningful) compliance on the clean accepted base.
//! - POSIX rlimits alone are never filesystem or network isolation; when measured
//!   independent sandbox/VM/container containment is absent, untrusted execution is
//!   refused and reported honestly as `unsupported/not_run`.
//! - Diagnostic findings and SARIF 2.1.0 exports remain informational until
//!   requiredness is explicitly established by current accepted project policy,
//!   preserving the exact current proof plan and original obligations.

use crate::core::bounded_process::{BoundedCommand, Cancellation, ProcessLimits, Termination};
use crate::core::validation_runtime::Blocker;
use ring::rand::SystemRandom;
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

pub const COUNTEREXAMPLE_SCHEMA_VERSION: &str = "1.0.0";
pub const COUNTEREXAMPLE_SARIF_VERSION: &str = "2.1.0";
pub const UNSUPPORTED_CONTAINMENT_STATUS: &str = "unsupported/not_run";
pub const MAX_COUNTEREXAMPLE_INPUT_BYTES: usize = 64 * 1024;
pub const MAX_REPRODUCTION_STEPS: usize = 64;
pub const MAX_FINDINGS_OUTPUT: usize = 128;
pub const MAX_FINDING_SUMMARY_BYTES: usize = 1024;
pub const MAX_FUZZ_TRIALS: usize = 10_000;
const SIGNING_DOMAIN: &[u8] = b"decapod.counterexample.v1\0";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum CounterexampleResultClass {
    ConfirmedRegression,
    Preexisting,
    InvalidReproducer,
    Inconclusive,
    EnvironmentDependent,
    UnverifiedHypothesis,
}

impl CounterexampleResultClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ConfirmedRegression => "confirmed_regression",
            Self::Preexisting => "preexisting",
            Self::InvalidReproducer => "invalid_reproducer",
            Self::Inconclusive => "inconclusive",
            Self::EnvironmentDependent => "environment_dependent",
            Self::UnverifiedHypothesis => "unverified_hypothesis",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProposerRole {
    LocalAgent,
    ReadOnlyReviewer,
    IndependentVerifier,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum OracleSource {
    AcceptedRequirement {
        requirement_id: String,
        origin: String,
        revision: String,
        digest: String,
    },
    IndependentInvariant {
        invariant_id: String,
        authority_ref: String,
        digest: String,
    },
    FiniteSoundReferenceOracle {
        oracle_id: String,
        reference_digest: String,
        seed: u64,
    },
    UntrustedGeneratedOracle {
        generator: String,
    },
    GuessedExpectedAnswer {
        note: String,
    },
}

impl OracleSource {
    pub fn is_sound_authority(&self) -> bool {
        match self {
            Self::AcceptedRequirement {
                requirement_id,
                origin,
                revision,
                digest,
            } => {
                nonempty(requirement_id)
                    && nonempty(origin)
                    && nonempty(revision)
                    && valid_sha256_prefixed(digest)
            }
            Self::IndependentInvariant {
                invariant_id,
                authority_ref,
                digest,
            } => nonempty(invariant_id) && nonempty(authority_ref) && valid_sha256_prefixed(digest),
            Self::FiniteSoundReferenceOracle {
                oracle_id,
                reference_digest,
                ..
            } => nonempty(oracle_id) && valid_sha256_prefixed(reference_digest),
            Self::UntrustedGeneratedOracle { .. } | Self::GuessedExpectedAnswer { .. } => false,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ExecutorTrustClass {
    MeasuredIndependentSandbox,
    IndependentCiVerified,
    /// Explicitly insufficient: POSIX rlimits alone do not isolate filesystem or network.
    PosixLimitsOnly,
    UncontainedHostProcess,
    UntrustedSelfReported,
}

impl ExecutorTrustClass {
    pub fn is_trustworthy_for_regression(&self) -> bool {
        matches!(
            self,
            Self::MeasuredIndependentSandbox | Self::IndependentCiVerified
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum ContainmentMeasurement {
    Supported {
        backend: String,
        no_unexpected_egress: bool,
        read_write_scope_enforced: bool,
        cpu_quota_ms: u64,
        wall_quota_ms: u64,
        memory_quota_bytes: u64,
        output_quota_bytes: u64,
        descendant_cleanup_verified: bool,
    },
    UnsupportedNotRun {
        reason: String,
    },
}

impl ContainmentMeasurement {
    pub fn is_measured_isolation(&self) -> bool {
        match self {
            Self::Supported {
                backend,
                no_unexpected_egress,
                read_write_scope_enforced,
                cpu_quota_ms,
                wall_quota_ms,
                memory_quota_bytes,
                output_quota_bytes,
                descendant_cleanup_verified,
            } => {
                nonempty(backend)
                    && !backend.eq_ignore_ascii_case("posix_rlimits")
                    && !backend.eq_ignore_ascii_case("uncontained")
                    && *no_unexpected_egress
                    && *read_write_scope_enforced
                    && *cpu_quota_ms > 0
                    && *wall_quota_ms > 0
                    && *memory_quota_bytes > 0
                    && *output_quota_bytes > 0
                    && *descendant_cleanup_verified
            }
            Self::UnsupportedNotRun { .. } => false,
        }
    }

    pub fn status_label(&self) -> &'static str {
        if self.is_measured_isolation() {
            "supported"
        } else {
            UNSUPPORTED_CONTAINMENT_STATUS
        }
    }
}

/// Evaluate whether a host/runner containment configuration qualifies as measured
/// independent isolation for executing untrusted generated code.
///
/// POSIX rlimits alone are explicitly rejected and reported as `unsupported/not_run`.
pub fn evaluate_containment_support(
    trust_class: ExecutorTrustClass,
    measurement: &ContainmentMeasurement,
) -> ContainmentMeasurement {
    match trust_class {
        ExecutorTrustClass::PosixLimitsOnly => ContainmentMeasurement::UnsupportedNotRun {
            reason: format!(
                "{UNSUPPORTED_CONTAINMENT_STATUS}: POSIX limits alone do not provide filesystem or network isolation"
            ),
        },
        ExecutorTrustClass::UncontainedHostProcess | ExecutorTrustClass::UntrustedSelfReported => {
            ContainmentMeasurement::UnsupportedNotRun {
                reason: format!(
                    "{UNSUPPORTED_CONTAINMENT_STATUS}: untrusted execution requires measured sandbox, VM, or container containment"
                ),
            }
        }
        ExecutorTrustClass::MeasuredIndependentSandbox
        | ExecutorTrustClass::IndependentCiVerified => {
            if measurement.is_measured_isolation() {
                measurement.clone()
            } else {
                ContainmentMeasurement::UnsupportedNotRun {
                    reason: format!(
                        "{UNSUPPORTED_CONTAINMENT_STATUS}: incomplete egress, filesystem scope, quota, or descendant cleanup measurement"
                    ),
                }
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RequirementBinding {
    pub requirement_id: String,
    pub origin: String,
    pub revision: String,
    pub requirement_digest: String,
    /// When true (the default), a clean accepted-base run is required before a
    /// candidate violation can be classified as `confirmed_regression`.
    #[serde(default = "default_true")]
    pub base_comparison_meaningful: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SubjectBinding {
    pub repository: String,
    pub worktree_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tenant_id: Option<String>,
    pub task_id: String,
    pub plan_hash: String,
    pub lease_id: String,
    pub lease_generation: u64,
    pub lease_expires_at_unix: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CandidateBinding {
    pub commit: String,
    pub tree_digest: String,
    pub accepted_base_commit: String,
    pub accepted_base_tree_digest: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PolicyBinding {
    pub policy_digest: String,
    pub check_profile_id: String,
    pub check_profile_digest: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RunnerEnvironment {
    pub runner_id: String,
    pub executor_trust_class: ExecutorTrustClass,
    pub containment: ContainmentMeasurement,
    pub os: String,
    pub arch: String,
    pub toolchain_digest: String,
    pub environment_digest: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BoundedCounterexampleInput {
    pub payload_format: String,
    pub payload: String,
    pub input_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimized_seed: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fuzz_trials: Option<usize>,
}

impl BoundedCounterexampleInput {
    pub fn new(payload_format: impl Into<String>, payload: impl Into<String>) -> io::Result<Self> {
        let payload = payload.into();
        if payload.len() > MAX_COUNTEREXAMPLE_INPUT_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "counterexample input exceeds MAX_COUNTEREXAMPLE_INPUT_BYTES",
            ));
        }
        let input_digest = sha256_prefixed(payload.as_bytes());
        Ok(Self {
            payload_format: payload_format.into(),
            payload,
            input_digest,
            minimized_seed: None,
            fuzz_trials: None,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ExecutionOutcome {
    RequirementSatisfied,
    RequirementViolated { violation_summary: String },
    InvalidSyntax { detail: String },
    MissingDependency { detail: String },
    TimeoutOrTruncatedOutput { elapsed_ms: u64, truncated: bool },
    EnvironmentSkew { detail: String },
    NotRunUnsupportedContainment { detail: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ExecutionRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    pub outcome: ExecutionOutcome,
    pub trace_digest: String,
    pub output_truncated: bool,
    pub duration_ms: u64,
    pub environment_digest: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TimingRecord {
    pub started_at_unix: i64,
    pub finished_at_unix: i64,
    pub total_duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_duration_ms: Option<u64>,
    pub candidate_duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RunnerSignature {
    pub key_id: String,
    pub public_key_hex: String,
    pub signature_hex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CounterexampleArtifact {
    pub schema_version: String,
    pub artifact_id: String,
    pub proposer_role: ProposerRole,
    pub requirement: RequirementBinding,
    pub subject: SubjectBinding,
    pub candidate: CandidateBinding,
    pub policy: PolicyBinding,
    pub runner: RunnerEnvironment,
    pub input: BoundedCounterexampleInput,
    pub oracle: OracleSource,
    pub reproduction_steps: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_execution: Option<ExecutionRecord>,
    pub candidate_execution: ExecutionRecord,
    /// Producer-proposed classification; the kernel and independent consumers
    /// always re-derive classification independently.
    pub claimed_result: CounterexampleResultClass,
    /// Generated tests may be proposed as artifacts, never replacing accepted
    /// checks, self-selecting the oracle, or self-authorizing publication.
    #[serde(default)]
    pub proposed_test_only: bool,
    pub timing: TimingRecord,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub artifact_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<RunnerSignature>,
}

impl CounterexampleArtifact {
    pub fn compute_digest(&self) -> Result<String, serde_json::Error> {
        let mut canonical = self.clone();
        canonical.artifact_digest.clear();
        canonical.signature = None;
        let mut value = serde_json::to_value(&canonical)?;
        value.sort_all_objects();
        let bytes = serde_json::to_vec(&value)?;
        Ok(sha256_prefixed(&bytes))
    }

    pub fn with_recomputed_digest(&self) -> Result<Self, serde_json::Error> {
        let mut out = self.clone();
        out.artifact_digest = out.compute_digest()?;
        Ok(out)
    }
}

pub struct RunnerSigningKey {
    key_id: String,
    keypair: Ed25519KeyPair,
}

impl RunnerSigningKey {
    pub fn generate(key_id: impl Into<String>) -> io::Result<Self> {
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng)
            .map_err(|_| io::Error::other("failed to generate Ed25519 runner signing key"))?;
        let keypair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref())
            .map_err(|_| io::Error::other("failed to load generated Ed25519 keypair"))?;
        Ok(Self {
            key_id: key_id.into(),
            keypair,
        })
    }

    pub fn key_id(&self) -> &str {
        &self.key_id
    }

    pub fn public_key_hex(&self) -> String {
        hex_encode(self.keypair.public_key().as_ref())
    }

    pub fn sign_artifact(&self, artifact: &mut CounterexampleArtifact) -> io::Result<()> {
        artifact.artifact_digest = artifact
            .compute_digest()
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        let mut message = Vec::with_capacity(SIGNING_DOMAIN.len() + artifact.artifact_digest.len());
        message.extend_from_slice(SIGNING_DOMAIN);
        message.extend_from_slice(artifact.artifact_digest.as_bytes());
        let sig = self.keypair.sign(&message);
        artifact.signature = Some(RunnerSignature {
            key_id: self.key_id.clone(),
            public_key_hex: self.public_key_hex(),
            signature_hex: hex_encode(sig.as_ref()),
        });
        Ok(())
    }
}

pub fn verify_runner_signature(
    artifact: &CounterexampleArtifact,
    trusted_keys: &BTreeMap<String, String>,
) -> Result<(), String> {
    let expected_digest = artifact
        .compute_digest()
        .map_err(|e| format!("canonical digest serialization error: {e}"))?;
    if artifact.artifact_digest != expected_digest {
        return Err("artifact_digest does not match canonical artifact bytes".to_string());
    }
    let Some(sig) = artifact.signature.as_ref() else {
        return Err("missing runner signature".to_string());
    };
    let Some(trusted_pub_hex) = trusted_keys.get(&sig.key_id) else {
        return Err(format!("untrusted runner key_id '{}'", sig.key_id));
    };
    if !trusted_pub_hex.eq_ignore_ascii_case(&sig.public_key_hex) {
        return Err(format!(
            "runner public key mismatch for key_id '{}'",
            sig.key_id
        ));
    }
    let pub_bytes =
        hex_decode(trusted_pub_hex).ok_or_else(|| "invalid trusted public key hex".to_string())?;
    let sig_bytes =
        hex_decode(&sig.signature_hex).ok_or_else(|| "invalid signature hex".to_string())?;
    let mut message = Vec::with_capacity(SIGNING_DOMAIN.len() + artifact.artifact_digest.len());
    message.extend_from_slice(SIGNING_DOMAIN);
    message.extend_from_slice(artifact.artifact_digest.as_bytes());
    UnparsedPublicKey::new(&ED25519, &pub_bytes)
        .verify(&message, &sig_bytes)
        .map_err(|_| "forged or invalid Ed25519 runner signature".to_string())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ExpectedCounterexampleContext {
    pub repository: String,
    pub worktree_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tenant_id: Option<String>,
    pub task_id: String,
    pub plan_hash: String,
    pub active_lease_id: String,
    pub min_lease_generation: u64,
    pub now_unix: i64,
    pub candidate_commit: String,
    pub candidate_tree_digest: String,
    pub accepted_base_commit: String,
    pub accepted_base_tree_digest: String,
    pub requirement_id: String,
    pub requirement_origin: String,
    pub requirement_revision: String,
    pub requirement_digest: String,
    pub policy_digest: String,
    pub check_profile_id: String,
    pub check_profile_digest: String,
    pub trusted_runner_keys: BTreeMap<String, String>,
    #[serde(default)]
    pub prior_consumed_digests: BTreeSet<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum PolicyEnforcementMode {
    /// Diagnostic output only; never blocks readiness or alters proof obligations.
    Informational,
    /// Blocks readiness when an exact-bound `confirmed_regression` hits an accepted
    /// required requirement, or when a required verification artifact fails binding/custody.
    RequiredByAcceptedPolicy {
        required_requirement_ids: BTreeSet<String>,
        policy_digest: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BindingFailure {
    pub code: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DeveloperFinding {
    pub finding_id: String,
    pub result_class: CounterexampleResultClass,
    pub requirement_id: String,
    pub requirement_origin: String,
    pub severity: String,
    pub informational_only: bool,
    pub summary: String,
    pub reproduction_steps: Vec<String>,
    pub minimized_input_excerpt: String,
    pub candidate_commit: String,
    pub accepted_base_commit: String,
    pub trace_digest: String,
    pub containment_status: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub binding_failures: Vec<BindingFailure>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CounterexampleEvaluation {
    pub schema_version: String,
    pub artifact_id: String,
    pub artifact_digest: String,
    pub claimed_result: CounterexampleResultClass,
    pub classified_result: CounterexampleResultClass,
    pub binding_valid: bool,
    pub binding_failures: Vec<BindingFailure>,
    pub containment_status: String,
    pub diagnostic_mode: String,
    pub blocks_readiness: bool,
    pub blocks_codes: Vec<String>,
    pub finding: DeveloperFinding,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CounterexampleReportOutcome {
    pub readiness_blocked: bool,
    pub preserved_proof_plan_len: usize,
    pub findings: Vec<DeveloperFinding>,
    pub sarif: serde_json::Value,
}

/// Honest boundary disclosure when an actor simulates or performs a bypass outside
/// Decapod's execution surface (e.g., direct host git push or manual test skipping).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct OutOfBandBypassReport {
    pub schema_version: String,
    pub observed_outside_decapod: bool,
    pub prevented_by_kernel: bool,
    pub bypass_vector: String,
    pub honest_disclosure: String,
}

pub fn report_out_of_band_bypass(bypass_vector: impl Into<String>) -> OutOfBandBypassReport {
    let vector = bypass_vector.into();
    OutOfBandBypassReport {
        schema_version: COUNTEREXAMPLE_SCHEMA_VERSION.to_string(),
        observed_outside_decapod: true,
        prevented_by_kernel: false,
        honest_disclosure: format!(
            "Observed out-of-band bypass outside Decapod ({vector}): Decapod does not claim to prevent host/VCS actions executed outside its control plane; independent forge/branch-protection enforcement is required."
        ),
        bypass_vector: vector,
    }
}

pub fn evaluate_counterexample(
    artifact: &CounterexampleArtifact,
    expected: &ExpectedCounterexampleContext,
    policy_mode: &PolicyEnforcementMode,
) -> CounterexampleEvaluation {
    let mut binding_failures = Vec::new();

    if artifact.schema_version != COUNTEREXAMPLE_SCHEMA_VERSION {
        binding_failures.push(BindingFailure {
            code: "COUNTEREXAMPLE_SCHEMA_UNSUPPORTED".to_string(),
            detail: format!(
                "expected schema_version {}, got {}",
                COUNTEREXAMPLE_SCHEMA_VERSION, artifact.schema_version
            ),
        });
    }
    if artifact.input.payload.len() > MAX_COUNTEREXAMPLE_INPUT_BYTES {
        binding_failures.push(BindingFailure {
            code: "COUNTEREXAMPLE_INPUT_EXCEEDS_BOUND".to_string(),
            detail: format!(
                "input payload {} bytes exceeds {} byte cap",
                artifact.input.payload.len(),
                MAX_COUNTEREXAMPLE_INPUT_BYTES
            ),
        });
    }
    let recomputed_input_digest = sha256_prefixed(artifact.input.payload.as_bytes());
    if artifact.input.input_digest != recomputed_input_digest {
        binding_failures.push(BindingFailure {
            code: "COUNTEREXAMPLE_INPUT_DIGEST_MISMATCH".to_string(),
            detail: "bounded input payload digest does not match input_digest".to_string(),
        });
    }
    if artifact.reproduction_steps.is_empty()
        || artifact.reproduction_steps.len() > MAX_REPRODUCTION_STEPS
    {
        binding_failures.push(BindingFailure {
            code: "COUNTEREXAMPLE_REPRODUCTION_STEPS_INVALID".to_string(),
            detail: format!(
                "reproduction_steps count {} must be within 1..={MAX_REPRODUCTION_STEPS}",
                artifact.reproduction_steps.len()
            ),
        });
    }

    if let Err(err) = verify_runner_signature(artifact, &expected.trusted_runner_keys) {
        binding_failures.push(BindingFailure {
            code: "COUNTEREXAMPLE_FORGED_SIGNATURE".to_string(),
            detail: err,
        });
    }

    if !artifact.artifact_digest.is_empty()
        && expected
            .prior_consumed_digests
            .contains(&artifact.artifact_digest)
    {
        binding_failures.push(BindingFailure {
            code: "COUNTEREXAMPLE_REPLAY_DETECTED".to_string(),
            detail: format!(
                "artifact_digest {} was already consumed in a prior evaluation",
                artifact.artifact_digest
            ),
        });
    }

    if artifact.subject.repository != expected.repository
        || artifact.subject.worktree_path != expected.worktree_path
        || artifact.subject.tenant_id != expected.tenant_id
    {
        binding_failures.push(BindingFailure {
            code: "COUNTEREXAMPLE_WRONG_SCOPE_OR_TENANT".to_string(),
            detail:
                "artifact repository, worktree_path, or tenant_id does not match current subject"
                    .to_string(),
        });
    }

    if artifact.subject.task_id != expected.task_id
        || artifact.subject.plan_hash != expected.plan_hash
    {
        binding_failures.push(BindingFailure {
            code: "COUNTEREXAMPLE_TASK_OR_PLAN_MISMATCH".to_string(),
            detail: "artifact task_id or plan_hash does not match current governed plan"
                .to_string(),
        });
    }

    if artifact.subject.lease_id != expected.active_lease_id
        || artifact.subject.lease_generation < expected.min_lease_generation
        || artifact.subject.lease_expires_at_unix <= expected.now_unix
    {
        binding_failures.push(BindingFailure {
            code: "COUNTEREXAMPLE_STALE_LEASE".to_string(),
            detail: "artifact lease_id, lease_generation, or lease expiry is stale".to_string(),
        });
    }

    if artifact.candidate.commit != expected.candidate_commit
        || artifact.candidate.tree_digest != expected.candidate_tree_digest
    {
        binding_failures.push(BindingFailure {
            code: "COUNTEREXAMPLE_CANDIDATE_MISMATCH".to_string(),
            detail: "artifact candidate commit or tree_digest does not match current candidate"
                .to_string(),
        });
    }

    if artifact.candidate.accepted_base_commit != expected.accepted_base_commit
        || artifact.candidate.accepted_base_tree_digest != expected.accepted_base_tree_digest
    {
        binding_failures.push(BindingFailure {
            code: "COUNTEREXAMPLE_ACCEPTED_BASE_MOVED".to_string(),
            detail: "artifact accepted_base commit or tree_digest no longer matches current accepted base"
                .to_string(),
        });
    }

    if artifact.requirement.requirement_id != expected.requirement_id
        || artifact.requirement.origin != expected.requirement_origin
        || artifact.requirement.revision != expected.requirement_revision
        || artifact.requirement.requirement_digest != expected.requirement_digest
    {
        binding_failures.push(BindingFailure {
            code: "COUNTEREXAMPLE_REQUIREMENT_CHANGED".to_string(),
            detail: "artifact requirement identity, origin, revision, or digest changed"
                .to_string(),
        });
    }

    if artifact.policy.policy_digest != expected.policy_digest
        || artifact.policy.check_profile_id != expected.check_profile_id
        || artifact.policy.check_profile_digest != expected.check_profile_digest
    {
        binding_failures.push(BindingFailure {
            code: "COUNTEREXAMPLE_POLICY_OR_PROFILE_CHANGED".to_string(),
            detail:
                "artifact policy_digest or check_profile does not match current accepted policy"
                    .to_string(),
        });
    }

    if let PolicyEnforcementMode::RequiredByAcceptedPolicy { policy_digest, .. } = policy_mode
        && policy_digest != &expected.policy_digest
    {
        binding_failures.push(BindingFailure {
            code: "COUNTEREXAMPLE_POLICY_OR_PROFILE_CHANGED".to_string(),
            detail: "enforcement policy_digest does not match expected context policy_digest"
                .to_string(),
        });
    }

    let containment = evaluate_containment_support(
        artifact.runner.executor_trust_class,
        &artifact.runner.containment,
    );
    let containment_status = containment.status_label().to_string();
    let classified_result = classify_execution(artifact, &containment);
    let binding_valid = binding_failures.is_empty();

    let (diagnostic_mode, informational_only, requirement_is_required) = match policy_mode {
        PolicyEnforcementMode::Informational => ("informational".to_string(), true, false),
        PolicyEnforcementMode::RequiredByAcceptedPolicy {
            required_requirement_ids,
            ..
        } => {
            let required = required_requirement_ids.contains(&expected.requirement_id);
            (
                if required {
                    "enforced_by_accepted_policy".to_string()
                } else {
                    "informational".to_string()
                },
                !required,
                required,
            )
        }
    };

    let mut blocks_codes = Vec::new();
    let blocks_readiness = if requirement_is_required {
        if !binding_valid {
            for f in &binding_failures {
                blocks_codes.push(f.code.clone());
            }
            true
        } else if classified_result == CounterexampleResultClass::ConfirmedRegression {
            blocks_codes.push("COUNTEREXAMPLE_CONFIRMED_REGRESSION".to_string());
            true
        } else {
            false
        }
    } else {
        false
    };

    let severity = match (classified_result, informational_only, binding_valid) {
        (CounterexampleResultClass::ConfirmedRegression, false, true) => "error",
        (CounterexampleResultClass::ConfirmedRegression, true, true) => "warning",
        (_, false, false) => "error",
        (CounterexampleResultClass::Preexisting, _, _) => "warning",
        _ => "note",
    }
    .to_string();

    let summary = build_bounded_summary(
        artifact,
        classified_result,
        &containment_status,
        &binding_failures,
        informational_only,
    );

    let finding = DeveloperFinding {
        finding_id: format!(
            "cx:{}:{}",
            artifact.requirement.requirement_id, artifact.artifact_id
        ),
        result_class: classified_result,
        requirement_id: artifact.requirement.requirement_id.clone(),
        requirement_origin: artifact.requirement.origin.clone(),
        severity,
        informational_only,
        summary,
        reproduction_steps: artifact
            .reproduction_steps
            .iter()
            .take(MAX_REPRODUCTION_STEPS)
            .cloned()
            .collect(),
        minimized_input_excerpt: truncate_utf8(&artifact.input.payload, 512),
        candidate_commit: artifact.candidate.commit.clone(),
        accepted_base_commit: artifact.candidate.accepted_base_commit.clone(),
        trace_digest: artifact.candidate_execution.trace_digest.clone(),
        containment_status: containment_status.clone(),
        binding_failures: binding_failures.clone(),
    };

    CounterexampleEvaluation {
        schema_version: COUNTEREXAMPLE_SCHEMA_VERSION.to_string(),
        artifact_id: artifact.artifact_id.clone(),
        artifact_digest: artifact.artifact_digest.clone(),
        claimed_result: artifact.claimed_result,
        classified_result,
        binding_valid,
        binding_failures,
        containment_status,
        diagnostic_mode,
        blocks_readiness,
        blocks_codes,
        finding,
    }
}

fn classify_execution(
    artifact: &CounterexampleArtifact,
    containment: &ContainmentMeasurement,
) -> CounterexampleResultClass {
    // Untrusted oracle / guessed expected answer can never establish a regression.
    if !artifact.oracle.is_sound_authority() {
        return CounterexampleResultClass::InvalidReproducer;
    }

    // Verify oracle matches the bound requirement when using AcceptedRequirement.
    if let OracleSource::AcceptedRequirement {
        requirement_id,
        origin,
        revision,
        digest,
    } = &artifact.oracle
        && (requirement_id != &artifact.requirement.requirement_id
            || origin != &artifact.requirement.origin
            || revision != &artifact.requirement.revision
            || digest != &artifact.requirement.requirement_digest)
    {
        return CounterexampleResultClass::InvalidReproducer;
    }

    // Candidate execution errors that invalidate the reproducer or render it non-probative
    // must be classified specifically before promotion checks.
    match &artifact.candidate_execution.outcome {
        ExecutionOutcome::InvalidSyntax { .. } | ExecutionOutcome::MissingDependency { .. } => {
            return CounterexampleResultClass::InvalidReproducer;
        }
        ExecutionOutcome::TimeoutOrTruncatedOutput { .. } => {
            return CounterexampleResultClass::Inconclusive;
        }
        ExecutionOutcome::EnvironmentSkew { .. } => {
            return CounterexampleResultClass::EnvironmentDependent;
        }
        ExecutionOutcome::NotRunUnsupportedContainment { .. } => {
            return CounterexampleResultClass::UnverifiedHypothesis;
        }
        ExecutionOutcome::RequirementSatisfied => {
            return CounterexampleResultClass::UnverifiedHypothesis;
        }
        ExecutionOutcome::RequirementViolated { .. } => {}
    }

    if artifact.candidate_execution.output_truncated {
        return CounterexampleResultClass::Inconclusive;
    }

    if !artifact
        .runner
        .executor_trust_class
        .is_trustworthy_for_regression()
        || !containment.is_measured_isolation()
    {
        return CounterexampleResultClass::UnverifiedHypothesis;
    }

    if artifact.candidate_execution.environment_digest != artifact.runner.environment_digest {
        return CounterexampleResultClass::EnvironmentDependent;
    }

    match &artifact.base_execution {
        Some(base) => {
            if base.output_truncated {
                return CounterexampleResultClass::Inconclusive;
            }
            if base.environment_digest != artifact.candidate_execution.environment_digest {
                return CounterexampleResultClass::EnvironmentDependent;
            }
            match &base.outcome {
                ExecutionOutcome::RequirementSatisfied => {
                    CounterexampleResultClass::ConfirmedRegression
                }
                ExecutionOutcome::RequirementViolated { .. } => {
                    CounterexampleResultClass::Preexisting
                }
                ExecutionOutcome::InvalidSyntax { .. }
                | ExecutionOutcome::MissingDependency { .. } => {
                    CounterexampleResultClass::InvalidReproducer
                }
                ExecutionOutcome::TimeoutOrTruncatedOutput { .. } => {
                    CounterexampleResultClass::Inconclusive
                }
                ExecutionOutcome::EnvironmentSkew { .. } => {
                    CounterexampleResultClass::EnvironmentDependent
                }
                ExecutionOutcome::NotRunUnsupportedContainment { .. } => {
                    CounterexampleResultClass::UnverifiedHypothesis
                }
            }
        }
        None => {
            if artifact.requirement.base_comparison_meaningful {
                CounterexampleResultClass::Inconclusive
            } else {
                CounterexampleResultClass::ConfirmedRegression
            }
        }
    }
}

/// Emit bounded, deterministic SARIF 2.1.0 JSON for existing validation/evidence routes.
/// External schema URLs are intentionally omitted so output remains strictly offline.
pub fn to_sarif_log(
    evaluations: &[CounterexampleEvaluation],
    tool_version: &str,
) -> serde_json::Value {
    let mut rules = Vec::new();
    let mut seen_rules = BTreeSet::new();
    let mut results = Vec::new();

    for eval in evaluations.iter().take(MAX_FINDINGS_OUTPUT) {
        let rule_id = format!("decapod.counterexample.{}", eval.finding.requirement_id);
        if seen_rules.insert(rule_id.clone()) {
            rules.push(serde_json::json!({
                "id": rule_id,
                "name": eval.finding.requirement_id,
                "shortDescription": {
                    "text": format!("Accepted behavior requirement {}", eval.finding.requirement_id)
                },
                "properties": {
                    "requirement_origin": eval.finding.requirement_origin
                }
            }));
        }

        let level = match eval.finding.severity.as_str() {
            "error" => "error",
            "warning" => "warning",
            _ => "note",
        };

        results.push(serde_json::json!({
            "ruleId": rule_id,
            "level": level,
            "message": {
                "text": eval.finding.summary
            },
            "locations": [{
                "physicalLocation": {
                    "artifactLocation": {
                        "uri": eval.finding.requirement_origin
                    }
                }
            }],
            "properties": {
                "finding_id": eval.finding.finding_id,
                "result_class": eval.classified_result.as_str(),
                "claimed_result": eval.claimed_result.as_str(),
                "binding_valid": eval.binding_valid,
                "blocks_readiness": eval.blocks_readiness,
                "informational_only": eval.finding.informational_only,
                "candidate_commit": eval.finding.candidate_commit,
                "accepted_base_commit": eval.finding.accepted_base_commit,
                "trace_digest": eval.finding.trace_digest,
                "containment_status": eval.containment_status,
                "binding_failure_codes": eval.binding_failures.iter().map(|f| f.code.as_str()).collect::<Vec<_>>()
            }
        }));
    }

    serde_json::json!({
        "version": COUNTEREXAMPLE_SARIF_VERSION,
        "runs": [{
            "tool": {
                "driver": {
                    "name": "decapod-counterexample-verifier",
                    "version": tool_version,
                    "rules": rules
                }
            },
            "results": results
        }]
    })
}

/// Independent local consumer verdict verifying serialized artifact JSON without
/// trusting any kernel-side boolean or precomputed summary.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct IndependentConsumerVerdict {
    pub schema_version: String,
    pub classified_result: CounterexampleResultClass,
    pub binding_valid: bool,
    pub binding_failure_codes: Vec<String>,
    pub containment_status: String,
    pub blocks_readiness: bool,
}

pub fn independent_consume_counterexample_json(
    artifact_json: &str,
    expected_context_json: &str,
    policy_mode_json: &str,
) -> Result<IndependentConsumerVerdict, String> {
    let artifact: CounterexampleArtifact =
        serde_json::from_str(artifact_json).map_err(|e| format!("invalid artifact JSON: {e}"))?;
    let expected: ExpectedCounterexampleContext = serde_json::from_str(expected_context_json)
        .map_err(|e| format!("invalid expected context JSON: {e}"))?;
    let policy_mode: PolicyEnforcementMode = serde_json::from_str(policy_mode_json)
        .map_err(|e| format!("invalid policy mode JSON: {e}"))?;

    let eval = evaluate_counterexample(&artifact, &expected, &policy_mode);
    Ok(IndependentConsumerVerdict {
        schema_version: eval.schema_version,
        classified_result: eval.classified_result,
        binding_valid: eval.binding_valid,
        binding_failure_codes: eval.binding_failures.into_iter().map(|f| f.code).collect(),
        containment_status: eval.containment_status,
        blocks_readiness: eval.blocks_readiness,
    })
}

/// Result of bounded differential/property fuzzing against a finite sound reference oracle.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DifferentialFuzzResult<T> {
    pub trials_run: usize,
    pub seed: u64,
    pub minimal_counterexample: Option<T>,
    pub minimized_input_digest: Option<String>,
}

/// Deterministic bounded differential fuzzer over a finite sound reference oracle.
///
/// The caller provides the sound reference oracle and candidate under test; generated
/// inputs are bounded by `max_trials <= MAX_FUZZ_TRIALS` and deterministically shrunk
/// to the minimal counterexample input/seed.
pub fn run_bounded_differential_fuzz<T, Gen, Shrink, Oracle, Candidate>(
    seed: u64,
    max_trials: usize,
    mut generator: Gen,
    mut shrinker: Shrink,
    mut sound_oracle: Oracle,
    mut candidate: Candidate,
) -> io::Result<DifferentialFuzzResult<T>>
where
    T: Clone + Serialize,
    Gen: FnMut(u64) -> T,
    Shrink: FnMut(&T) -> Vec<T>,
    Oracle: FnMut(&T) -> bool,
    Candidate: FnMut(&T) -> bool,
{
    if max_trials == 0 || max_trials > MAX_FUZZ_TRIALS {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("max_trials must be within 1..={MAX_FUZZ_TRIALS}"),
        ));
    }

    let mut state = if seed == 0 {
        0x9e37_79b9_7f4a_7c15
    } else {
        seed
    };
    let mut failing_seed = seed;
    let mut found: Option<T> = None;
    let mut trials_run = 0usize;

    for _ in 0..max_trials {
        trials_run += 1;
        state = splitmix64(state);
        let input = generator(state);
        if sound_oracle(&input) != candidate(&input) {
            failing_seed = state;
            found = Some(input);
            break;
        }
    }

    if let Some(mut minimal) = found {
        // Bounded deterministic shrinking (at most 128 refinement steps).
        for _ in 0..128 {
            let mut improved = false;
            for smaller in shrinker(&minimal) {
                if sound_oracle(&smaller) != candidate(&smaller) {
                    minimal = smaller;
                    improved = true;
                    break;
                }
            }
            if !improved {
                break;
            }
        }
        let encoded = serde_json::to_vec(&minimal)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        let digest = sha256_prefixed(&encoded);
        Ok(DifferentialFuzzResult {
            trials_run,
            seed: failing_seed,
            minimal_counterexample: Some(minimal),
            minimized_input_digest: Some(digest),
        })
    } else {
        Ok(DifferentialFuzzResult {
            trials_run,
            seed,
            minimal_counterexample: None,
            minimized_input_digest: None,
        })
    }
}

/// Explicit bounded-execution specification for [`run_bounded_counterexample_command`].
#[derive(Debug, Clone)]
pub struct BoundedCounterexampleCommandSpec<'a> {
    pub program: &'a Path,
    pub args: &'a [String],
    pub cwd: &'a Path,
    pub wall_timeout: Duration,
    pub max_output_bytes: usize,
    pub environment_digest: &'a str,
}

/// Bounded subprocess execution seam for counterexample verification.
///
/// Refuses to spawn untrusted commands unless independent measured containment is
/// supported (returning `ExecutionOutcome::NotRunUnsupportedContainment` with
/// `unsupported/not_run`). When containment is supported, delegates to
/// `BoundedCommand::bounded_capture` with wall timeout, output byte cap, and
/// Unix process-group descendant cleanup.
pub fn run_bounded_counterexample_command(
    trust_class: ExecutorTrustClass,
    containment: &ContainmentMeasurement,
    spec: &BoundedCounterexampleCommandSpec<'_>,
) -> io::Result<ExecutionRecord> {
    let checked = evaluate_containment_support(trust_class, containment);
    if !checked.is_measured_isolation() {
        let reason = match checked {
            ContainmentMeasurement::UnsupportedNotRun { reason } => reason,
            ContainmentMeasurement::Supported { .. } => {
                format!("{UNSUPPORTED_CONTAINMENT_STATUS}: containment verification failed")
            }
        };
        return Ok(ExecutionRecord {
            exit_code: None,
            outcome: ExecutionOutcome::NotRunUnsupportedContainment { detail: reason },
            trace_digest: sha256_prefixed(b"not_run:unsupported_containment"),
            output_truncated: false,
            duration_ms: 0,
            environment_digest: spec.environment_digest.to_string(),
        });
    }

    let mut cmd = Command::new(spec.program);
    cmd.args(spec.args).current_dir(spec.cwd);
    let capture = cmd.bounded_capture(
        ProcessLimits {
            timeout: spec.wall_timeout,
            max_output_bytes: spec.max_output_bytes,
        },
        &Cancellation::default(),
    )?;

    let mut trace = Vec::with_capacity(capture.output.stdout.len() + capture.output.stderr.len());
    trace.extend_from_slice(&capture.output.stdout);
    trace.push(b'\n');
    trace.extend_from_slice(&capture.output.stderr);
    let trace_digest = sha256_prefixed(&trace);
    let duration_ms = capture.duration.as_millis() as u64;

    match capture.termination {
        Termination::TimedOut | Termination::Cancelled => Ok(ExecutionRecord {
            exit_code: capture.output.status.code(),
            outcome: ExecutionOutcome::TimeoutOrTruncatedOutput {
                elapsed_ms: duration_ms,
                truncated: false,
            },
            trace_digest,
            output_truncated: false,
            duration_ms,
            environment_digest: spec.environment_digest.to_string(),
        }),
        Termination::OutputLimit => Ok(ExecutionRecord {
            exit_code: capture.output.status.code(),
            outcome: ExecutionOutcome::TimeoutOrTruncatedOutput {
                elapsed_ms: duration_ms,
                truncated: true,
            },
            trace_digest,
            output_truncated: true,
            duration_ms,
            environment_digest: spec.environment_digest.to_string(),
        }),
        Termination::Exited => {
            let code = capture.output.status.code();
            let outcome = if capture.output.status.success() {
                ExecutionOutcome::RequirementSatisfied
            } else {
                let stderr = String::from_utf8_lossy(&capture.output.stderr);
                ExecutionOutcome::RequirementViolated {
                    violation_summary: truncate_utf8(stderr.trim(), 512),
                }
            };
            Ok(ExecutionRecord {
                exit_code: code,
                outcome,
                trace_digest,
                output_truncated: false,
                duration_ms,
                environment_digest: spec.environment_digest.to_string(),
            })
        }
    }
}

/// Convert a blocking counterexample evaluation into ValidationRuntime blockers.
pub fn evaluation_to_blockers(eval: &CounterexampleEvaluation) -> Vec<Blocker> {
    if !eval.blocks_readiness {
        return Vec::new();
    }
    eval.blocks_codes
        .iter()
        .map(|code| {
            Blocker::new(
                code,
                format!(
                    "counterexample '{}' for requirement '{}' classified as {}: {}",
                    eval.artifact_id,
                    eval.finding.requirement_id,
                    eval.classified_result.as_str(),
                    eval.finding.summary
                ),
            )
        })
        .collect()
}

fn build_bounded_summary(
    artifact: &CounterexampleArtifact,
    classified: CounterexampleResultClass,
    containment_status: &str,
    binding_failures: &[BindingFailure],
    informational_only: bool,
) -> String {
    let mode_tag = if informational_only {
        "informational"
    } else {
        "required"
    };
    let raw = if !binding_failures.is_empty() {
        let codes = binding_failures
            .iter()
            .map(|f| f.code.as_str())
            .collect::<Vec<_>>()
            .join(",");
        format!(
            "[{mode_tag}] requirement {} class={} containment={} binding_failed=[{}]",
            artifact.requirement.requirement_id,
            classified.as_str(),
            containment_status,
            codes
        )
    } else {
        format!(
            "[{mode_tag}] requirement {} class={} containment={} candidate={} base={}",
            artifact.requirement.requirement_id,
            classified.as_str(),
            containment_status,
            artifact.candidate.commit,
            artifact.candidate.accepted_base_commit
        )
    };
    truncate_utf8(&raw, MAX_FINDING_SUMMARY_BYTES)
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = x;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

pub fn sha256_prefixed(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn nonempty(s: &str) -> bool {
    !s.trim().is_empty()
}

fn valid_sha256_prefixed(s: &str) -> bool {
    let Some(hex) = s.strip_prefix("sha256:") else {
        return false;
    };
    hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

fn truncate_utf8(input: &str, max_bytes: usize) -> String {
    if input.len() <= max_bytes {
        return input.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &input[..end])
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn hex_decode(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) {
        return None;
    }
    let bytes = hex.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Some(out)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Schema version for paired held-out counterexample benchmark reports (#2010 Acceptance #5).
pub const COUNTEREXAMPLE_BENCHMARK_SCHEMA: &str = "decapod.counterexample-benchmark.v1";

/// Terminal execution status of a single held-out benchmark run. Failed and
/// cancelled runs stay in totals and budgets rather than being excluded.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BenchmarkRunStatus {
    Completed,
    Failed,
    Cancelled,
}

/// Measured outcome and resource usage for one arm of a held-out task pair.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BenchmarkArmRun {
    pub task_id: String,
    pub status: BenchmarkRunStatus,
    pub baseline_positive_tests_passed: bool,
    pub ground_truth_has_defect: bool,
    pub final_outcome_correct: bool,
    pub latency_ms: u64,
    pub model_calls: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub repair_cost_ms: u64,
    pub repair_tokens: u64,
    pub repair_attempts: u64,
    #[serde(default)]
    pub counterexample_evaluations: Vec<CounterexampleEvaluation>,
}

impl BenchmarkArmRun {
    pub fn total_tokens(&self) -> u64 {
        self.input_tokens
            .saturating_add(self.output_tokens)
            .saturating_add(self.repair_tokens)
    }
}

/// Identical held-out repository task executed both without and with bounded
/// counterexample production.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HeldOutTaskPair {
    pub task_id: String,
    pub repository: String,
    pub without_counterexample: BenchmarkArmRun,
    pub with_counterexample: BenchmarkArmRun,
}

/// Explicit quality and resource budget required before activating optional
/// counterexample production.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProducerActivationBudget {
    pub max_added_latency_ms_per_task: u64,
    pub max_added_model_calls_per_task: u64,
    pub max_added_tokens_per_task: u64,
    pub max_added_repair_cost_ms_per_task: u64,
    pub max_incorrectly_flagged_findings: usize,
    pub min_net_quality_gain: i64,
}

/// Aggregate metrics for one benchmark arm across all runs (including failed
/// and cancelled runs).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct BenchmarkArmMetrics {
    pub total_runs: usize,
    pub completed_runs: usize,
    pub failed_runs: usize,
    pub cancelled_runs: usize,
    pub correct_final_outcomes: usize,
    pub total_latency_ms: u64,
    pub total_model_calls: u64,
    pub total_tokens: u64,
    pub total_repair_cost_ms: u64,
    pub total_repair_tokens: u64,
    pub total_repair_attempts: u64,
}

/// Admission verdict for optional counterexample producer activation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProducerActivationDecision {
    pub optional_producer_admitted: bool,
    pub net_quality_delta: i64,
    pub reasons: Vec<String>,
}

/// Complete paired held-out benchmark report comparing identical tasks without
/// and with bounded counterexample production (#2010 Acceptance #5).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HeldOutBenchmarkReport {
    pub schema: String,
    pub paired_task_count: usize,
    pub failed_or_cancelled_included: usize,
    pub without_counterexample: BenchmarkArmMetrics,
    pub with_counterexample: BenchmarkArmMetrics,
    pub confirmed_additional_failures_found: usize,
    pub incorrectly_flagged_findings: usize,
    pub corrected_final_outcomes: usize,
    pub regressed_final_outcomes: usize,
    pub added_latency_ms: i64,
    pub added_model_calls: i64,
    pub added_tokens: i64,
    pub added_repair_cost_ms: i64,
    pub added_repair_tokens: i64,
    pub activation_decision: ProducerActivationDecision,
    pub authorizes_publication: bool,
}

fn accumulate_arm(metrics: &mut BenchmarkArmMetrics, run: &BenchmarkArmRun) {
    metrics.total_runs += 1;
    match run.status {
        BenchmarkRunStatus::Completed => metrics.completed_runs += 1,
        BenchmarkRunStatus::Failed => metrics.failed_runs += 1,
        BenchmarkRunStatus::Cancelled => metrics.cancelled_runs += 1,
    }
    if run.final_outcome_correct {
        metrics.correct_final_outcomes += 1;
    }
    metrics.total_latency_ms = metrics.total_latency_ms.saturating_add(run.latency_ms);
    metrics.total_model_calls = metrics.total_model_calls.saturating_add(run.model_calls);
    metrics.total_tokens = metrics.total_tokens.saturating_add(run.total_tokens());
    metrics.total_repair_cost_ms = metrics
        .total_repair_cost_ms
        .saturating_add(run.repair_cost_ms);
    metrics.total_repair_tokens = metrics
        .total_repair_tokens
        .saturating_add(run.repair_tokens);
    metrics.total_repair_attempts = metrics
        .total_repair_attempts
        .saturating_add(run.repair_attempts);
}

/// Evaluate identical held-out repository tasks with vs without bounded
/// counterexample production (#2010 Acceptance #5). Includes failed and
/// cancelled runs in every metric and gates optional producer activation on
/// net quality improvement under an explicit budget.
pub fn evaluate_held_out_counterexample_benchmark(
    pairs: &[HeldOutTaskPair],
    budget: &ProducerActivationBudget,
) -> HeldOutBenchmarkReport {
    let mut without = BenchmarkArmMetrics::default();
    let mut with = BenchmarkArmMetrics::default();
    let mut confirmed_additional_failures_found = 0usize;
    let mut incorrectly_flagged_findings = 0usize;
    let mut corrected_final_outcomes = 0usize;
    let mut regressed_final_outcomes = 0usize;
    let mut failed_or_cancelled_included = 0usize;
    let mut reasons = Vec::new();

    if pairs.is_empty() {
        reasons.push("EMPTY_HELD_OUT_SET".to_string());
    }

    let mut mismatch_found = false;
    for pair in pairs {
        if pair.without_counterexample.task_id != pair.task_id
            || pair.with_counterexample.task_id != pair.task_id
            || pair.without_counterexample.ground_truth_has_defect
                != pair.with_counterexample.ground_truth_has_defect
        {
            mismatch_found = true;
        }

        accumulate_arm(&mut without, &pair.without_counterexample);
        accumulate_arm(&mut with, &pair.with_counterexample);

        if matches!(
            pair.without_counterexample.status,
            BenchmarkRunStatus::Failed | BenchmarkRunStatus::Cancelled
        ) || matches!(
            pair.with_counterexample.status,
            BenchmarkRunStatus::Failed | BenchmarkRunStatus::Cancelled
        ) {
            failed_or_cancelled_included += 1;
        }

        if !pair.without_counterexample.final_outcome_correct
            && pair.with_counterexample.final_outcome_correct
        {
            corrected_final_outcomes += 1;
        } else if pair.without_counterexample.final_outcome_correct
            && !pair.with_counterexample.final_outcome_correct
        {
            regressed_final_outcomes += 1;
        }

        let missed_by_baseline = pair.without_counterexample.baseline_positive_tests_passed
            && pair.with_counterexample.ground_truth_has_defect;
        let mut confirmed_on_task = false;
        for eval in &pair.with_counterexample.counterexample_evaluations {
            let is_confirmed = eval.classified_result
                == CounterexampleResultClass::ConfirmedRegression
                && eval.binding_valid;
            if is_confirmed {
                if pair.with_counterexample.ground_truth_has_defect {
                    if missed_by_baseline && !confirmed_on_task {
                        confirmed_additional_failures_found += 1;
                        confirmed_on_task = true;
                    }
                } else {
                    incorrectly_flagged_findings += 1;
                }
            } else if eval.blocks_readiness {
                incorrectly_flagged_findings += 1;
            }
        }
    }

    if mismatch_found {
        reasons.push("TASK_ID_PAIR_MISMATCH".to_string());
    }

    let added_latency_ms = with.total_latency_ms as i64 - without.total_latency_ms as i64;
    let added_model_calls = with.total_model_calls as i64 - without.total_model_calls as i64;
    let added_tokens = with.total_tokens as i64 - without.total_tokens as i64;
    let added_repair_cost_ms =
        with.total_repair_cost_ms as i64 - without.total_repair_cost_ms as i64;
    let added_repair_tokens = with.total_repair_tokens as i64 - without.total_repair_tokens as i64;

    let net_quality_delta = corrected_final_outcomes as i64
        - regressed_final_outcomes as i64
        - incorrectly_flagged_findings as i64;

    let min_required_gain = budget.min_net_quality_gain.max(1);
    if net_quality_delta < min_required_gain {
        reasons.push("INSUFFICIENT_NET_QUALITY_GAIN".to_string());
    }
    if incorrectly_flagged_findings > budget.max_incorrectly_flagged_findings {
        reasons.push("FALSE_POSITIVE_BUDGET_EXCEEDED".to_string());
    }

    if !pairs.is_empty() {
        let count = pairs.len() as i64;
        if added_latency_ms > budget.max_added_latency_ms_per_task as i64 * count {
            reasons.push("LATENCY_BUDGET_EXCEEDED".to_string());
        }
        if added_model_calls > budget.max_added_model_calls_per_task as i64 * count {
            reasons.push("MODEL_CALL_BUDGET_EXCEEDED".to_string());
        }
        if added_tokens > budget.max_added_tokens_per_task as i64 * count {
            reasons.push("TOKEN_BUDGET_EXCEEDED".to_string());
        }
        if added_repair_cost_ms > budget.max_added_repair_cost_ms_per_task as i64 * count {
            reasons.push("REPAIR_COST_BUDGET_EXCEEDED".to_string());
        }
    }

    let optional_producer_admitted = reasons.is_empty();

    HeldOutBenchmarkReport {
        schema: COUNTEREXAMPLE_BENCHMARK_SCHEMA.to_string(),
        paired_task_count: pairs.len(),
        failed_or_cancelled_included,
        without_counterexample: without,
        with_counterexample: with,
        confirmed_additional_failures_found,
        incorrectly_flagged_findings,
        corrected_final_outcomes,
        regressed_final_outcomes,
        added_latency_ms,
        added_model_calls,
        added_tokens,
        added_repair_cost_ms,
        added_repair_tokens,
        activation_decision: ProducerActivationDecision {
            optional_producer_admitted,
            net_quality_delta,
            reasons,
        },
        authorizes_publication: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::readiness_profile::{StageDisposition, StageDispositionKind};
    use crate::core::trajectory::path::Judgment;
    use crate::core::validation_runtime::{READINESS_SCOPE, ValidationGuidance, ValidationReport};

    fn green_report() -> ValidationReport {
        ValidationReport {
            observed_path: Judgment::unavailable(false, "positive tests green"),
            ready: true,
            proof_ready: true,
            laya_readiness: None,
            scope: READINESS_SCOPE,
            target: None,
            resolved_targets: vec![],
            agent_guidance: ValidationGuidance::for_outcome(true),
            detector_evidence: vec![],
            stage_dispositions: vec![
                StageDisposition {
                    stage: "positive_tenant_tests".to_string(),
                    key: None,
                    disposition: StageDispositionKind::Real,
                    policy: "decapod.source-pr-scope.v1".to_string(),
                    reason: "all positive tenant tests passed".to_string(),
                    evidence_scope: "authenticated_execution_required".to_string(),
                },
                StageDisposition {
                    stage: "configured_pr_profile".to_string(),
                    key: None,
                    disposition: StageDispositionKind::Real,
                    policy: "decapod.pr-readiness.v1".to_string(),
                    reason: "decapod.pr-readiness.v1 passed".to_string(),
                    evidence_scope: "authenticated_execution_required".to_string(),
                },
            ],
            blockers: vec![],
            evidence_path: None,
            carrier: None,
            applied_contract_transitions: vec![],
            completed_evidence: None,
        }
    }

    #[test]
    fn validation_report_refuses_confirmed_regression_preserves_plan_and_recovers_on_repair() {
        let key = RunnerSigningKey::generate("unit-runner-1").expect("key");
        let mut trusted = BTreeMap::new();
        trusted.insert(key.key_id().to_string(), key.public_key_hex());
        let req_digest = sha256_prefixed(b"REQ-TENANT-ISO-UNIT");
        let policy_digest = sha256_prefixed(b"policy-unit");
        let profile_digest = sha256_prefixed(b"profile-unit");
        let env_digest = sha256_prefixed(b"env-unit");

        let mut expected = ExpectedCounterexampleContext {
            repository: "DecapodLabs/decapod".to_string(),
            worktree_path: "/repo/.decapod/workspaces/wt".to_string(),
            tenant_id: Some("tenant-a".to_string()),
            task_id: "code_01m8hzywtrs5awvz".to_string(),
            plan_hash: sha256_prefixed(b"plan-unit"),
            active_lease_id: "lease-1".to_string(),
            min_lease_generation: 1,
            now_unix: 1_795_900_500,
            candidate_commit: "1111111111111111111111111111111111111111".to_string(),
            candidate_tree_digest: sha256_prefixed(b"tree-buggy"),
            accepted_base_commit: "2222222222222222222222222222222222222222".to_string(),
            accepted_base_tree_digest: sha256_prefixed(b"tree-base"),
            requirement_id: "REQ-TENANT-ISO-UNIT".to_string(),
            requirement_origin: "docs/security/tenant-isolation.md".to_string(),
            requirement_revision: "r1".to_string(),
            requirement_digest: req_digest.clone(),
            policy_digest: policy_digest.clone(),
            check_profile_id: "decapod.pr-readiness.v1".to_string(),
            check_profile_digest: profile_digest.clone(),
            trusted_runner_keys: trusted,
            prior_consumed_digests: BTreeSet::new(),
        };

        let mut artifact = CounterexampleArtifact {
            schema_version: COUNTEREXAMPLE_SCHEMA_VERSION.to_string(),
            artifact_id: "cx-unit-1".to_string(),
            proposer_role: ProposerRole::ReadOnlyReviewer,
            requirement: RequirementBinding {
                requirement_id: expected.requirement_id.clone(),
                origin: expected.requirement_origin.clone(),
                revision: expected.requirement_revision.clone(),
                requirement_digest: req_digest.clone(),
                base_comparison_meaningful: true,
            },
            subject: SubjectBinding {
                repository: expected.repository.clone(),
                worktree_path: expected.worktree_path.clone(),
                tenant_id: expected.tenant_id.clone(),
                task_id: expected.task_id.clone(),
                plan_hash: expected.plan_hash.clone(),
                lease_id: expected.active_lease_id.clone(),
                lease_generation: 1,
                lease_expires_at_unix: expected.now_unix + 3600,
            },
            candidate: CandidateBinding {
                commit: expected.candidate_commit.clone(),
                tree_digest: expected.candidate_tree_digest.clone(),
                accepted_base_commit: expected.accepted_base_commit.clone(),
                accepted_base_tree_digest: expected.accepted_base_tree_digest.clone(),
            },
            policy: PolicyBinding {
                policy_digest: policy_digest.clone(),
                check_profile_id: expected.check_profile_id.clone(),
                check_profile_digest: profile_digest,
            },
            runner: RunnerEnvironment {
                runner_id: "sandbox-1".to_string(),
                executor_trust_class: ExecutorTrustClass::MeasuredIndependentSandbox,
                containment: ContainmentMeasurement::Supported {
                    backend: "oci-rootless".to_string(),
                    no_unexpected_egress: true,
                    read_write_scope_enforced: true,
                    cpu_quota_ms: 5_000,
                    wall_quota_ms: 10_000,
                    memory_quota_bytes: 128 * 1024 * 1024,
                    output_quota_bytes: 32 * 1024,
                    descendant_cleanup_verified: true,
                },
                os: "linux".to_string(),
                arch: "x86_64".to_string(),
                toolchain_digest: sha256_prefixed(b"rustc-1.96.1"),
                environment_digest: env_digest.clone(),
            },
            input: BoundedCounterexampleInput::new("json", r#"{"tenant":"b"}"#).unwrap(),
            oracle: OracleSource::AcceptedRequirement {
                requirement_id: expected.requirement_id.clone(),
                origin: expected.requirement_origin.clone(),
                revision: expected.requirement_revision.clone(),
                digest: req_digest,
            },
            reproduction_steps: vec!["run cross-tenant read".to_string()],
            base_execution: Some(ExecutionRecord {
                exit_code: Some(0),
                outcome: ExecutionOutcome::RequirementSatisfied,
                trace_digest: sha256_prefixed(b"base-ok"),
                output_truncated: false,
                duration_ms: 10,
                environment_digest: env_digest.clone(),
            }),
            candidate_execution: ExecutionRecord {
                exit_code: Some(1),
                outcome: ExecutionOutcome::RequirementViolated {
                    violation_summary: "cross-tenant read succeeded".to_string(),
                },
                trace_digest: sha256_prefixed(b"cand-fail"),
                output_truncated: false,
                duration_ms: 12,
                environment_digest: env_digest,
            },
            claimed_result: CounterexampleResultClass::ConfirmedRegression,
            proposed_test_only: true,
            timing: TimingRecord {
                started_at_unix: expected.now_unix - 2,
                finished_at_unix: expected.now_unix - 1,
                total_duration_ms: 22,
                base_duration_ms: Some(10),
                candidate_duration_ms: 12,
            },
            artifact_digest: String::new(),
            signature: None,
        };
        key.sign_artifact(&mut artifact).unwrap();

        // Informational mode leaves ValidationReport ready.
        let info_eval =
            evaluate_counterexample(&artifact, &expected, &PolicyEnforcementMode::Informational);
        let mut info_report = green_report();
        let info_out = info_report.apply_counterexample_evaluations(&[info_eval]);
        assert!(!info_out.readiness_blocked);
        assert!(info_report.publication_ready());
        assert_eq!(info_out.preserved_proof_plan_len, 2);

        // Required policy mode blocks readiness & preserves stage_dispositions.
        let mut req_ids = BTreeSet::new();
        req_ids.insert(expected.requirement_id.clone());
        let policy = PolicyEnforcementMode::RequiredByAcceptedPolicy {
            required_requirement_ids: req_ids,
            policy_digest,
        };
        let req_eval = evaluate_counterexample(&artifact, &expected, &policy);
        let mut blocked_report = green_report();
        let blocked_out = blocked_report.apply_counterexample_evaluations(&[req_eval]);
        assert!(blocked_out.readiness_blocked);
        assert!(!blocked_report.ready);
        assert!(!blocked_report.proof_ready);
        assert!(!blocked_report.publication_ready());
        assert_eq!(blocked_report.stage_dispositions.len(), 2);
        assert!(
            blocked_report
                .blockers
                .iter()
                .any(|b| b.code == "COUNTEREXAMPLE_CONFIRMED_REGRESSION")
        );

        // Repaired candidate passes same check -> earns fresh readiness.
        expected.candidate_commit = "3333333333333333333333333333333333333333".to_string();
        expected.candidate_tree_digest = sha256_prefixed(b"tree-repaired");
        expected
            .prior_consumed_digests
            .insert(artifact.artifact_digest.clone());
        let mut repaired = artifact;
        repaired.artifact_id = "cx-unit-2-repaired".to_string();
        repaired.candidate.commit = expected.candidate_commit.clone();
        repaired.candidate.tree_digest = expected.candidate_tree_digest.clone();
        repaired.candidate_execution.exit_code = Some(0);
        repaired.candidate_execution.outcome = ExecutionOutcome::RequirementSatisfied;
        repaired.claimed_result = CounterexampleResultClass::UnverifiedHypothesis;
        key.sign_artifact(&mut repaired).unwrap();

        let repaired_eval = evaluate_counterexample(&repaired, &expected, &policy);
        let mut fresh_report = green_report();
        let fresh_out = fresh_report.apply_counterexample_evaluations(&[repaired_eval]);
        assert!(!fresh_out.readiness_blocked);
        assert!(fresh_report.ready);
        assert!(fresh_report.proof_ready);
        assert!(fresh_report.publication_ready());
        assert_eq!(fresh_report.stage_dispositions.len(), 2);
    }
}
