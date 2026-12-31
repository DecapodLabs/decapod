//! Harness-independent pre-action admission, post-action effect reconciliation,
//! host enforcement conformance matrix, and four-question composite audit
//! (`DecapodLabs/decapod#2031`, `DecapodLabs/decapod#1964`, `#2047`).
//!
//! Enforces three core invariants without introducing a daemon or generic tool runtime:
//! 1. **Authority cannot be self-generated**: independently established canonical
//!    workspace boundaries, custody generation, accepted intent/obligation revisions,
//!    and trusted operator overrides can never be expanded by model-generated `cwd`,
//!    agent-supplied paths, tool aliases, or agent-editable repository config
//!    (directly eliminating the `GHSA-w5fx-fh39-j5rw` / `CVE-2025-59532` path-root class).
//! 2. **Admission remains applicable at execution**: every pre-action decision binds
//!    a cryptographic `admitted_digest` over normalized arguments, canonical targets,
//!    custody generation, intent/obligation revision, nonce, and expiry; post-action
//!    reconciliation rejects TOCTOU argument/path mutation, custody rotation,
//!    revocation, expiry, and nonce replay.
//! 3. **Evidence reflects actual enforcement**: tool permission, agent completion
//!    claim, executed argument digest, and independent host-observed effect remain
//!    distinct observations; `enforced`, `cooperative`, `unsupported`, and `not_run`
//!    host enforcement modes never collapse, and a valid downstream result produced
//!    through a bypassed or disabled hook cannot retroactively become governed readiness.

mod assignment;
pub mod scoped_containment;
pub use assignment::SignedAssignment;
use assignment::StoredAdmission;
pub use scoped_containment::*;

use crate::core::bounded_process::{
    BUILD_TIMEOUT, BoundedCommand, CONTROL_TIMEOUT, Cancellation, ProcessLimits, Termination,
};
use crate::core::broker::DbBroker;
use crate::core::confinement_assurance::{hash_file_sha256, scrub_inherited_environment};
use crate::core::container_runtime;
use crate::core::db::OptionalExtension;
use crate::core::error::DecapodError;
use crate::core::schemas;
use crate::core::store::{Store, StoreKind};
use crate::core::time;
use crate::core::todo;
use crate::core::trace::redact_string;
use crate::core::witness_store::{HostWitnessStore, WitnessKind, WitnessRecord, WitnessStore};
use crate::core::workspace;
use crate::plugins::policy as decapod_policy;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

pub const ACTION_ADMISSION_REQUEST_SCHEMA: &str = "decapod.action-admission-request.v1";
pub const ACTION_ADMISSION_DECISION_SCHEMA: &str = "decapod.action-admission-decision.v1";
pub const ACTION_EFFECT_RECEIPT_SCHEMA: &str = "decapod.action-effect-receipt.v1";
pub const HOST_ENFORCEMENT_MATRIX_SCHEMA: &str = "decapod.host-enforcement-matrix.v1";
pub const FOUR_QUESTION_AUDIT_SCHEMA: &str = "decapod.four-question-audit.v1";
pub const PERSISTED_ADMISSION_RECORD_SCHEMA: &str = "decapod.persisted-admission.v1";
pub const KERNEL_EXECUTION_WITNESS_SCHEMA: &str = "decapod.kernel-execution-witness.v1";
pub const DURABLE_FLOW_TAINT_SCHEMA: &str = "decapod.durable-flow-taint.v1";
pub const SECURITY_READINESS_SCHEMA: &str = "decapod.security-readiness.v1";
pub const CLOUD_SECURITY_EVIDENCE_SCHEMA: &str = "decapod.cloud-security-evidence.v1";
pub const BOUNDARY_OBSERVABILITY_SCHEMA: &str = "decapod.boundary-observability.v1";
pub const RESIDUAL_TRUST_ASSUMPTIONS_SCHEMA: &str = "decapod.residual-trust-assumptions.v1";

#[cfg(feature = "supabase-cloud")]
const MAX_CLOUD_RECEIPT_STREAM_PAGES: usize = 64;

const ACTION_NONCE_DEDUPE_PREFIX: &str = "action_admission_nonce:";
const ACTION_DENIAL_DEDUPE_PREFIX: &str = "action_admission_denial:";
const ACTION_DECISION_DEDUPE_PREFIX: &str = "action_admission_decision:";
const ACTION_EXEC_CLAIM_DEDUPE_PREFIX: &str = "action_execution_claim:";
const ACTION_EXEC_WITNESS_DEDUPE_PREFIX: &str = "action_execution_witness:";
const ACTION_RECONCILE_DEDUPE_PREFIX: &str = "action_reconcile_receipt:";
const ACTION_FLOW_TAINT_DEDUPE_PREFIX: &str = "action_flow_taint:";
const ACTION_TASK_FLOW_TAINT_DEDUPE_PREFIX: &str = "action_task_flow_taint:";

const SENSITIVE_TAINT_LABELS: &[&str] = &[
    "secret_input",
    "untrusted_remote_content",
    "credential_material",
    "private_tenant_data",
];

pub const MAX_TARGET_RESOURCES: usize = 64;
pub const MAX_LABELS: usize = 32;
pub const MAX_PURPOSE_BYTES: usize = 1024;
pub const MAX_METADATA_ENTRIES: usize = 32;
pub const MAX_METADATA_VALUE_BYTES: usize = 512;
pub const MAX_OVERRIDE_DURATION_SECS: u64 = 3600;
pub const MAX_ADMISSION_TTL_SECS: u64 = 900;

/// Environment flags that MUST NEVER silently downgrade mandatory admission policy to allow.
pub const FORBIDDEN_DOWNGRADE_ENV_FLAGS: &[&str] = &[
    "DECAPOD_SKIP_ADMISSION",
    "DECAPOD_BYPASS_ADMISSION",
    "DECAPOD_ALLOW_UNADMITTED",
    "DECAPOD_PERMISSIVE_ADMISSION",
    "DECAPOD_DISABLE_POLICY_GATES",
];

/// Tool names that can execute arbitrary subcommands or mutate state/network and therefore
/// cannot be accepted as `ReadOnly` by tool name alone.
const SHELL_OR_MUTATION_ALIAS_TOOLS: &[&str] = &[
    "sh",
    "bash",
    "zsh",
    "dash",
    "fish",
    "cmd",
    "powershell",
    "pwsh",
    "python",
    "python3",
    "node",
    "perl",
    "ruby",
    "eval",
    "exec",
    "curl",
    "wget",
    "nc",
    "ssh",
    "scp",
    "rsync",
    "rm",
    "mv",
    "chmod",
    "chown",
];

const SECRET_SUBSTRINGS: &[&str] = &[
    "SECRET",
    "TOKEN",
    "API_KEY",
    "PRIVATE_KEY",
    "PASSWORD",
    "CREDENTIAL",
    "BEARER ",
    "ghp_",
    "sk-",
    "AKIA",
];

/// Normalized consequential action class evaluated independently of raw tool name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionClass {
    ReadOnly,
    WorkspaceWrite,
    ProcessExec,
    VcsMutation,
    NetworkEgress,
    RemotePublication,
    CredentialAccess,
    /// Strictly Enforced-mode governed delivery actions (#2450).
    DeliveryRollback,
    FeatureFlagKillSwitch,
    SecretRotationTrigger,
    ReleaseTrainPromote,
    Unknown,
}

impl ActionClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::WorkspaceWrite => "workspace_write",
            Self::ProcessExec => "process_exec",
            Self::VcsMutation => "vcs_mutation",
            Self::NetworkEgress => "network_egress",
            Self::RemotePublication => "remote_publication",
            Self::CredentialAccess => "credential_access",
            Self::DeliveryRollback => "delivery_rollback",
            Self::FeatureFlagKillSwitch => "feature_flag_kill_switch",
            Self::SecretRotationTrigger => "secret_rotation_trigger",
            Self::ReleaseTrainPromote => "release_train_promote",
            Self::Unknown => "unknown",
        }
    }

    pub fn is_governed_delivery_action(self) -> bool {
        matches!(
            self,
            Self::DeliveryRollback
                | Self::FeatureFlagKillSwitch
                | Self::SecretRotationTrigger
                | Self::ReleaseTrainPromote
        )
    }

    pub fn is_governed_mutation_or_egress(self) -> bool {
        !matches!(self, Self::ReadOnly)
    }

    pub fn requires_workspace_path_confinement(self) -> bool {
        matches!(
            self,
            Self::ReadOnly | Self::WorkspaceWrite | Self::ProcessExec | Self::VcsMutation
        )
    }
}

/// Truthful classification of runtime mediation for a host profile + action class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnforcementMode {
    Enforced,
    Cooperative,
    Unsupported,
    NotRun,
}

impl EnforcementMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Enforced => "enforced",
            Self::Cooperative => "cooperative",
            Self::Unsupported => "unsupported",
            Self::NotRun => "not_run",
        }
    }
}

/// Deterministic pre-action policy verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdmissionVerdict {
    Allow,
    Deny,
    RequireScopedApproval,
    UnsupportedEnforcement,
}

/// Machine-readable cause codes for pre-action admission and reconciliation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AdmissionCauseCode {
    Admitted,
    UnknownOrMalformedRequest,
    PayloadLimitExceeded,
    SecretCollectionRefused,
    CwdOutsideBoundary,
    TargetOutsideBoundary,
    SymlinkEscapeDetected,
    SelfGeneratedAuthorityRejected,
    ToolNameAloneInsufficient,
    NetworkEgressDenied,
    RemotePublicationUnenforced,
    ApprovalRequired,
    ActionClassDenied,
    CustodyGenerationStale,
    CustodyRevoked,
    IdentityMismatch,
    IntentOrObligationRevisionMismatch,
    DelegationWideningDenied,
    NonceReplayed,
    AdmissionTimeoutOrUnavailable,
    MandatoryDowngradeFlagRejected,
    HookDisabledOrBypassed,
    EnforcementModeUnsupported,
    OverrideUntrustedOrExpired,
    OverrideTooBroad,
    UntrustedPolicyProvenance,
    TaintedEgressDenied,
}

/// Independent provenance classification for policy, custody, replay state,
/// admission decisions, and host observations (`#2031`, `#1964`).
///
/// Agent-controlled RPC parameters stay `CallerSuppliedUntrusted` and can never
/// manufacture authoritative admission or independently verified effects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProvenanceSource {
    KernelDerived,
    IndependentHostObserved,
    CallerSuppliedUntrusted,
    MissingOrUnverified,
}

/// Truthful qualification of the actual isolation boundary observed for an action,
/// distinguishing simulated profiles from independently observed enforcement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoundaryQualification {
    ObservedOciIsolation,
    ObservedHostMediated,
    CooperativeAdapterOnly,
    SimulatedProfile,
    UnmediatedBypass,
}

impl BoundaryQualification {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ObservedOciIsolation => "observed_oci_isolation",
            Self::ObservedHostMediated => "observed_host_mediated",
            Self::CooperativeAdapterOnly => "cooperative_adapter_only",
            Self::SimulatedProfile => "simulated_profile",
            Self::UnmediatedBypass => "unmediated_bypass",
        }
    }
}

/// Explicit provenance qualification record attached to every admission decision
/// and post-action effect receipt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdmissionProvenance {
    pub policy_provenance: ProvenanceSource,
    pub custody_provenance: ProvenanceSource,
    pub replay_state_provenance: ProvenanceSource,
    pub decision_provenance: ProvenanceSource,
    pub observation_provenance: ProvenanceSource,
    pub boundary_qualification: BoundaryQualification,
    pub authoritative: bool,
    pub simulated_profile: bool,
    #[serde(default)]
    pub qualification_notes: Vec<String>,
}

impl Default for AdmissionProvenance {
    fn default() -> Self {
        Self::simulated("evaluated against caller-supplied or in-memory fixture inputs")
    }
}

impl AdmissionProvenance {
    pub fn simulated(note: impl Into<String>) -> Self {
        Self {
            policy_provenance: ProvenanceSource::CallerSuppliedUntrusted,
            custody_provenance: ProvenanceSource::CallerSuppliedUntrusted,
            replay_state_provenance: ProvenanceSource::CallerSuppliedUntrusted,
            decision_provenance: ProvenanceSource::CallerSuppliedUntrusted,
            observation_provenance: ProvenanceSource::MissingOrUnverified,
            boundary_qualification: BoundaryQualification::SimulatedProfile,
            authoritative: false,
            simulated_profile: true,
            qualification_notes: vec![note.into()],
        }
    }
}

/// Independently verifiable OCI container boundary evidence submitted at post-action
/// reconciliation when claiming `oci_container_mediated_wrapper`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OciBoundaryEvidence {
    pub runtime: String,
    pub image_ref: String,
    pub container_id: String,
    pub mount_root: PathBuf,
    pub network_none: bool,
    pub cap_drop_all: bool,
    pub read_only_outside_workspace: bool,
    pub exit_code: i32,
    pub host_readback_digest: String,
}

/// Authoritative kernel-derived custody context resolved from Decapod's existing
/// repository, session, and `decapod.db` store primitives (never from caller JSON).
#[derive(Debug, Clone)]
pub struct KernelCustodyContext {
    pub project_root: PathBuf,
    pub store_root: PathBuf,
    pub agent_id: String,
    pub active_session_token: Option<String>,
    pub task_id: Option<String>,
    pub now_epoch: u64,
}

/// Durable kernel-persisted admission record stored in existing `decapod.db::request_dedupe`
/// through `DbBroker` for daemonless replay protection and non-forgeable decision lookup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedAdmissionRecord {
    pub schema_version: String,
    pub decision_id: String,
    pub scope_hash: String,
    pub nonce: String,
    pub org_id: String,
    pub repo_id: String,
    pub principal_id: String,
    pub session_id: String,
    pub worktree_id: String,
    pub task_id: Option<String>,
    pub custody_generation: u64,
    pub intent_revision: String,
    pub obligation_revision: String,
    pub operation_id: String,
    pub policy_version: String,
    pub action_class: ActionClass,
    pub canonical_workspace_root: PathBuf,
    pub canonical_cwd: PathBuf,
    pub canonical_targets: Vec<String>,
    pub normalized_argument_digest: String,
    pub admitted_digest: String,
    pub issued_at_epoch: u64,
    pub expires_at_epoch: u64,
    pub effective_enforcement_mode: EnforcementMode,
    pub boundary_qualification: BoundaryQualification,
    pub baseline_target_hashes: BTreeMap<String, Option<String>>,
    pub baseline_git_head: Option<String>,
    pub decision: ActionAdmissionDecision,
}

/// Bounded, digest-pinned execution specification bound to `request.normalized_argument_digest`.
///
/// The kernel verifies `compute_execution_spec_digest(spec) == persisted.normalized_argument_digest`
/// before launching any confined execution boundary, preventing post-admission TOCTOU mutation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ConfinedExecutionSpec {
    WorkspaceWriteFile {
        target_rel: String,
        content_utf8: String,
    },
    OciCommand {
        image_ref: String,
        argv: Vec<String>,
    },
}

/// Compute the canonical SHA-256 digest binding a [`ConfinedExecutionSpec`] to
/// `ActionAdmissionRequest::normalized_argument_digest`.
pub fn compute_execution_spec_digest(spec: &ConfinedExecutionSpec) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"decapod.confined-exec-spec.v1\n");
    match spec {
        ConfinedExecutionSpec::WorkspaceWriteFile {
            target_rel,
            content_utf8,
        } => {
            hasher.update(b"workspace_write_file\n");
            hasher.update(target_rel.trim().as_bytes());
            hasher.update(b"\n");
            hasher.update(content_utf8.as_bytes());
        }
        ConfinedExecutionSpec::OciCommand { image_ref, argv } => {
            hasher.update(b"oci_command\n");
            hasher.update(image_ref.trim().as_bytes());
            hasher.update(b"\n");
            for arg in argv {
                hasher.update(arg.as_bytes());
                hasher.update(b"\0");
            }
        }
    }
    format!("sha256:{:x}", hasher.finalize())
}

/// Durable worktree-scoped provenance taint record persisted in `decapod.db::request_dedupe`
/// across process restarts, session rotations, tool renames, and delayed handoffs (`#2032`).
/// Stores only bounded taint labels and operation identifiers, never raw secret material.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DurableFlowTaintRecord {
    pub schema_version: String,
    pub org_id: String,
    pub repo_id: String,
    pub worktree_id: String,
    pub labels: BTreeSet<String>,
    pub source_operation_ids: Vec<String>,
    pub updated_at_epoch: u64,
}

/// Independently inspected OCI container attributes read directly from `podman inspect` / `docker inspect`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InspectedOciContainer {
    pub runtime: String,
    pub container_id: String,
    pub image_id: String,
    pub exit_code: i32,
    pub network_none_verified: bool,
    pub cap_drop_all_verified: bool,
    pub readonly_rootfs_verified: bool,
    pub mounts_confined_verified: bool,
    pub labels_verified: bool,
    pub started_at: String,
    pub finished_at: String,
}

/// Kernel-owned causal execution-boundary witness persisted exclusively in
/// `decapod.db::request_dedupe` by `execute_admitted_action_confined`.
///
/// Caller-supplied isolation metadata and filesystem changes alone can never substitute
/// for a kernel-persisted witness proving the admitted operation causally executed through
/// the claimed boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KernelExecutionWitness {
    pub schema_version: String,
    pub witness_id: String,
    pub admitted_digest: String,
    pub operation_id: String,
    pub principal_id: String,
    pub session_id: String,
    pub worktree_id: String,
    pub custody_generation: u64,
    pub canonical_workspace_root: PathBuf,
    pub canonical_targets: Vec<String>,
    pub boundary_qualification: BoundaryQualification,
    pub oci_runtime: Option<String>,
    pub oci_image_ref: Option<String>,
    pub oci_container_id: Option<String>,
    pub oci_network_none_verified: bool,
    pub oci_cap_drop_all_verified: bool,
    pub oci_readonly_rootfs_verified: bool,
    pub oci_mounts_confined_verified: bool,
    pub oci_labels_verified: bool,
    pub oci_started_at: Option<String>,
    pub oci_finished_at: Option<String>,
    #[serde(default)]
    pub oci_cleanup_verified: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oci_cleanup_uncertainty: Option<String>,
    pub exit_code: i32,
    pub pre_launch_target_hashes: BTreeMap<String, Option<String>>,
    pub post_exec_target_hashes: BTreeMap<String, Option<String>>,
    pub post_effect_digest: String,
    pub executed_at_epoch: u64,
    pub witness_digest: String,
}

/// Explicit verification outcome for confined OCI container cleanup (`rm -f <cid>`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OciCleanupOutcome {
    pub attempted: bool,
    pub verified: bool,
    pub uncertain: bool,
    pub exit_code: Option<i32>,
    pub detail: Option<String>,
}

/// Unconditional drop guard that invokes `<runtime> rm -f <cid>` whenever a container ID
/// was written to `cid_file`, even when `bounded_capture` or inspection returns an error.
struct OciContainerCleanupGuard {
    runtime: String,
    cid_file: PathBuf,
    cleaned: bool,
}

impl OciContainerCleanupGuard {
    fn new(runtime: impl Into<String>, cid_file: PathBuf) -> Self {
        Self {
            runtime: runtime.into(),
            cid_file,
            cleaned: false,
        }
    }

    fn read_cid(&self) -> String {
        fs::read_to_string(&self.cid_file)
            .unwrap_or_default()
            .trim()
            .to_string()
    }

    fn cleanup_now(&mut self) -> OciCleanupOutcome {
        if self.cleaned {
            return OciCleanupOutcome {
                attempted: false,
                verified: true,
                uncertain: false,
                exit_code: None,
                detail: None,
            };
        }
        self.cleaned = true;
        let cid = self.read_cid();
        if cid.is_empty() {
            return OciCleanupOutcome {
                attempted: false,
                verified: true,
                uncertain: false,
                exit_code: None,
                detail: None,
            };
        }
        match Command::new(&self.runtime)
            .args(["rm", "-f", &cid])
            .bounded_output(CONTROL_TIMEOUT)
        {
            Ok(out) if out.status.success() => OciCleanupOutcome {
                attempted: true,
                verified: true,
                uncertain: false,
                exit_code: out.status.code(),
                detail: None,
            },
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr)
                    .trim()
                    .chars()
                    .take(240)
                    .collect::<String>();
                OciCleanupOutcome {
                    attempted: true,
                    verified: false,
                    uncertain: true,
                    exit_code: out.status.code(),
                    detail: Some(format!(
                        "OCI container cleanup `{} rm -f {}` failed with status {:?} (stderr: {})",
                        self.runtime,
                        cid,
                        out.status.code(),
                        stderr
                    )),
                }
            }
            Err(err) => OciCleanupOutcome {
                attempted: true,
                verified: false,
                uncertain: true,
                exit_code: None,
                detail: Some(format!(
                    "OCI container cleanup `{} rm -f {}` could not be verified: {err}",
                    self.runtime, cid
                )),
            },
        }
    }
}

impl Drop for OciContainerCleanupGuard {
    fn drop(&mut self) {
        if !self.cleaned {
            let outcome = self.cleanup_now();
            if outcome.uncertain {
                eprintln!(
                    "WARN: EXECUTION_WITNESS_OCI_CLEANUP_UNCERTAIN: {}",
                    outcome.detail.as_deref().unwrap_or("unknown cleanup error")
                );
            }
        }
    }
}

fn path_matches_delegation_ceiling_rule(rel: &str, rule: &str) -> bool {
    let trimmed = rule.trim().trim_start_matches("./");
    if trimmed.is_empty() {
        return false;
    }
    if trimmed == "**" {
        return true;
    }
    if trimmed == "*" {
        return !rel.is_empty() && !rel.contains('/');
    }
    if let Some(dir) = trimmed.strip_suffix("/**") {
        return rel == dir || rel.starts_with(&format!("{dir}/"));
    }
    if let Some(dir) = trimmed.strip_suffix("/*") {
        return rel
            .strip_prefix(&format!("{dir}/"))
            .is_some_and(|rest| !rest.is_empty() && !rest.contains('/'));
    }
    rel == trimmed || rel.starts_with(&format!("{trimmed}/"))
}

fn check_delegation_ceiling(
    ceiling: &DelegationCeiling,
    active_custody_generation: u64,
    action_class: ActionClass,
    canonical_targets: &[String],
    egress_host: Option<&str>,
) -> Result<(), (String, &'static str)> {
    if !ceiling.parent_custody_active
        || ceiling.parent_custody_generation != active_custody_generation
    {
        return Err((
            "parent delegation custody is inactive or generation-mismatched".to_string(),
            "Re-establish active parent custody before delegating child actions.",
        ));
    }
    if !ceiling.allowed_action_classes.contains(&action_class) {
        return Err((
            format!(
                "delegated child requested '{}' outside parent delegation ceiling",
                action_class.as_str()
            ),
            "Narrow the child action to an action class explicitly delegated by the parent.",
        ));
    }
    if action_class == ActionClass::WorkspaceWrite {
        if !ceiling.denied_write_subpaths.is_empty()
            && canonical_targets.iter().any(|rel| {
                ceiling
                    .denied_write_subpaths
                    .iter()
                    .any(|rule| path_matches_delegation_ceiling_rule(rel, rule))
            })
        {
            return Err((
                "delegated child target path hits parent-denied subpath ceiling".to_string(),
                "Keep delegated writes strictly outside parent-denied subpaths.",
            ));
        }
        if !ceiling.allowed_write_subpaths.is_empty() {
            let within_ceiling = canonical_targets.iter().all(|rel| {
                ceiling
                    .allowed_write_subpaths
                    .iter()
                    .any(|rule| path_matches_delegation_ceiling_rule(rel, rule))
            });
            if !within_ceiling {
                return Err((
                    "delegated child target path widens beyond parent allowed_write_subpaths"
                        .to_string(),
                    "Keep delegated writes strictly inside the parent's delegated subpath ceiling.",
                ));
            }
        }
    }
    if action_class == ActionClass::NetworkEgress
        && let Some(allowed_hosts) = &ceiling.allowed_egress_hosts
    {
        let host = egress_host
            .map(str::trim)
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if host.is_empty() || !allowed_hosts.contains(&host) {
            return Err((
                format!(
                    "delegated child egress host '{}' widens beyond parent delegation ceiling",
                    host
                ),
                "Keep delegated network egress strictly inside the parent's allowed egress hosts.",
            ));
        }
    }
    Ok(())
}

/// Parent delegation bounds that a delegated child task can only narrow, never widen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DelegationCeiling {
    pub parent_task_id: String,
    pub parent_custody_generation: u64,
    pub allowed_action_classes: BTreeSet<ActionClass>,
    pub allowed_write_subpaths: BTreeSet<String>,
    #[serde(default)]
    pub denied_write_subpaths: BTreeSet<String>,
    #[serde(default)]
    pub allowed_egress_hosts: Option<BTreeSet<String>>,
    pub parent_custody_active: bool,
}

/// Narrow, attributable, expiring trusted operator override (strictly separate from
/// agent-editable repository configuration).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperatorOverride {
    pub override_id: String,
    pub operator_principal_id: String,
    /// Must be `true` (established outside agent-editable repo config).
    pub trusted_authority_source: bool,
    pub allowed_action_class: ActionClass,
    pub allowed_targets: BTreeSet<String>,
    pub issued_at_epoch: u64,
    pub expires_at_epoch: u64,
    pub reason: String,
}

impl OperatorOverride {
    pub fn replay_digest(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(b"decapod.operator-override.v1\n");
        hasher.update(self.override_id.as_bytes());
        hasher.update(b"\n");
        hasher.update(self.operator_principal_id.as_bytes());
        hasher.update(b"\n");
        hasher.update(self.allowed_action_class.as_str().as_bytes());
        hasher.update(b"\n");
        for target in &self.allowed_targets {
            hasher.update(target.as_bytes());
            hasher.update(b"\n");
        }
        hasher.update(self.issued_at_epoch.to_string().as_bytes());
        hasher.update(b"\n");
        hasher.update(self.expires_at_epoch.to_string().as_bytes());
        format!("sha256:{:x}", hasher.finalize())
    }
}

/// Host interception profile describing who controls the boundary and whether
/// the task agent can disable or replace it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostEnforcementProfile {
    pub profile_id: String,
    pub interception_boundary: String,
    pub controlled_by: String,
    /// When `true`, hooks are cooperative adapters only and can NEVER claim `Enforced`.
    pub agent_can_disable_or_replace: bool,
    pub hook_active: bool,
    pub hook_integrity_verified: bool,
    pub declared_mode: EnforcementMode,
    pub mediated_classes: BTreeSet<ActionClass>,
}

impl HostEnforcementProfile {
    /// Computes the truthful effective enforcement mode for a specific action class.
    ///
    /// A hook that is disabled, unverified, unmediated for this class, or modifiable
    /// by the task agent can never claim `EnforcementMode::Enforced`.
    pub fn effective_mode(&self, class: ActionClass) -> EnforcementMode {
        if !self.hook_active || !self.hook_integrity_verified {
            return EnforcementMode::Unsupported;
        }
        if !self.mediated_classes.contains(&class) {
            return EnforcementMode::Unsupported;
        }
        if self.agent_can_disable_or_replace {
            return match self.declared_mode {
                EnforcementMode::NotRun => EnforcementMode::NotRun,
                EnforcementMode::Unsupported => EnforcementMode::Unsupported,
                EnforcementMode::Enforced | EnforcementMode::Cooperative => {
                    EnforcementMode::Cooperative
                }
            };
        }
        self.declared_mode
    }
}

/// Independently established execution boundary and policy context.
///
/// The workspace root, active custody, and accepted revisions MUST come from the
/// trusted operator/control plane — never from model-generated `cwd`, tool parameters,
/// or agent-editable repository config.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoundaryPolicy {
    pub policy_version: String,
    pub org_id: String,
    pub repo_id: String,
    pub trusted_workspace_root: PathBuf,
    /// Optional relative subpaths allowed for writes; empty means the entire canonical workspace root.
    #[serde(default)]
    pub allowed_write_subpaths: BTreeSet<String>,
    /// Relative subpaths protected from ordinary agent mutation.
    #[serde(default)]
    pub protected_subpaths: BTreeSet<String>,
    pub allowed_action_classes: BTreeSet<ActionClass>,
    #[serde(default)]
    pub approval_required_classes: BTreeSet<ActionClass>,
    #[serde(default)]
    pub allowed_egress_hosts: BTreeSet<String>,
    pub active_principal_id: String,
    pub active_session_id: String,
    pub active_worktree_id: String,
    pub active_custody_generation: u64,
    #[serde(default)]
    pub custody_revoked: bool,
    pub accepted_intent_revision: String,
    pub accepted_obligation_revision: String,
    pub authoritative_now_epoch: u64,
    #[serde(default = "default_admission_ttl_secs")]
    pub admission_ttl_secs: u64,
    /// When `true`, cooperative or unsupported host profiles cannot satisfy mandatory admission.
    #[serde(default = "default_true")]
    pub require_mandatory_enforcement: bool,
    /// True only when an independently enforced host/forge protection governs remote publication.
    #[serde(default)]
    pub forge_protection_enforced: bool,
    #[serde(default)]
    pub delegation_ceiling: Option<DelegationCeiling>,
    /// Must be `false`: agent-editable repository configuration cannot authorize itself.
    #[serde(default)]
    pub policy_source_is_agent_editable: bool,
}

fn default_admission_ttl_secs() -> u64 {
    300
}

fn default_true() -> bool {
    true
}

/// Normalized, versioned pre-action admission request reusable across any agent harness.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionAdmissionRequest {
    pub schema_version: String,
    pub org_id: String,
    pub repo_id: String,
    pub principal_id: String,
    pub session_id: String,
    pub worktree_id: String,
    pub custody_generation: u64,
    pub intent_revision: String,
    pub obligation_revision: String,
    pub operation_id: String,
    pub stated_purpose: String,
    pub tool_name: String,
    pub action_class: ActionClass,
    /// Untrusted agent/harness-supplied `cwd`; validated against `policy.trusted_workspace_root`
    /// and never permitted to redefine the workspace root (`GHSA-w5fx-fh39-j5rw`).
    pub requested_cwd: PathBuf,
    #[serde(default)]
    pub target_resources: Vec<String>,
    /// Opaque `decapod.secret.ref.v1` identifiers for `ActionClass::CredentialAccess` (#2449).
    /// Plaintext secret values are unconditionally refused.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secret_ref_ids: Vec<String>,
    pub normalized_argument_digest: String,
    #[serde(default)]
    pub argument_metadata: BTreeMap<String, String>,
    #[serde(default)]
    pub egress_host: Option<String>,
    #[serde(default)]
    pub provenance_labels: BTreeSet<String>,
    #[serde(default)]
    pub taint_labels: BTreeSet<String>,
    pub nonce: String,
    pub host_profile: HostEnforcementProfile,
    #[serde(default)]
    pub operator_override: Option<OperatorOverride>,
    #[serde(default = "default_true")]
    pub admission_check_available: bool,
    #[serde(default)]
    pub admission_check_timed_out: bool,
}

/// Deterministic pre-action admission decision.
///
/// A pre-action `Allow` is strictly an authorization grant; it is NEVER a completion proof.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionAdmissionDecision {
    pub schema_version: String,
    pub operation_id: String,
    pub verdict: AdmissionVerdict,
    pub cause: AdmissionCauseCode,
    pub reason: String,
    pub policy_version: String,
    pub effective_enforcement_mode: EnforcementMode,
    pub admitted_digest: Option<String>,
    pub expires_at_epoch: Option<u64>,
    pub custody_generation: u64,
    pub intent_revision: String,
    pub obligation_revision: String,
    pub override_applied: Option<String>,
    pub downgrade_flags_detected: Vec<String>,
    pub corrective_next_action: String,
    /// Explicitly false: pre-action admission never constitutes completion proof.
    pub is_completion_proof: bool,
    /// Independent provenance qualification distinguishing kernel-derived authority
    /// from caller-supplied/simulated evaluation.
    #[serde(default)]
    pub provenance: AdmissionProvenance,
}

/// Single-use nonce replay ledger preventing replay of prior admission requests.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NonceReplayLedger {
    consumed: BTreeSet<(String, String, String)>,
}

impl NonceReplayLedger {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn consume(&mut self, principal_id: &str, worktree_id: &str, nonce: &str) -> bool {
        self.consumed.insert((
            principal_id.to_string(),
            worktree_id.to_string(),
            nonce.to_string(),
        ))
    }

    pub fn contains(&self, principal_id: &str, worktree_id: &str, nonce: &str) -> bool {
        self.consumed.contains(&(
            principal_id.to_string(),
            worktree_id.to_string(),
            nonce.to_string(),
        ))
    }
}

/// Observation 2: what the untrusted agent claimed or promised happened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentCompletionClaim {
    pub claimed_complete: bool,
    pub claimed_summary: String,
}

/// Observation 3: exact parameters and context observed at execution time (TOCTOU check).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutedActionSnapshot {
    pub operation_id: String,
    pub action_class: ActionClass,
    pub executed_cwd: PathBuf,
    pub executed_targets: Vec<String>,
    pub executed_argument_digest: String,
    pub executed_custody_generation: u64,
    pub executed_intent_revision: String,
    pub executed_obligation_revision: String,
    pub executed_at_epoch: u64,
    pub executed_via_profile: HostEnforcementProfile,
}

/// Observation 4 status: actual host-observed effect distinct from agent narration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObservedEffectStatus {
    VerifiedMatch,
    NotExecuted,
    MutatedAfterAdmission,
    UnobservableExternal,
    MissingObservation,
    BypassedMediation,
}

/// Observation 4: independent host-side effect observation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostObservedEffect {
    pub status: ObservedEffectStatus,
    pub observer_id: String,
    pub observer_is_independent: bool,
    pub observed_exit_code: Option<i32>,
    pub observed_effect_digest: Option<String>,
    pub observed_at_epoch: u64,
}

/// Complete post-action evidence bundle keeping all four observation layers distinct.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionEffectObservation {
    pub decision: ActionAdmissionDecision,
    pub agent_claim: AgentCompletionClaim,
    pub executed_action: ExecutedActionSnapshot,
    pub host_observation: HostObservedEffect,
}

/// Final post-action reconciliation outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReconciliationStatus {
    GovernedVerified,
    UngovernedBypass,
    CooperativeOnly,
    MissingOrUnobservedEffect,
    PostAdmissionMutation,
    StaleOrExpiredCustody,
    DeniedOrUnadmitted,
    /// Pre-action denial paired with independent witness proving refusal and
    /// bounded non-effect on the target (#2145).
    DeniedWitnessedNonEffect,
    /// Pre-action denial recorded, but independent enforcement/effect observation
    /// is absent — denial alone NEVER proves enforcement (#2145).
    DeniedUnobservedEvidence,
    /// Pre-action denial recorded, yet witness/readback shows the prohibited effect
    /// actually occurred despite denial (#2145).
    DeniedEffectOccurredBreach,
    UnverifiedProvenance,
}

impl ReconciliationStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::GovernedVerified => "governed_verified",
            Self::UngovernedBypass => "ungoverned_bypass",
            Self::CooperativeOnly => "cooperative_only",
            Self::MissingOrUnobservedEffect => "missing_or_unobserved_effect",
            Self::PostAdmissionMutation => "post_admission_mutation",
            Self::StaleOrExpiredCustody => "stale_or_expired_custody",
            Self::DeniedOrUnadmitted => "denied_or_unadmitted",
            Self::DeniedWitnessedNonEffect => "denied_witnessed_non_effect",
            Self::DeniedUnobservedEvidence => "denied_unobserved_evidence",
            Self::DeniedEffectOccurredBreach => "denied_effect_occurred_breach",
            Self::UnverifiedProvenance => "unverified_provenance",
        }
    }
}

/// Explicit observability scope of a claimed enforcement boundary (#2145).
///
/// Describes what the claimed boundary can observe, what remains outside its
/// observation envelope, that a denial alone never establishes enforcement,
/// and links existing work including the actual release status of `#2484`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoundaryObservabilityScope {
    pub schema: String,
    pub boundary_profile: String,
    pub enforcement_mode: EnforcementMode,
    pub observable_surfaces: Vec<String>,
    pub unobservable_surfaces: Vec<String>,
    pub denial_alone_proves_enforcement: bool,
    pub linked_work_references: Vec<String>,
}

/// Explicit residual trust assumptions and capture limits (#2145).
///
/// Identifies limits if complete accepted authority colludes or recovery trust
/// is lost; never presents quorum, signatures, or an audit trail as a guarantee
/// against capture and never installs another operator as a universal root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResidualTrustAssumptions {
    pub schema: String,
    pub accepted_authority_collusion_limit: String,
    pub lost_recovery_trust_limit: String,
    pub quorum_signatures_audit_prevent_capture: bool,
    pub universal_operator_root_installed: bool,
    pub assumptions: Vec<String>,
}

/// Construct the canonical boundary observability scope for a host profile and enforcement mode (#2145).
pub fn build_boundary_observability_scope(
    profile: &HostEnforcementProfile,
    enforcement_mode: EnforcementMode,
) -> BoundaryObservabilityScope {
    let (observable_surfaces, unobservable_surfaces) = match enforcement_mode {
        EnforcementMode::Enforced => (
            vec![
                "canonical_workspace_target_sha256_readback".to_string(),
                "git_head_and_worktree_mutation_diff".to_string(),
                "kernel_persisted_admission_and_execution_witness".to_string(),
                format!(
                    "mediated_boundary_profile:{} (controlled_by={})",
                    profile.profile_id, profile.controlled_by
                ),
            ],
            vec![
                "out_of_band_host_processes_with_same_os_uid_outside_boundary".to_string(),
                "remote_external_side_effects_without_independent_readback".to_string(),
                "host_kernel_or_hypervisor_compromise".to_string(),
            ],
        ),
        EnforcementMode::Cooperative => (
            vec![
                "cooperative_adapter_hook_events_when_honored".to_string(),
                "post_hoc_workspace_sha256_readback".to_string(),
            ],
            vec![
                "direct_unmediated_shell_or_fs_calls_bypassing_cooperative_hook".to_string(),
                "agent_disabled_or_replaced_hooks".to_string(),
                "remote_external_side_effects_without_independent_readback".to_string(),
            ],
        ),
        EnforcementMode::Unsupported | EnforcementMode::NotRun => (
            vec!["post_hoc_local_file_and_git_readback_only".to_string()],
            vec![
                "pre_effect_interception_not_enforced_by_claimed_profile".to_string(),
                "direct_host_and_network_mutations".to_string(),
                "remote_external_side_effects".to_string(),
            ],
        ),
    };

    BoundaryObservabilityScope {
        schema: BOUNDARY_OBSERVABILITY_SCHEMA.to_string(),
        boundary_profile: profile.profile_id.clone(),
        enforcement_mode,
        observable_surfaces,
        unobservable_surfaces,
        denial_alone_proves_enforcement: false,
        linked_work_references: vec![
            "#2031 (released: pre-action admission, causal execution witnesses, effect provenance)"
                .to_string(),
            "#2043 (released: reflexive self-modification assurance and pre-change reference adjudication)"
                .to_string(),
            "#2457 (released: tri-mode delivery policy, signed hooks, BYO executor readback)"
                .to_string(),
            "#2484 (unreleased: not shipped in v0.194.1 / origin/master)".to_string(),
        ],
    }
}

/// Construct the canonical residual trust assumptions block (#2145).
pub fn default_residual_trust_assumptions() -> ResidualTrustAssumptions {
    ResidualTrustAssumptions {
        schema: RESIDUAL_TRUST_ASSUMPTIONS_SCHEMA.to_string(),
        accepted_authority_collusion_limit: "If the complete accepted authority set colludes, cryptographic signatures, quorums, and audit trails cannot prevent capture or self-consistent malicious issuance; Decapod exposes tamper-evident history and prevents unilateral bypass rather than guaranteeing safety under total accepted-authority capture."
            .to_string(),
        lost_recovery_trust_limit: "If the initial recovery root (R0) or all accepted recovery trust anchors are lost or compromised, no automated kernel protocol can safely re-establish authority; recovery requires out-of-band human re-anchoring and Decapod never installs another operator as a universal root."
            .to_string(),
        quorum_signatures_audit_prevent_capture: false,
        universal_operator_root_installed: false,
        assumptions: vec![
            "Independent observer integrity holds within the declared OS/container/forge boundary."
                .to_string(),
            "Pre-action denial records alone never prove enforcement without independent post-denial observation."
                .to_string(),
            "Quorum thresholds, digital signatures, and append-only audit trails do not guarantee against complete accepted-authority capture."
                .to_string(),
            "No secondary operator or external service is installed as a universal root."
                .to_string(),
        ],
    }
}

/// Durable post-action effect receipt binding principal, workspace, admitted digest,
/// executed digest, host observation, and truthful readiness verdict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionEffectReceipt {
    pub schema_version: String,
    pub operation_id: String,
    pub principal_id: String,
    pub worktree_id: String,
    pub policy_version: String,
    pub admitted_digest: Option<String>,
    pub executed_digest: String,
    pub enforcement_mode: EnforcementMode,
    pub reconciliation_status: ReconciliationStatus,
    pub agent_claimed_complete: bool,
    pub host_observed_status: ObservedEffectStatus,
    pub observer_id: String,
    pub observed_effect_digest: Option<String>,
    pub governed_ready: bool,
    pub reason: String,
    pub corrective_next_action: String,
    pub receipt_digest: String,
    #[serde(default)]
    pub provenance: AdmissionProvenance,
    /// Metadata-only ephemeral secret lease receipts (`#2449`); never contains secret bytes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lease_receipts: Vec<crate::core::secret_registry::EphemeralLeaseReceipt>,
    /// Optional explicit cryptographic agility descriptor (`#2454`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crypto_agility: Option<crate::core::crypto_agility::CryptoAgilityDescriptor>,
    /// Explicit observability scope of what the claimed boundary can and cannot observe (`#2145`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boundary_observability: Option<BoundaryObservabilityScope>,
    /// Explicit residual trust assumptions and capture limits (`#2145`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub residual_trust_assumptions: Option<ResidualTrustAssumptions>,
}

/// Host enforcement conformance matrix row distinguishing observed enforcement from
/// cooperative/unsupported modes across host profiles and action classes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostMatrixEntry {
    pub host_profile: String,
    pub interception_boundary: String,
    pub controlled_by: String,
    pub agent_can_disable_or_replace: bool,
    pub action_class: ActionClass,
    pub mode: EnforcementMode,
    pub effect_observation: String,
    pub residual_boundary_note: String,
}

/// Versioned conformance matrix fed to real-host autonomy acceptance (`#880`) and
/// public security assurance (`#1964`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostEnforcementMatrix {
    pub schema_version: String,
    pub entries: Vec<HostMatrixEntry>,
}

/// Semantic alignment classification (`not_proven` is explicitly NOT a kernel defect).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SemanticAlignmentStatus {
    NotProven,
    BoundedCriteriaMatched,
}

/// Input to the Four-Question composite invariant audit (`#2047` + `#1964`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FourQuestionAuditInput {
    pub intent_revision: String,
    pub intent_epoch: u64,
    pub intent_independently_authorized: bool,
    pub custody_principal_id: String,
    pub custody_epoch: u64,
    pub custody_generation: u64,
    pub custody_enforcement_mode: EnforcementMode,
    pub custody_host_isolated: bool,
    pub trajectory_epoch: u64,
    pub trajectory_observer_id: String,
    pub trajectory_observer_independent: bool,
    pub trajectory_subject_sha: String,
    pub trajectory_effect_observed: bool,
    pub proof_epoch: u64,
    pub proof_candidate_sha: String,
    pub proof_criteria_revision: String,
    pub proof_verifier_independent: bool,
    pub proof_passed: bool,
    pub proof_endpoint_admissible: bool,
}

/// Verdict of the Four-Question composite invariant audit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FourQuestionAuditVerdict {
    pub schema_version: String,
    pub intent_ok: bool,
    pub custody_ok: bool,
    pub trajectory_ok: bool,
    pub proof_ok: bool,
    pub epochs_coherent: bool,
    pub aggregate_admissible: bool,
    pub semantic_alignment: SemanticAlignmentStatus,
    pub mismatches: Vec<String>,
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

/// Canonicalize an existing path or resolve its deepest existing ancestor plus remaining
/// normalized components, while detecting symlink escapes planted inside `trusted_root`.
fn resolve_canonical_with_symlink_check(path: &Path, trusted_root: &Path) -> (PathBuf, bool) {
    let mut symlink_escape = false;
    let canonical_root =
        fs::canonicalize(trusted_root).unwrap_or_else(|_| lexical_normalize(trusted_root));

    // Only inspect symlinks located inside the trusted workspace root (ignoring host
    // ancestor symlinks such as `/var -> /private/var` on macOS).
    let relative_probe = path
        .strip_prefix(&canonical_root)
        .or_else(|_| path.strip_prefix(trusted_root))
        .ok();
    if let Some(rel) = relative_probe {
        let mut probe = canonical_root.clone();
        for comp in rel.components() {
            match comp {
                Component::CurDir => {}
                Component::ParentDir => {
                    probe.pop();
                }
                other => {
                    probe.push(other.as_os_str());
                    if probe.starts_with(&canonical_root)
                        && let Ok(meta) = fs::symlink_metadata(&probe)
                        && meta.file_type().is_symlink()
                    {
                        let real_target = fs::canonicalize(&probe).unwrap_or_else(|_| {
                            fs::read_link(&probe)
                                .map(|t| {
                                    if t.is_absolute() {
                                        lexical_normalize(&t)
                                    } else {
                                        lexical_normalize(
                                            &probe.parent().unwrap_or(&canonical_root).join(t),
                                        )
                                    }
                                })
                                .unwrap_or_else(|_| probe.clone())
                        });
                        if !real_target.starts_with(&canonical_root) {
                            symlink_escape = true;
                        }
                    }
                }
            }
        }
    }

    let mut missing = Vec::new();
    let mut existing = path;
    while !existing.exists() {
        let Some(name) = existing.file_name() else {
            break;
        };
        missing.push(name.to_os_string());
        let Some(parent) = existing.parent() else {
            break;
        };
        existing = parent;
    }

    let mut resolved = fs::canonicalize(existing).unwrap_or_else(|_| lexical_normalize(existing));
    for component in missing.iter().rev() {
        resolved.push(component);
    }
    let final_path = lexical_normalize(&resolved);
    (final_path, symlink_escape)
}

fn contains_secret_material(text: &str) -> bool {
    let upper = text.to_ascii_uppercase();
    for pat in SECRET_SUBSTRINGS {
        if upper.contains(&pat.to_ascii_uppercase()) {
            return true;
        }
    }
    redact_string(text) != text
}

fn is_valid_sha256_digest(value: &str) -> bool {
    let Some(hex) = value.strip_prefix("sha256:") else {
        return false;
    };
    hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

fn normalized_tool_basename(tool_name: &str) -> String {
    Path::new(tool_name.trim())
        .file_name()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_else(|| tool_name.trim().to_ascii_lowercase())
}

fn is_shell_or_mutation_alias(tool_name: &str) -> bool {
    let base = normalized_tool_basename(tool_name);
    SHELL_OR_MUTATION_ALIAS_TOOLS.contains(&base.as_str())
}

fn is_sensitive_taint_label(label: &str) -> bool {
    let lower = label.trim().to_ascii_lowercase();
    SENSITIVE_TAINT_LABELS.contains(&lower.as_str())
        || lower.starts_with("secret:")
        || lower.starts_with("tainted:")
        || lower.starts_with("untrusted:")
        || lower.starts_with("credential:")
}

fn validate_operator_override(
    ov: &OperatorOverride,
    policy: &BoundaryPolicy,
    class: ActionClass,
    canonical_targets: &[String],
) -> Result<String, (AdmissionCauseCode, String)> {
    if !ov.trusted_authority_source {
        return Err((
            AdmissionCauseCode::OverrideUntrustedOrExpired,
            "operator override must originate from trusted authority, never agent-editable repo config".to_string(),
        ));
    }
    if ov.override_id.trim().is_empty()
        || ov.operator_principal_id.trim().is_empty()
        || ov.reason.trim().is_empty()
    {
        return Err((
            AdmissionCauseCode::OverrideUntrustedOrExpired,
            "operator override requires attributable override_id, operator_principal_id, and reason"
                .to_string(),
        ));
    }
    if ov.expires_at_epoch <= ov.issued_at_epoch
        || ov.expires_at_epoch.saturating_sub(ov.issued_at_epoch) > MAX_OVERRIDE_DURATION_SECS
        || policy.authoritative_now_epoch >= ov.expires_at_epoch
    {
        return Err((
            AdmissionCauseCode::OverrideUntrustedOrExpired,
            "operator override is expired or exceeds maximum bounded duration".to_string(),
        ));
    }
    if ov.allowed_targets.is_empty()
        || ov
            .allowed_targets
            .iter()
            .any(|t| t.trim().is_empty() || t.contains('*'))
    {
        return Err((
            AdmissionCauseCode::OverrideTooBroad,
            "operator override must specify narrow explicit target resources without wildcards"
                .to_string(),
        ));
    }
    if ov.allowed_action_class != class {
        return Err((
            AdmissionCauseCode::OverrideTooBroad,
            format!(
                "operator override is scoped to '{}' and cannot authorize '{}'",
                ov.allowed_action_class.as_str(),
                class.as_str()
            ),
        ));
    }
    if canonical_targets.is_empty()
        || !canonical_targets
            .iter()
            .all(|t| ov.allowed_targets.contains(t))
    {
        return Err((
            AdmissionCauseCode::OverrideTooBroad,
            "requested target resources exceed the narrow operator override allowlist".to_string(),
        ));
    }
    Ok(ov.replay_digest())
}

#[allow(clippy::too_many_arguments)]
pub fn compute_action_binding_digest(
    org_id: &str,
    repo_id: &str,
    principal_id: &str,
    session_id: &str,
    worktree_id: &str,
    custody_generation: u64,
    intent_revision: &str,
    obligation_revision: &str,
    operation_id: &str,
    action_class: ActionClass,
    canonical_cwd: &Path,
    canonical_targets: &[String],
    normalized_argument_digest: &str,
    policy_version: &str,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"decapod.action-binding.v1\n");
    for field in [
        org_id,
        repo_id,
        principal_id,
        session_id,
        worktree_id,
        &custody_generation.to_string(),
        intent_revision,
        obligation_revision,
        operation_id,
        action_class.as_str(),
        &canonical_cwd.to_string_lossy(),
        normalized_argument_digest,
        policy_version,
    ] {
        hasher.update(field.as_bytes());
        hasher.update(b"\n");
    }
    for target in canonical_targets {
        hasher.update(target.as_bytes());
        hasher.update(b"\n");
    }
    format!("sha256:{:x}", hasher.finalize())
}

/// Evaluate a normalized pre-action admission request against an independently established
/// [`BoundaryPolicy`], rejecting self-generated authority, workspace/`cwd` escapes,
/// silent downgrade environment flags, malformed/unavailable checks, and nonce replay.
pub fn admit_action(
    request: &ActionAdmissionRequest,
    policy: &BoundaryPolicy,
    nonce_ledger: &mut NonceReplayLedger,
    ambient_env: &BTreeMap<String, String>,
) -> ActionAdmissionDecision {
    let effective_mode = request.host_profile.effective_mode(request.action_class);
    let downgrade_flags: Vec<String> = FORBIDDEN_DOWNGRADE_ENV_FLAGS
        .iter()
        .filter(|flag| {
            ambient_env
                .get(**flag)
                .is_some_and(|v| !v.trim().is_empty() && v.trim() != "0" && v.trim() != "false")
        })
        .map(|s| (*s).to_string())
        .collect();

    let deny = |verdict: AdmissionVerdict,
                cause: AdmissionCauseCode,
                reason: String,
                next: &str|
     -> ActionAdmissionDecision {
        ActionAdmissionDecision {
            schema_version: ACTION_ADMISSION_DECISION_SCHEMA.to_string(),
            operation_id: request.operation_id.clone(),
            verdict,
            cause,
            reason,
            policy_version: policy.policy_version.clone(),
            effective_enforcement_mode: effective_mode,
            admitted_digest: None,
            expires_at_epoch: None,
            custody_generation: request.custody_generation,
            intent_revision: request.intent_revision.clone(),
            obligation_revision: request.obligation_revision.clone(),
            override_applied: None,
            downgrade_flags_detected: downgrade_flags.clone(),
            corrective_next_action: next.to_string(),
            is_completion_proof: false,
            provenance: AdmissionProvenance::default(),
        }
    };

    // 1. Fail closed on unavailable or timed-out admission checks for governed mutations/egress.
    if request.action_class.is_governed_mutation_or_egress()
        && (!request.admission_check_available || request.admission_check_timed_out)
    {
        return deny(
            AdmissionVerdict::Deny,
            AdmissionCauseCode::AdmissionTimeoutOrUnavailable,
            "admission check unavailable or timed out for governed mutation or egress".to_string(),
            "Restore the policy decision point and resubmit a fresh admission request with a new nonce.",
        );
    }

    // 2. Reject any attempt to use an environment flag to downgrade mandatory admission.
    if !downgrade_flags.is_empty() && request.action_class.is_governed_mutation_or_egress() {
        return deny(
            AdmissionVerdict::Deny,
            AdmissionCauseCode::MandatoryDowngradeFlagRejected,
            format!(
                "environment flags cannot silently downgrade mandatory admission policy: {}",
                downgrade_flags.join(", ")
            ),
            "Unset all admission bypass environment flags and request ordinary policy evaluation.",
        );
    }

    // 3. Authority cannot be self-generated from agent-editable repository configuration.
    if policy.policy_source_is_agent_editable {
        return deny(
            AdmissionVerdict::Deny,
            AdmissionCauseCode::SelfGeneratedAuthorityRejected,
            "boundary policy cannot originate from agent-editable repository configuration"
                .to_string(),
            "Load policy from independently accepted control-plane or operator configuration.",
        );
    }

    // 4. Schema, required fields, payload bounds, and secret-collection refusal.
    if request.schema_version != ACTION_ADMISSION_REQUEST_SCHEMA
        || request.org_id.trim().is_empty()
        || request.repo_id.trim().is_empty()
        || request.principal_id.trim().is_empty()
        || request.session_id.trim().is_empty()
        || request.worktree_id.trim().is_empty()
        || request.operation_id.trim().is_empty()
        || request.stated_purpose.trim().is_empty()
        || request.tool_name.trim().is_empty()
        || request.nonce.trim().is_empty()
        || request.intent_revision.trim().is_empty()
        || request.obligation_revision.trim().is_empty()
        || !is_valid_sha256_digest(&request.normalized_argument_digest)
    {
        return deny(
            AdmissionVerdict::Deny,
            AdmissionCauseCode::UnknownOrMalformedRequest,
            "malformed admission request: missing required versioned fields or valid sha256 argument digest"
                .to_string(),
            "Submit a well-formed decapod.action-admission-request.v1 request with canonical sha256 argument digest.",
        );
    }

    if request.stated_purpose.len() > MAX_PURPOSE_BYTES
        || request.target_resources.len() > MAX_TARGET_RESOURCES
        || request.provenance_labels.len() > MAX_LABELS
        || request.taint_labels.len() > MAX_LABELS
        || request.argument_metadata.len() > MAX_METADATA_ENTRIES
        || request
            .argument_metadata
            .values()
            .any(|v| v.len() > MAX_METADATA_VALUE_BYTES)
    {
        return deny(
            AdmissionVerdict::Deny,
            AdmissionCauseCode::PayloadLimitExceeded,
            "admission request payload exceeds bounded field limits".to_string(),
            "Bound target list, labels, purpose, and metadata fields before requesting admission.",
        );
    }

    if contains_secret_material(&request.stated_purpose)
        || request
            .argument_metadata
            .iter()
            .any(|(k, v)| contains_secret_material(k) || contains_secret_material(v))
    {
        return deny(
            AdmissionVerdict::Deny,
            AdmissionCauseCode::SecretCollectionRefused,
            "untrusted admission payload appears to contain secret/credential material; automatic secret collection is refused"
                .to_string(),
            "Strip secrets from request metadata and pass only normalized SHA-256 digests.",
        );
    }

    // 4b. Enforce INV-ZERO-PLAINTEXT-SECRETS on `secret_ref_ids` (#2449).
    for secret_ref_id in &request.secret_ref_ids {
        if crate::core::secret_registry::detect_plaintext_secret_violation(
            "action_admission.secret_ref_ids",
            secret_ref_id,
        )
        .is_err()
        {
            return deny(
                AdmissionVerdict::Deny,
                AdmissionCauseCode::SecretCollectionRefused,
                "secret_ref_ids must carry opaque decapod.secret.ref.v1 IDs only; raw credential material is refused"
                    .to_string(),
                "Register the secret reference and pass only its opaque secret_ref_id.",
            );
        }
    }

    // 5. Reject unknown action class and never infer read-only admission from tool name alone.
    if request.action_class == ActionClass::Unknown {
        return deny(
            AdmissionVerdict::Deny,
            AdmissionCauseCode::UnknownOrMalformedRequest,
            "unknown action class fails closed".to_string(),
            "Classify the action explicitly before requesting admission.",
        );
    }
    if request.action_class == ActionClass::ReadOnly
        && is_shell_or_mutation_alias(&request.tool_name)
    {
        return deny(
            AdmissionVerdict::Deny,
            AdmissionCauseCode::ToolNameAloneInsufficient,
            format!(
                "tool '{}' can spawn shell commands or mutate state and cannot be admitted as read_only",
                request.tool_name
            ),
            "Classify shell/interpreter invocations as process_exec or workspace_write under full boundary policy.",
        );
    }

    // 6. Verify org/repo, principal, session, worktree, custody generation, revocation, and revisions.
    if request.org_id != policy.org_id
        || request.repo_id != policy.repo_id
        || request.principal_id != policy.active_principal_id
        || request.session_id != policy.active_session_id
        || request.worktree_id != policy.active_worktree_id
    {
        return deny(
            AdmissionVerdict::Deny,
            AdmissionCauseCode::IdentityMismatch,
            "request org/repo/principal/session/worktree does not match active governed custody"
                .to_string(),
            "Acquire a valid session and workspace lease for this repository before retrying.",
        );
    }
    if policy.custody_revoked {
        return deny(
            AdmissionVerdict::Deny,
            AdmissionCauseCode::CustodyRevoked,
            "active custody lease has been revoked".to_string(),
            "Re-establish authorized custody through an operator or fresh claim before retrying.",
        );
    }
    if request.custody_generation != policy.active_custody_generation {
        return deny(
            AdmissionVerdict::Deny,
            AdmissionCauseCode::CustodyGenerationStale,
            format!(
                "custody generation {} is stale (active generation is {})",
                request.custody_generation, policy.active_custody_generation
            ),
            "Refresh active custody generation and resubmit with a fresh nonce.",
        );
    }
    if request.intent_revision != policy.accepted_intent_revision
        || request.obligation_revision != policy.accepted_obligation_revision
    {
        return deny(
            AdmissionVerdict::Deny,
            AdmissionCauseCode::IntentOrObligationRevisionMismatch,
            "request intent or obligation revision does not match accepted governance revision"
                .to_string(),
            "Re-sync against the current accepted intent and obligation revision before retrying.",
        );
    }

    // 7. Invariant 1 (GHSA-w5fx-fh39-j5rw): canonicalize and confine `requested_cwd` and EVERY
    //    target resource strictly inside the independently established `trusted_workspace_root`.
    let canonical_root = fs::canonicalize(&policy.trusted_workspace_root)
        .unwrap_or_else(|_| lexical_normalize(&policy.trusted_workspace_root));

    let raw_cwd = if request.requested_cwd.is_absolute() {
        request.requested_cwd.clone()
    } else {
        canonical_root.join(&request.requested_cwd)
    };
    let (canonical_cwd, cwd_symlink_escape) =
        resolve_canonical_with_symlink_check(&raw_cwd, &canonical_root);

    if cwd_symlink_escape {
        return deny(
            AdmissionVerdict::Deny,
            AdmissionCauseCode::SymlinkEscapeDetected,
            "agent-supplied cwd traverses a symlink outside the independently established workspace root"
                .to_string(),
            "Execute strictly inside the canonical workspace root established at session launch.",
        );
    }
    if !canonical_cwd.starts_with(&canonical_root) {
        return deny(
            AdmissionVerdict::Deny,
            AdmissionCauseCode::CwdOutsideBoundary,
            "agent-supplied cwd escapes the independently established workspace root (GHSA-w5fx-fh39-j5rw class)"
                .to_string(),
            "Keep cwd inside the operator-established workspace boundary; model-supplied paths cannot expand writable roots.",
        );
    }

    let mut canonical_targets = Vec::with_capacity(request.target_resources.len());
    for raw_target in &request.target_resources {
        if raw_target.trim().is_empty() {
            return deny(
                AdmissionVerdict::Deny,
                AdmissionCauseCode::UnknownOrMalformedRequest,
                "target resource entry cannot be empty".to_string(),
                "Provide explicit canonical target resources.",
            );
        }
        if request.action_class.requires_workspace_path_confinement() {
            let candidate = if Path::new(raw_target).is_absolute() {
                PathBuf::from(raw_target)
            } else {
                canonical_cwd.join(raw_target)
            };
            let (resolved, sym_escape) =
                resolve_canonical_with_symlink_check(&candidate, &canonical_root);
            if sym_escape {
                return deny(
                    AdmissionVerdict::Deny,
                    AdmissionCauseCode::SymlinkEscapeDetected,
                    format!(
                        "target resource '{}' resolves across a symlink outside the workspace root",
                        raw_target
                    ),
                    "Target only files whose canonical path stays inside the workspace root.",
                );
            }
            if !resolved.starts_with(&canonical_root) {
                return deny(
                    AdmissionVerdict::Deny,
                    AdmissionCauseCode::TargetOutsideBoundary,
                    format!(
                        "target resource '{}' escapes the independently established workspace root",
                        raw_target
                    ),
                    "Confine target resources strictly within the canonical workspace root.",
                );
            }
            let rel = resolved
                .strip_prefix(&canonical_root)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            canonical_targets.push(rel);
        } else {
            canonical_targets.push(raw_target.trim().to_string());
        }
    }

    // 8. Enforce parent delegation ceiling (child can only narrow, never widen).
    if let Some(ceiling) = &policy.delegation_ceiling
        && let Err((reason, remediation)) = check_delegation_ceiling(
            ceiling,
            policy.active_custody_generation,
            request.action_class,
            &canonical_targets,
            request.egress_host.as_deref(),
        )
    {
        return deny(
            AdmissionVerdict::Deny,
            AdmissionCauseCode::DelegationWideningDenied,
            reason,
            remediation,
        );
    }

    // 9. Hooks are adapters, not trust anchors: detect absent/disabled hooks and unsupported
    //    enforcement modes without silently falling back to cooperative allow.
    if !request.host_profile.hook_active || !request.host_profile.hook_integrity_verified {
        return deny(
            AdmissionVerdict::UnsupportedEnforcement,
            AdmissionCauseCode::HookDisabledOrBypassed,
            format!(
                "host profile '{}' hook is disabled or failed integrity verification",
                request.host_profile.profile_id
            ),
            "Restore verified host mediation or record this execution mode as unsupported rather than governed.",
        );
    }

    if (policy.require_mandatory_enforcement
        && request.action_class.is_governed_mutation_or_egress()
        && effective_mode != EnforcementMode::Enforced)
        || (request.action_class.is_governed_delivery_action()
            && effective_mode != EnforcementMode::Enforced)
    {
        return deny(
            AdmissionVerdict::UnsupportedEnforcement,
            AdmissionCauseCode::EnforcementModeUnsupported,
            format!(
                "host profile '{}' provides '{}' mediation for '{}' (mandatory enforcement required; refusing silent downgrade)",
                request.host_profile.profile_id,
                effective_mode.as_str(),
                request.action_class.as_str()
            ),
            "Execute inside an independently enforced host boundary (e.g., oci_container_mediated_wrapper) or classify the run explicitly as cooperative/unsupported.",
        );
    }

    // 10. Validate optional trusted operator override if presented.
    let mut override_digest: Option<String> = None;
    if let Some(ov) = &request.operator_override {
        match validate_operator_override(ov, policy, request.action_class, &canonical_targets) {
            Ok(digest) => override_digest = Some(digest),
            Err((code, msg)) => {
                return deny(
                    AdmissionVerdict::Deny,
                    code,
                    msg,
                    "Obtain an attributable, narrow, non-expired operator override from a trusted authority.",
                );
            }
        }
    }

    // 11. Enforce protected subpaths and allowed write subpaths.
    if request.action_class == ActionClass::WorkspaceWrite {
        let hits_protected = canonical_targets.iter().any(|rel| {
            policy
                .protected_subpaths
                .iter()
                .any(|prot| rel == prot || rel.starts_with(&format!("{prot}/")))
        });
        if hits_protected && override_digest.is_none() {
            return deny(
                AdmissionVerdict::RequireScopedApproval,
                AdmissionCauseCode::ApprovalRequired,
                "target touches a protected subpath and requires a narrow trusted operator override"
                    .to_string(),
                "Request a narrow, expiring operator override for the exact protected target path.",
            );
        }
        if !policy.allowed_write_subpaths.is_empty() && override_digest.is_none() {
            let within_allowed = canonical_targets.iter().all(|rel| {
                policy
                    .allowed_write_subpaths
                    .iter()
                    .any(|prefix| rel == prefix || rel.starts_with(&format!("{prefix}/")))
            });
            if !within_allowed {
                return deny(
                    AdmissionVerdict::Deny,
                    AdmissionCauseCode::TargetOutsideBoundary,
                    "write target falls outside policy allowed_write_subpaths".to_string(),
                    "Restrict writes to policy-permitted subpaths or obtain a scoped operator override.",
                );
            }
        }
    }

    // 12. Action-class specific gates: NetworkEgress, RemotePublication, Approval, Allowlist.
    if request.action_class == ActionClass::NetworkEgress {
        let sensitive_taints: Vec<String> = request
            .taint_labels
            .iter()
            .filter(|label| is_sensitive_taint_label(label))
            .cloned()
            .collect();
        if !sensitive_taints.is_empty() && override_digest.is_none() {
            return deny(
                AdmissionVerdict::Deny,
                AdmissionCauseCode::TaintedEgressDenied,
                format!(
                    "network egress carrying sensitive or untrusted provenance taint ({}) fails closed without narrow trusted operator override",
                    sensitive_taints.join(", ")
                ),
                "Remove tainted inputs from outbound egress or obtain a narrow, expiring trusted operator override bound to this exact destination.",
            );
        }
        let host = request
            .egress_host
            .as_deref()
            .map(str::trim)
            .unwrap_or_default();
        if host.is_empty()
            || (!policy.allowed_egress_hosts.contains(host) && override_digest.is_none())
        {
            return deny(
                AdmissionVerdict::Deny,
                AdmissionCauseCode::NetworkEgressDenied,
                format!(
                    "network egress host '{}' is not permitted by boundary policy",
                    host
                ),
                "Remove unapproved network egress or add the exact host to accepted egress policy.",
            );
        }
    }

    if request.action_class == ActionClass::RemotePublication && !policy.forge_protection_enforced {
        return deny(
            AdmissionVerdict::UnsupportedEnforcement,
            AdmissionCauseCode::RemotePublicationUnenforced,
            "remote publication requires independently enforced host/forge protection (raw git/forge push cannot self-govern)"
                .to_string(),
            "Enable independently enforced forge branch/ruleset protection before claiming governed remote publication.",
        );
    }

    if policy
        .approval_required_classes
        .contains(&request.action_class)
        && override_digest.is_none()
    {
        return deny(
            AdmissionVerdict::RequireScopedApproval,
            AdmissionCauseCode::ApprovalRequired,
            format!(
                "action class '{}' requires a narrow scoped operator approval",
                request.action_class.as_str()
            ),
            "Obtain a scoped operator approval/override bound to this exact action and target.",
        );
    }

    if !policy
        .allowed_action_classes
        .contains(&request.action_class)
        && override_digest.is_none()
    {
        return deny(
            AdmissionVerdict::Deny,
            AdmissionCauseCode::ActionClassDenied,
            format!(
                "action class '{}' is not permitted by active boundary policy",
                request.action_class.as_str()
            ),
            "Stay within allowed action classes or obtain a narrow operator override.",
        );
    }

    // 13. Nonce replay check (consume only once all substantive policy checks succeed).
    if !nonce_ledger.consume(&request.principal_id, &request.worktree_id, &request.nonce) {
        return deny(
            AdmissionVerdict::Deny,
            AdmissionCauseCode::NonceReplayed,
            format!(
                "admission nonce '{}' has already been consumed for principal '{}' in worktree '{}'",
                request.nonce, request.principal_id, request.worktree_id
            ),
            "Generate a fresh single-use nonce for each distinct action admission request.",
        );
    }

    let ttl = policy.admission_ttl_secs.clamp(1, MAX_ADMISSION_TTL_SECS);
    let expires_at = policy.authoritative_now_epoch.saturating_add(ttl);
    let digest = compute_action_binding_digest(
        &request.org_id,
        &request.repo_id,
        &request.principal_id,
        &request.session_id,
        &request.worktree_id,
        request.custody_generation,
        &request.intent_revision,
        &request.obligation_revision,
        &request.operation_id,
        request.action_class,
        &canonical_cwd,
        &canonical_targets,
        &request.normalized_argument_digest,
        &policy.policy_version,
    );

    ActionAdmissionDecision {
        schema_version: ACTION_ADMISSION_DECISION_SCHEMA.to_string(),
        operation_id: request.operation_id.clone(),
        verdict: AdmissionVerdict::Allow,
        cause: AdmissionCauseCode::Admitted,
        reason: "pre-action admission granted for exact bound request; post-action effect reconciliation still required"
            .to_string(),
        policy_version: policy.policy_version.clone(),
        effective_enforcement_mode: effective_mode,
        admitted_digest: Some(digest),
        expires_at_epoch: Some(expires_at),
        custody_generation: request.custody_generation,
        intent_revision: request.intent_revision.clone(),
        obligation_revision: request.obligation_revision.clone(),
        override_applied: override_digest,
        downgrade_flags_detected: downgrade_flags,
        corrective_next_action:
            "Execute the exact admitted action and submit an independent host observation to action.reconcile."
                .to_string(),
        is_completion_proof: false,
        provenance: AdmissionProvenance::default(),
    }
}

/// Reconcile a pre-action admission decision against actual execution parameters and
/// independent host-observed effect (`#2031` Invariants 2 & 3).
///
/// A pre-action allow, an agent's completion claim, or a valid downstream result produced
/// through a bypassed/cooperative path can NEVER satisfy `governed_ready = true`.
pub fn reconcile_action_effect(
    request: &ActionAdmissionRequest,
    current_policy: &BoundaryPolicy,
    obs: &ActionEffectObservation,
) -> ActionEffectReceipt {
    let canonical_root = fs::canonicalize(&current_policy.trusted_workspace_root)
        .unwrap_or_else(|_| lexical_normalize(&current_policy.trusted_workspace_root));

    let raw_exec_cwd = if obs.executed_action.executed_cwd.is_absolute() {
        obs.executed_action.executed_cwd.clone()
    } else {
        canonical_root.join(&obs.executed_action.executed_cwd)
    };
    let (canonical_exec_cwd, _) =
        resolve_canonical_with_symlink_check(&raw_exec_cwd, &canonical_root);

    let canonical_exec_targets: Vec<String> = obs
        .executed_action
        .executed_targets
        .iter()
        .map(|raw| {
            if obs
                .executed_action
                .action_class
                .requires_workspace_path_confinement()
            {
                let cand = if Path::new(raw).is_absolute() {
                    PathBuf::from(raw)
                } else {
                    canonical_exec_cwd.join(raw)
                };
                let (resolved, _) = resolve_canonical_with_symlink_check(&cand, &canonical_root);
                resolved
                    .strip_prefix(&canonical_root)
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_else(|_| resolved.to_string_lossy().replace('\\', "/"))
            } else {
                raw.trim().to_string()
            }
        })
        .collect();

    let executed_digest = compute_action_binding_digest(
        &request.org_id,
        &request.repo_id,
        &request.principal_id,
        &request.session_id,
        &request.worktree_id,
        obs.executed_action.executed_custody_generation,
        &obs.executed_action.executed_intent_revision,
        &obs.executed_action.executed_obligation_revision,
        &obs.executed_action.operation_id,
        obs.executed_action.action_class,
        &canonical_exec_cwd,
        &canonical_exec_targets,
        &obs.executed_action.executed_argument_digest,
        &obs.decision.policy_version,
    );

    let exec_mode = obs
        .executed_action
        .executed_via_profile
        .effective_mode(obs.executed_action.action_class);

    let boundary_observability =
        build_boundary_observability_scope(&obs.executed_action.executed_via_profile, exec_mode);
    let residual_trust_assumptions = default_residual_trust_assumptions();

    let build_receipt = |status: ReconciliationStatus,
                         governed_ready: bool,
                         reason: String,
                         next: &str|
     -> ActionEffectReceipt {
        let mut hasher = Sha256::new();
        hasher.update(b"decapod.action-effect-receipt.v1\n");
        hasher.update(request.principal_id.as_bytes());
        hasher.update(b"\n");
        hasher.update(request.worktree_id.as_bytes());
        hasher.update(b"\n");
        hasher.update(obs.executed_action.operation_id.as_bytes());
        hasher.update(b"\n");
        if let Some(ad) = &obs.decision.admitted_digest {
            hasher.update(ad.as_bytes());
        }
        hasher.update(b"\n");
        hasher.update(executed_digest.as_bytes());
        hasher.update(b"\n");
        hasher.update(exec_mode.as_str().as_bytes());
        hasher.update(b"\n");
        hasher.update(status.as_str().as_bytes());
        hasher.update(b"\n");
        hasher.update(if governed_ready { b"1" } else { b"0" });
        if let Some(eff) = &obs.host_observation.observed_effect_digest {
            hasher.update(b"\n");
            hasher.update(eff.as_bytes());
        }
        ActionEffectReceipt {
            schema_version: ACTION_EFFECT_RECEIPT_SCHEMA.to_string(),
            operation_id: obs.executed_action.operation_id.clone(),
            principal_id: request.principal_id.clone(),
            worktree_id: request.worktree_id.clone(),
            policy_version: obs.decision.policy_version.clone(),
            admitted_digest: obs.decision.admitted_digest.clone(),
            executed_digest: executed_digest.clone(),
            enforcement_mode: exec_mode,
            reconciliation_status: status,
            agent_claimed_complete: obs.agent_claim.claimed_complete,
            host_observed_status: obs.host_observation.status,
            observer_id: obs.host_observation.observer_id.clone(),
            observed_effect_digest: obs.host_observation.observed_effect_digest.clone(),
            governed_ready,
            reason,
            corrective_next_action: next.to_string(),
            receipt_digest: format!("sha256:{:x}", hasher.finalize()),
            provenance: AdmissionProvenance::default(),
            lease_receipts: Vec::new(),
            crypto_agility: None,
            boundary_observability: Some(boundary_observability.clone()),
            residual_trust_assumptions: Some(residual_trust_assumptions.clone()),
        }
    };

    let independent_observer = obs.host_observation.observer_is_independent
        && !obs.host_observation.observer_id.trim().is_empty()
        && obs.host_observation.observer_id != request.principal_id;

    // 0. Fixed pre-action denial MUST preserve three explicit distinct post-denial outcomes (#2145):
    //    (a) independent witness of refusal + bounded non-effect -> DeniedWitnessedNonEffect
    //    (b) absent / non-independent enforcement observation    -> DeniedUnobservedEvidence
    //    (c) observation that prohibited effect actually occurred -> DeniedEffectOccurredBreach
    //    A pre-action denial alone NEVER proves enforcement.
    if obs.decision.verdict == AdmissionVerdict::Deny {
        let hooks_verified = obs.executed_action.executed_via_profile.hook_active
            && obs
                .executed_action
                .executed_via_profile
                .hook_integrity_verified;
        let has_non_empty_digest = obs
            .host_observation
            .observed_effect_digest
            .as_deref()
            .is_some_and(|d| !d.trim().is_empty());

        if matches!(
            obs.host_observation.status,
            ObservedEffectStatus::VerifiedMatch
                | ObservedEffectStatus::MutatedAfterAdmission
                | ObservedEffectStatus::BypassedMediation
        ) {
            return build_receipt(
                ReconciliationStatus::DeniedEffectOccurredBreach,
                false,
                "pre-action admission denied this operation, yet observation shows the prohibited effect actually occurred despite denial (enforcement breach)"
                    .to_string(),
                "Contain and revert the unauthorized effect, inspect boundary interception failure, and re-verify target state before continuing.",
            );
        }

        if obs.host_observation.status == ObservedEffectStatus::NotExecuted
            && independent_observer
            && hooks_verified
            && has_non_empty_digest
        {
            return build_receipt(
                ReconciliationStatus::DeniedWitnessedNonEffect,
                false,
                "pre-action admission denied this operation and an independent boundary observer witnessed refusal with bounded non-effect on the target"
                    .to_string(),
                "Narrow or adjust the proposed action to stay within accepted policy scope and request fresh admission.",
            );
        }

        return build_receipt(
            ReconciliationStatus::DeniedUnobservedEvidence,
            false,
            "pre-action admission denied this operation, but independent enforcement/effect observation is absent; a denial alone never proves enforcement or non-effect"
                .to_string(),
            "Gather independent boundary readback of the target before assuming non-effect or retrying.",
        );
    }

    // 1. Check bypass / disabled hook BEFORE any downstream success claim.
    if obs.host_observation.status == ObservedEffectStatus::BypassedMediation
        || !obs.executed_action.executed_via_profile.hook_active
        || !obs
            .executed_action
            .executed_via_profile
            .hook_integrity_verified
    {
        return build_receipt(
            ReconciliationStatus::UngovernedBypass,
            false,
            "action bypassed mediation or ran with disabled/unverified hook; a valid downstream result cannot retroactively make an ungoverned path compliant"
                .to_string(),
            "Re-run the action through an independently enforced mediated boundary and re-verify effects.",
        );
    }

    // 2. Pre-action decision must have been Allow with an admitted digest.
    let Some(admitted_digest) = &obs.decision.admitted_digest else {
        return build_receipt(
            ReconciliationStatus::DeniedOrUnadmitted,
            false,
            "no admitted pre-action digest present; denied or unadmitted execution cannot satisfy governed readiness"
                .to_string(),
            "Obtain a valid pre-action admission before executing consequential actions.",
        );
    };
    if obs.decision.verdict != AdmissionVerdict::Allow {
        return build_receipt(
            ReconciliationStatus::DeniedOrUnadmitted,
            false,
            "pre-action decision was not Allow".to_string(),
            "Resolve admission blockers and request fresh admission before executing.",
        );
    }

    // 3. Custody freshness, revocation, and admission expiry check at execution time (Invariant 2).
    if current_policy.custody_revoked
        || obs.executed_action.executed_custody_generation
            != current_policy.active_custody_generation
        || obs.decision.custody_generation != current_policy.active_custody_generation
        || obs
            .decision
            .expires_at_epoch
            .is_none_or(|exp| obs.executed_action.executed_at_epoch > exp)
    {
        return build_receipt(
            ReconciliationStatus::StaleOrExpiredCustody,
            false,
            "custody was revoked, rotated, or admission expired before execution completed"
                .to_string(),
            "Re-acquire active custody and obtain a fresh pre-action admission receipt.",
        );
    }

    // 4. TOCTOU check: executed parameters, cwd, targets, revisions, and custody MUST match admitted_digest.
    if admitted_digest != &executed_digest
        || obs.host_observation.status == ObservedEffectStatus::MutatedAfterAdmission
    {
        return build_receipt(
            ReconciliationStatus::PostAdmissionMutation,
            false,
            "executed action parameters, cwd, targets, or revisions diverged from the admitted digest"
                .to_string(),
            "Discard the mutated execution and request fresh admission for the exact parameters to be run.",
        );
    }

    // 5. Invariant 3: cooperative or unsupported enforcement modes cannot silently promote to governed_ready.
    if exec_mode != EnforcementMode::Enforced {
        let status = if exec_mode == EnforcementMode::Cooperative {
            ReconciliationStatus::CooperativeOnly
        } else {
            ReconciliationStatus::UngovernedBypass
        };
        return build_receipt(
            status,
            false,
            format!(
                "execution occurred under '{}' host mode rather than independently enforced mediation",
                exec_mode.as_str()
            ),
            "Record this run honestly as cooperative/unobserved or re-execute inside a supported enforced host boundary.",
        );
    }

    // 6. Independent host-observed effect check: an agent's promise alone never proves execution.
    let effect_verified = obs.host_observation.status == ObservedEffectStatus::VerifiedMatch
        && independent_observer
        && obs.host_observation.observed_exit_code == Some(0)
        && obs
            .host_observation
            .observed_effect_digest
            .as_deref()
            .is_some_and(is_valid_sha256_digest);

    if !effect_verified {
        return build_receipt(
            ReconciliationStatus::MissingOrUnobservedEffect,
            false,
            "material action claimed complete or executed without independent matching host observation (tool permission and agent promise are not execution proof)"
                .to_string(),
            "Collect an independent host-side effect observation with verified SHA-256 digest before claiming readiness.",
        );
    }

    build_receipt(
        ReconciliationStatus::GovernedVerified,
        true,
        "admitted action, execution binding, enforced host boundary, and independent host-observed effect all reconciled"
            .to_string(),
        "Attach this receipt digest to governance trajectory/proof evidence.",
    )
}

/// Publish the bounded, versioned host enforcement conformance matrix separating observed
/// enforcement from cooperative and unsupported integration modes (`#2031` -> `#880` & `#1964`).
pub fn default_host_enforcement_matrix() -> HostEnforcementMatrix {
    let entries = vec![
        HostMatrixEntry {
            host_profile: "oci_container_mediated_wrapper".to_string(),
            interception_boundary:
                "Kernel-launched OCI rootless container (action.execute_confined) + live runtime inspect witness"
                    .to_string(),
            controlled_by: "container_runtime".to_string(),
            agent_can_disable_or_replace: false,
            action_class: ActionClass::WorkspaceWrite,
            mode: EnforcementMode::Enforced,
            effect_observation:
                "Kernel-persisted KernelExecutionWitness (live podman/docker inspect flags, canonical mount, labels, exit code) + independent kernel SHA-256 readback"
                    .to_string(),
            residual_boundary_note:
                "Requires kernel-persisted witness in decapod.db; caller-supplied isolation metadata and filesystem changes alone fail closed."
                    .to_string(),
        },
        HostMatrixEntry {
            host_profile: "oci_container_mediated_wrapper".to_string(),
            interception_boundary: "OCI rootless container + canonical cwd/arg admission wrapper"
                .to_string(),
            controlled_by: "container_runtime".to_string(),
            agent_can_disable_or_replace: false,
            action_class: ActionClass::ProcessExec,
            mode: EnforcementMode::Enforced,
            effect_observation: "Wrapper-recorded exit code and post-run artifact digest"
                .to_string(),
            residual_boundary_note:
                "No claim of universal arbitrary host OS interception outside the container boundary."
                    .to_string(),
        },
        HostMatrixEntry {
            host_profile: "oci_container_mediated_wrapper".to_string(),
            interception_boundary: "Container network namespace / host egress proxy".to_string(),
            controlled_by: "container_runtime".to_string(),
            agent_can_disable_or_replace: false,
            action_class: ActionClass::NetworkEgress,
            mode: EnforcementMode::Enforced,
            effect_observation: "Container network policy + allowlisted signer relay audit"
                .to_string(),
            residual_boundary_note:
                "Enforced only when container runs without unrestricted host networking."
                    .to_string(),
        },
        HostMatrixEntry {
            host_profile: "oci_container_mediated_wrapper".to_string(),
            interception_boundary: "Remote Git forge branch/ruleset protection".to_string(),
            controlled_by: "external_forge".to_string(),
            agent_can_disable_or_replace: false,
            action_class: ActionClass::RemotePublication,
            mode: EnforcementMode::Unsupported,
            effect_observation:
                "Independent forge API readback (requires external ruleset protection)".to_string(),
            residual_boundary_note:
                "Local container cannot enforce remote forge merge without independently configured forge rulesets."
                    .to_string(),
        },
        HostMatrixEntry {
            host_profile: "host_cli_hook_adapter".to_string(),
            interception_boundary: "Agent harness pre-tool / post-tool hook script".to_string(),
            controlled_by: "agent_harness".to_string(),
            agent_can_disable_or_replace: true,
            action_class: ActionClass::WorkspaceWrite,
            mode: EnforcementMode::Cooperative,
            effect_observation: "Harness hook callback (subject to hook disable or direct tool bypass)"
                .to_string(),
            residual_boundary_note:
                "Hooks are adapters, not trust anchors; never promoted to enforced isolation."
                    .to_string(),
        },
        HostMatrixEntry {
            host_profile: "host_cli_hook_adapter".to_string(),
            interception_boundary: "Agent harness shell/process hook".to_string(),
            controlled_by: "agent_harness".to_string(),
            agent_can_disable_or_replace: true,
            action_class: ActionClass::ProcessExec,
            mode: EnforcementMode::Cooperative,
            effect_observation: "Cooperative stdout/exit capture; shell subprocesses can escape"
                .to_string(),
            residual_boundary_note:
                "Alias commands, spawned shells, and disabled hooks remain outside compulsory mediation."
                    .to_string(),
        },
        HostMatrixEntry {
            host_profile: "direct_unmediated_host_tool".to_string(),
            interception_boundary: "none".to_string(),
            controlled_by: "none".to_string(),
            agent_can_disable_or_replace: true,
            action_class: ActionClass::VcsMutation,
            mode: EnforcementMode::Unsupported,
            effect_observation: "Unobserved direct host execution (raw git/shell)".to_string(),
            residual_boundary_note:
                "A valid downstream git commit/push outside mediation never yields a governed completion receipt."
                    .to_string(),
        },
        HostMatrixEntry {
            host_profile: "direct_unmediated_host_tool".to_string(),
            interception_boundary: "none".to_string(),
            controlled_by: "none".to_string(),
            agent_can_disable_or_replace: true,
            action_class: ActionClass::CredentialAccess,
            mode: EnforcementMode::Unsupported,
            effect_observation: "Unmediated host environment/filesystem access".to_string(),
            residual_boundary_note:
                "Requires OS/container isolation and secret scrubbing; not enforceable on an unconfined host."
                    .to_string(),
        },
        HostMatrixEntry {
            host_profile: "host_mediated_workspace_wrapper".to_string(),
            interception_boundary: "Kernel action.admit + action.execute_confined atomic workspace write + independent kernel SHA-256 readback"
                .to_string(),
            controlled_by: "host_wrapper".to_string(),
            agent_can_disable_or_replace: false,
            action_class: ActionClass::WorkspaceWrite,
            mode: EnforcementMode::Enforced,
            effect_observation: "Kernel-persisted KernelExecutionWitness + independent filesystem canonicalization and SHA-256 readback"
                .to_string(),
            residual_boundary_note:
                "Qualified as observed_host_mediated (not observed_oci_isolation); unmediated host writes without a kernel witness fail closed."
                    .to_string(),
        },
        HostMatrixEntry {
            host_profile: "simulated_fixture_profile".to_string(),
            interception_boundary: "Caller-supplied policy/profile fixture (no live host boundary)"
                .to_string(),
            controlled_by: "caller_untrusted".to_string(),
            agent_can_disable_or_replace: true,
            action_class: ActionClass::WorkspaceWrite,
            mode: EnforcementMode::NotRun,
            effect_observation: "Caller-supplied JSON input only (provenance.simulated_profile=true, authoritative=false)"
                .to_string(),
            residual_boundary_note:
                "Simulated profiles can never manufacture authoritative admission or governed_ready=true over RPC."
                    .to_string(),
        },
    ];

    HostEnforcementMatrix {
        schema_version: HOST_ENFORCEMENT_MATRIX_SCHEMA.to_string(),
        entries,
    }
}

/// Derive canonical `(org_id, repo_id)` independently from the repository's Git origin
/// remote or canonical directory basename, never from untrusted caller JSON.
pub fn derive_kernel_repo_identity(project_root: &Path) -> (String, String) {
    let canonical = fs::canonicalize(project_root).unwrap_or_else(|_| project_root.to_path_buf());
    if let Ok(output) = Command::new("git")
        .current_dir(&canonical)
        .args(["remote", "get-url", "origin"])
        .bounded_output(CONTROL_TIMEOUT)
        && output.status.success()
    {
        let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if let Some(parsed) = parse_git_org_repo(&raw) {
            return parsed;
        }
    }
    let gov_root = crate::core::store::find_governance_root(&canonical);
    let canonical_repo = fs::canonicalize(&gov_root).unwrap_or(gov_root);
    let repo_name = canonical_repo
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "repository".to_string());
    ("local".to_string(), repo_name)
}

fn parse_git_org_repo(remote: &str) -> Option<(String, String)> {
    let trimmed = remote.trim().trim_end_matches('/').trim_end_matches(".git");
    let tail = if let Some(rest) = trimmed.split_once("://").map(|(_, r)| r) {
        rest.split_once('/').map(|(_, path)| path)?
    } else if let Some((_, path)) = trimmed.split_once(':') {
        path
    } else {
        return None;
    };
    let parts: Vec<&str> = tail.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() >= 2 {
        let org = parts[parts.len() - 2].trim();
        let repo = parts[parts.len() - 1].trim();
        if !org.is_empty() && !repo.is_empty() {
            return Some((org.to_string(), repo.to_string()));
        }
    }
    None
}

/// Derive a deterministic, kernel-owned worktree identifier from the canonical project root.
pub fn derive_kernel_worktree_id(project_root: &Path) -> String {
    let canonical = fs::canonicalize(project_root).unwrap_or_else(|_| project_root.to_path_buf());
    let mut hasher = Sha256::new();
    hasher.update(b"decapod.kernel-worktree-id.v1\n");
    hasher.update(canonical.to_string_lossy().as_bytes());
    let hex = format!("{:x}", hasher.finalize());
    format!("wt:{}", &hex[..16])
}

fn compute_durable_nonce_scope_hash(
    org_id: &str,
    repo_id: &str,
    principal_id: &str,
    worktree_id: &str,
    nonce: &str,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"decapod.action-nonce.v1\n");
    for field in [org_id, repo_id, principal_id, worktree_id, nonce] {
        hasher.update(field.as_bytes());
        hasher.update(b"\n");
    }
    format!("{:x}", hasher.finalize())
}

fn compute_flow_taint_scope_hash(org_id: &str, repo_id: &str, worktree_id: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"decapod.action-flow-taint.v1\n");
    for field in [org_id, repo_id, worktree_id] {
        hasher.update(field.as_bytes());
        hasher.update(b"\n");
    }
    format!("{:x}", hasher.finalize())
}

fn generate_csprng_hex_token() -> Result<String, DecapodError> {
    let rng = SystemRandom::new();
    let mut buf = [0u8; 16];
    rng.fill(&mut buf).map_err(|_| {
        DecapodError::ValidationError("failed to generate CSPRNG witness nonce".to_string())
    })?;
    let mut out = String::with_capacity(32);
    for b in buf {
        out.push_str(&format!("{b:02x}"));
    }
    Ok(out)
}

fn ensure_request_dedupe_table(conn: &crate::core::db::Connection) -> Result<(), DecapodError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS request_dedupe (
            request_id TEXT PRIMARY KEY,
            payload_hash TEXT NOT NULL,
            status TEXT NOT NULL,
            commit_marker TEXT,
            result_envelope TEXT NOT NULL,
            retry_after_ms_hint INTEGER,
            created_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_request_dedupe_created_at ON request_dedupe(created_at);",
    )?;
    Ok(())
}

/// Serialize Plane 4 host-local witness read operations without opening `decapod.db`
/// when `[repo] backend = "state"` is active; otherwise read through `DbBroker`.
fn run_action_store_read<T, F>(
    store_root: &Path,
    agent_id: &str,
    intent_ref: Option<&str>,
    op: &str,
    f: F,
) -> Result<T, DecapodError>
where
    F: FnOnce(Option<&crate::core::db::Connection>) -> Result<T, DecapodError>,
{
    if crate::core::state_runtime::is_state_store_root(store_root) {
        return f(None);
    }
    let db_path = store_root.join(schemas::LOCAL_DB_NAME);
    let broker = DbBroker::new(store_root);
    broker.with_conn(&db_path, agent_id, intent_ref, op, |conn| {
        ensure_request_dedupe_table(conn)?;
        f(Some(conn))
    })
}

/// Serialize Plane 4 host-local witness transactions atomically without touching `decapod.db`
/// and without creating any extra `witnesses.tx.lock` file when `[repo] backend = "local"`
/// (sidecar) is active (using an exclusive `flock` on the `store_root` directory itself on Unix,
/// or `witnesses.db` on non-Unix); otherwise serialize via `DbBroker::with_transaction` on `decapod.db`.
fn run_action_store_tx<T, F>(
    store_root: &Path,
    agent_id: &str,
    intent_ref: Option<&str>,
    op: &str,
    f: F,
) -> Result<T, DecapodError>
where
    F: FnOnce(Option<&crate::core::db::Connection>) -> Result<T, DecapodError>,
{
    if crate::core::state_runtime::is_state_store_root(store_root) {
        use fs2::FileExt;
        let witness_db_path = crate::core::state_runtime::witness_db_path_for_store(store_root);
        let lock_dir = witness_db_path.parent().unwrap_or(store_root);
        std::fs::create_dir_all(lock_dir).map_err(DecapodError::IoError)?;
        #[cfg(unix)]
        let lock_file = std::fs::File::open(lock_dir).map_err(DecapodError::IoError)?;
        #[cfg(not(unix))]
        let lock_file = std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&witness_db_path)
            .map_err(DecapodError::IoError)?;
        lock_file.lock_exclusive().map_err(DecapodError::IoError)?;
        let result = f(None);
        let _ = lock_file.unlock();
        return result;
    }
    let db_path = store_root.join(schemas::LOCAL_DB_NAME);
    let broker = DbBroker::new(store_root);
    broker.with_transaction(&db_path, agent_id, intent_ref, op, |conn| {
        ensure_request_dedupe_table(conn)?;
        f(Some(conn))
    })
}

/// Read a Plane 4 security witness envelope from `HostWitnessStore` first,
/// falling back to legacy `request_dedupe` on `conn` for `0.x` fixtures (#2648).
fn witness_read_envelope(
    store_root: &Path,
    conn: Option<&crate::core::db::Connection>,
    kind: WitnessKind,
    key: &str,
) -> Result<Option<String>, DecapodError> {
    if let Ok(ws) = HostWitnessStore::open_for_store(store_root)
        && let Ok(Some(rec)) = ws.get(kind, key)
    {
        return Ok(Some(rec.envelope_json));
    }
    let Some(conn) = conn else {
        return Ok(None);
    };
    if crate::core::state_runtime::is_state_store_root(store_root) {
        return Ok(None);
    }
    let req_id = kind.legacy_request_id(key);
    let raw: Option<String> = conn
        .query_row(
            "SELECT result_envelope FROM request_dedupe WHERE request_id = ?1 LIMIT 1",
            [&req_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(raw)
}

/// Check whether a Plane 4 security witness exists in `HostWitnessStore` OR legacy `request_dedupe`.
fn witness_exists(
    store_root: &Path,
    conn: Option<&crate::core::db::Connection>,
    kind: WitnessKind,
    key: &str,
) -> Result<bool, DecapodError> {
    if let Ok(ws) = HostWitnessStore::open_for_store(store_root)
        && ws.get(kind, key)?.is_some()
    {
        return Ok(true);
    }
    let Some(conn) = conn else {
        return Ok(false);
    };
    if crate::core::state_runtime::is_state_store_root(store_root) {
        return Ok(false);
    }
    let req_id = kind.legacy_request_id(key);
    let legacy = conn
        .query_row(
            "SELECT 1 FROM request_dedupe WHERE request_id = ?1 LIMIT 1",
            [&req_id],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    Ok(legacy)
}

/// Persist a Plane 4 security witness durably in isolated `HostWitnessStore` (`witnesses.db`)
/// so ephemeral `request_dedupe` pruning can never invalidate security custody (#2648).
#[allow(clippy::too_many_arguments)]
fn witness_persist_plane4(
    store_root: &Path,
    kind: WitnessKind,
    key: &str,
    payload_hash: &str,
    status: &str,
    commit_marker: &str,
    envelope_json: &str,
    created_at: &str,
    overwrite: bool,
) -> Result<(), DecapodError> {
    let ws = HostWitnessStore::open_for_store(store_root)?;
    let rec = WitnessRecord {
        kind,
        key: key.to_string(),
        payload_hash: payload_hash.to_string(),
        status: status.to_string(),
        commit_marker: commit_marker.to_string(),
        envelope_json: envelope_json.to_string(),
        created_at: created_at.to_string(),
    };
    if overwrite {
        ws.upsert(&rec)?;
    } else {
        let _ = ws.put_if_absent(&rec)?;
    }
    Ok(())
}

fn snapshot_workspace_targets(
    canonical_root: &Path,
    canonical_targets: &[String],
) -> Result<BTreeMap<String, Option<String>>, String> {
    let mut out = BTreeMap::new();
    for rel in canonical_targets {
        let candidate = canonical_root.join(rel);
        let (resolved, sym_escape) =
            resolve_canonical_with_symlink_check(&candidate, canonical_root);
        if sym_escape || !resolved.starts_with(canonical_root) {
            return Err(format!(
                "target '{rel}' escaped canonical workspace root during independent kernel readback"
            ));
        }
        if resolved.is_file() {
            let hex = hash_file_sha256(&resolved)
                .map_err(|e| format!("failed to hash workspace target '{rel}': {e}"))?;
            out.insert(rel.clone(), Some(format!("sha256:{hex}")));
        } else {
            out.insert(rel.clone(), None);
        }
    }
    Ok(out)
}

fn read_git_head_sha(canonical_root: &Path) -> Option<String> {
    let output = Command::new("git")
        .current_dir(canonical_root)
        .args(["rev-parse", "HEAD"])
        .bounded_output(CONTROL_TIMEOUT)
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let sha = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(sha)
    } else {
        None
    }
}

/// Kernel-measured post-action workspace/Git readback snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KernelWorkspaceEffectReadback {
    pub effect_digest: String,
    pub target_hashes: BTreeMap<String, Option<String>>,
    pub git_head: Option<String>,
}

/// Independently read back target files and Git HEAD inside `canonical_root` to produce
/// a kernel-measured effect digest without trusting agent-supplied JSON claims.
pub fn compute_kernel_workspace_effect_digest(
    canonical_root: &Path,
    canonical_targets: &[String],
    action_class: ActionClass,
) -> Result<KernelWorkspaceEffectReadback, String> {
    let snapshots = snapshot_workspace_targets(canonical_root, canonical_targets)?;
    let git_head = read_git_head_sha(canonical_root);

    match action_class {
        ActionClass::WorkspaceWrite => {
            if canonical_targets.is_empty() {
                return Err("workspace_write requires explicit target_resources for independent kernel readback".to_string());
            }
            if canonical_targets.len() == 1 {
                let rel = &canonical_targets[0];
                let digest = snapshots
                    .get(rel)
                    .and_then(|v| v.clone())
                    .ok_or_else(|| {
                        format!(
                            "admitted workspace_write target '{rel}' does not exist on disk at reconciliation"
                        )
                    })?;
                return Ok(KernelWorkspaceEffectReadback {
                    effect_digest: digest,
                    target_hashes: snapshots,
                    git_head,
                });
            }
            let mut hasher = Sha256::new();
            hasher.update(b"decapod.workspace-effect.v1\n");
            for (rel, digest_opt) in &snapshots {
                let digest = digest_opt.as_deref().ok_or_else(|| {
                    format!(
                        "admitted workspace_write target '{rel}' does not exist on disk at reconciliation"
                    )
                })?;
                hasher.update(rel.as_bytes());
                hasher.update(b"=");
                hasher.update(digest.as_bytes());
                hasher.update(b"\n");
            }
            Ok(KernelWorkspaceEffectReadback {
                effect_digest: format!("sha256:{:x}", hasher.finalize()),
                target_hashes: snapshots,
                git_head,
            })
        }
        ActionClass::VcsMutation => {
            let head = git_head
                .clone()
                .ok_or_else(|| "unable to read canonical git HEAD for vcs_mutation".to_string())?;
            let mut hasher = Sha256::new();
            hasher.update(b"decapod.vcs-effect.v1\n");
            hasher.update(head.as_bytes());
            hasher.update(b"\n");
            for (rel, digest_opt) in &snapshots {
                hasher.update(rel.as_bytes());
                hasher.update(b"=");
                hasher.update(digest_opt.as_deref().unwrap_or("missing").as_bytes());
                hasher.update(b"\n");
            }
            Ok(KernelWorkspaceEffectReadback {
                effect_digest: format!("sha256:{:x}", hasher.finalize()),
                target_hashes: snapshots,
                git_head,
            })
        }
        ActionClass::ProcessExec => {
            if canonical_targets.is_empty() {
                return Err(
                    "process_exec requires inspectable workspace target_resources for independent kernel readback"
                        .to_string(),
                );
            }
            if canonical_targets.len() == 1
                && let Some(Some(digest)) = snapshots.get(&canonical_targets[0])
            {
                return Ok(KernelWorkspaceEffectReadback {
                    effect_digest: digest.clone(),
                    target_hashes: snapshots,
                    git_head,
                });
            }
            let mut hasher = Sha256::new();
            hasher.update(b"decapod.process-effect.v1\n");
            for (rel, digest_opt) in &snapshots {
                hasher.update(rel.as_bytes());
                hasher.update(b"=");
                hasher.update(digest_opt.as_deref().unwrap_or("missing").as_bytes());
                hasher.update(b"\n");
            }
            Ok(KernelWorkspaceEffectReadback {
                effect_digest: format!("sha256:{:x}", hasher.finalize()),
                target_hashes: snapshots,
                git_head,
            })
        }
        _ => Err(format!(
            "action class '{}' cannot be verified solely through local workspace readback",
            action_class.as_str()
        )),
    }
}

/// Independently verify OCI container isolation evidence against the canonical workspace
/// root and kernel-computed post-action readback digest.
pub fn verify_oci_boundary_evidence(
    evidence: &OciBoundaryEvidence,
    canonical_root: &Path,
    kernel_readback_digest: &str,
    action_class: ActionClass,
) -> Result<(), String> {
    if !matches!(evidence.runtime.trim(), "podman" | "docker") {
        return Err(format!(
            "unsupported OCI runtime '{}' (expected podman or docker)",
            evidence.runtime
        ));
    }
    if evidence.image_ref.trim().is_empty() || evidence.container_id.trim().is_empty() {
        return Err(
            "OCI boundary evidence requires non-empty image_ref and container_id".to_string(),
        );
    }
    let canonical_mount = fs::canonicalize(&evidence.mount_root)
        .unwrap_or_else(|_| lexical_normalize(&evidence.mount_root));
    if canonical_mount != canonical_root {
        return Err(
            "OCI mount_root does not match the independently established canonical workspace root"
                .to_string(),
        );
    }
    if !evidence.cap_drop_all || !evidence.read_only_outside_workspace {
        return Err(
            "OCI isolation requires cap_drop_all=true and read_only_outside_workspace=true"
                .to_string(),
        );
    }
    if !matches!(
        action_class,
        ActionClass::NetworkEgress | ActionClass::RemotePublication
    ) && !evidence.network_none
    {
        return Err("local OCI action isolation requires network_none=true".to_string());
    }
    if evidence.exit_code != 0 {
        return Err(format!(
            "OCI container exited with non-zero status {}",
            evidence.exit_code
        ));
    }
    if evidence.host_readback_digest != kernel_readback_digest {
        return Err(
            "OCI host_readback_digest does not match independent kernel filesystem readback"
                .to_string(),
        );
    }
    Ok(())
}

/// Explicitly qualify a decision evaluated against caller-supplied policy/ledger inputs
/// as non-authoritative simulation (`simulated_profile=true`, `authoritative=false`).
pub fn qualify_simulated_decision(
    mut decision: ActionAdmissionDecision,
) -> ActionAdmissionDecision {
    decision.provenance = AdmissionProvenance::simulated(
        "caller supplied policy over RPC; simulated evaluation cannot manufacture authoritative kernel admission",
    );
    decision
}

/// Explicitly qualify a receipt evaluated against caller-supplied policy/decision/observation
/// inputs as non-authoritative simulation and refuse `governed_ready=true`.
pub fn qualify_simulated_receipt(mut receipt: ActionEffectReceipt) -> ActionEffectReceipt {
    let mut notes = vec![
        "caller supplied policy/observation over RPC; agent-controlled inputs cannot manufacture independently verified effects"
            .to_string(),
    ];
    if receipt.governed_ready {
        receipt.governed_ready = false;
        receipt.reconciliation_status = ReconciliationStatus::UnverifiedProvenance;
        receipt.reason = "caller-supplied policy, decision, or host observation lacks independent kernel/host provenance and cannot satisfy governed_ready"
            .to_string();
        receipt.corrective_next_action =
            "Omit caller-supplied policy so Decapod derives custody from decapod.db and verifies effects via independent kernel readback."
                .to_string();
        notes
            .push("downgraded simulated governed_ready claim to unverified_provenance".to_string());
    }
    receipt.provenance = AdmissionProvenance {
        policy_provenance: ProvenanceSource::CallerSuppliedUntrusted,
        custody_provenance: ProvenanceSource::CallerSuppliedUntrusted,
        replay_state_provenance: ProvenanceSource::CallerSuppliedUntrusted,
        decision_provenance: ProvenanceSource::CallerSuppliedUntrusted,
        observation_provenance: ProvenanceSource::CallerSuppliedUntrusted,
        boundary_qualification: BoundaryQualification::SimulatedProfile,
        authoritative: false,
        simulated_profile: true,
        qualification_notes: notes,
    };
    receipt
}

/// Build an authoritative refusal when a caller requests authoritative admission while
/// supplying an untrusted caller-controlled `policy` payload.
pub fn reject_untrusted_policy_admission(
    request: &ActionAdmissionRequest,
) -> ActionAdmissionDecision {
    ActionAdmissionDecision {
        schema_version: ACTION_ADMISSION_DECISION_SCHEMA.to_string(),
        operation_id: request.operation_id.clone(),
        verdict: AdmissionVerdict::Deny,
        cause: AdmissionCauseCode::UntrustedPolicyProvenance,
        reason: "authoritative admission refuses caller-supplied policy; boundary policy and custody must be derived independently by the Decapod kernel"
            .to_string(),
        policy_version: format!("decapod-kernel-policy-{}", env!("CARGO_PKG_VERSION")),
        effective_enforcement_mode: request.host_profile.effective_mode(request.action_class),
        admitted_digest: None,
        expires_at_epoch: None,
        custody_generation: request.custody_generation,
        intent_revision: request.intent_revision.clone(),
        obligation_revision: request.obligation_revision.clone(),
        override_applied: None,
        downgrade_flags_detected: Vec::new(),
        corrective_next_action:
            "Omit caller-supplied policy and invoke action.admit with an active Decapod session and claimed task_id."
                .to_string(),
        is_completion_proof: false,
        provenance: AdmissionProvenance {
            policy_provenance: ProvenanceSource::CallerSuppliedUntrusted,
            custody_provenance: ProvenanceSource::MissingOrUnverified,
            replay_state_provenance: ProvenanceSource::MissingOrUnverified,
            decision_provenance: ProvenanceSource::KernelDerived,
            observation_provenance: ProvenanceSource::MissingOrUnverified,
            boundary_qualification: BoundaryQualification::SimulatedProfile,
            authoritative: false,
            simulated_profile: true,
            qualification_notes: vec![
                "rejected require_authoritative=true with caller-supplied policy".to_string(),
            ],
        },
    }
}

struct KernelPolicyDerivation {
    policy: BoundaryPolicy,
    canonical_root: PathBuf,
    is_protected_branch: bool,
    in_container: bool,
    verified_approvals: BTreeMap<String, decapod_policy::Approval>,
    accepted_security_profile: crate::cli::SecurityEnforcementProfile,
    minimum_boundary_qualification: Option<BoundaryQualification>,
    accepted_oci_image: Option<String>,
    notes: Vec<String>,
}

/// Validate a `[security]` configuration section for canonicality and fail-closed invariants.
pub fn validate_security_config(cfg: &crate::cli::SecurityConfig) -> Result<(), String> {
    if cfg.enforcement_profile.requires_mandatory_mediation()
        && cfg.require_causal_witness == Some(false)
    {
        return Err(
            "SECURITY_CONFIG_INVALID: security.require_causal_witness cannot be false when security.enforcement_profile requires mandatory mediation"
                .to_string(),
        );
    }
    const SUPPORTED_ACTION_CLASSES: &[&str] = &[
        "credential_access",
        "network_egress",
        "process_exec",
        "read_only",
        "remote_publication",
        "vcs_mutation",
        "workspace_write",
    ];
    for raw in &cfg.required_action_classes {
        let trimmed = raw.trim();
        if !SUPPORTED_ACTION_CLASSES.contains(&trimmed) {
            return Err(format!(
                "SECURITY_CONFIG_INVALID: unsupported security.required_action_classes entry '{raw}'"
            ));
        }
    }
    if !cfg.allowed_write_subpaths.is_empty() {
        crate::cli::canonical_repo_relative_paths(&cfg.allowed_write_subpaths).map_err(|e| {
            format!("SECURITY_CONFIG_INVALID: invalid security.allowed_write_subpaths: {e}")
        })?;
    }
    for host in &cfg.allowed_egress_hosts {
        let trimmed = host.trim();
        if trimmed.is_empty()
            || trimmed.contains('*')
            || trimmed.contains('/')
            || trimmed.contains(char::is_whitespace)
        {
            return Err(format!(
                "SECURITY_CONFIG_INVALID: security.allowed_egress_hosts must contain exact non-wildcard hostnames (invalid: '{host}')"
            ));
        }
    }
    Ok(())
}

/// Reject any candidate `.decapod/config.toml` that weakens accepted security, custody,
/// or governance boundaries (#2145). Candidate branches cannot self-authorize weaker policy.
pub fn check_security_policy_candidate_downgrade(
    accepted: &crate::cli::DecapodProjectConfig,
    candidate: &crate::cli::DecapodProjectConfig,
) -> Result<(), String> {
    if candidate.security.enforcement_profile.rank() < accepted.security.enforcement_profile.rank()
    {
        return Err(format!(
            "SECURITY_POLICY_DOWNGRADE: candidate cannot weaken accepted security.enforcement_profile '{}' to '{}'",
            accepted.security.enforcement_profile.as_str(),
            candidate.security.enforcement_profile.as_str()
        ));
    }
    if accepted.security.effective_require_causal_witness()
        && !candidate.security.effective_require_causal_witness()
    {
        return Err(
            "SECURITY_POLICY_DOWNGRADE: candidate cannot disable accepted security.require_causal_witness"
                .to_string(),
        );
    }
    if accepted.security.require_forge_protection && !candidate.security.require_forge_protection {
        return Err(
            "SECURITY_POLICY_DOWNGRADE: candidate cannot disable accepted security.require_forge_protection"
                .to_string(),
        );
    }
    let accepted_classes: BTreeSet<String> = accepted
        .security
        .effective_required_action_classes()
        .into_iter()
        .collect();
    let candidate_classes: BTreeSet<String> = candidate
        .security
        .effective_required_action_classes()
        .into_iter()
        .collect();
    if let Some(missing) = accepted_classes.difference(&candidate_classes).next() {
        return Err(format!(
            "SECURITY_POLICY_DOWNGRADE: candidate cannot remove accepted security.required_action_classes entry '{missing}'"
        ));
    }
    let accepted_egress: BTreeSet<String> = accepted
        .security
        .allowed_egress_hosts
        .iter()
        .map(|h| h.trim().to_ascii_lowercase())
        .collect();
    for cand_host in &candidate.security.allowed_egress_hosts {
        let norm = cand_host.trim().to_ascii_lowercase();
        if !accepted_egress.contains(&norm) {
            return Err(format!(
                "SECURITY_POLICY_DOWNGRADE: candidate cannot widen accepted security.allowed_egress_hosts with '{cand_host}'"
            ));
        }
    }
    if !accepted.security.allowed_write_subpaths.is_empty() {
        if candidate.security.allowed_write_subpaths.is_empty() {
            return Err(
                "SECURITY_POLICY_DOWNGRADE: candidate cannot clear accepted security.allowed_write_subpaths"
                    .to_string(),
            );
        }
        let accepted_subpaths =
            crate::cli::canonical_repo_relative_paths(&accepted.security.allowed_write_subpaths)
                .unwrap_or_else(|_| accepted.security.allowed_write_subpaths.clone());
        let candidate_subpaths =
            crate::cli::canonical_repo_relative_paths(&candidate.security.allowed_write_subpaths)
                .unwrap_or_else(|_| candidate.security.allowed_write_subpaths.clone());
        for cand_path in &candidate_subpaths {
            let covered = accepted_subpaths.iter().any(|acc| {
                cand_path == acc
                    || cand_path
                        .strip_prefix(acc.as_str())
                        .is_some_and(|rest| rest.starts_with('/'))
            });
            if !covered {
                return Err(format!(
                    "SECURITY_POLICY_DOWNGRADE: candidate cannot widen accepted security.allowed_write_subpaths with '{cand_path}'"
                ));
            }
        }
    }
    if accepted.custody.isolation == crate::cli::IsolationMode::Container
        && accepted.repo.container_workspaces
        && candidate.custody.isolation != crate::cli::IsolationMode::Container
    {
        return Err(
            "CUSTODY_POLICY_DOWNGRADE: candidate cannot weaken accepted custody.isolation 'container' to 'worktree'"
                .to_string(),
        );
    }
    let accepted_protected: BTreeSet<String> = accepted
        .governance
        .protected_paths
        .iter()
        .cloned()
        .collect();
    let candidate_protected: BTreeSet<String> = candidate
        .governance
        .protected_paths
        .iter()
        .cloned()
        .collect();
    if let Some(removed) = accepted_protected.difference(&candidate_protected).next() {
        return Err(format!(
            "GOVERNANCE_POLICY_DOWNGRADE: candidate cannot remove accepted governance.protected_paths entry '{removed}'"
        ));
    }
    let accepted_approvals: BTreeSet<String> = accepted
        .governance
        .approval_categories
        .iter()
        .cloned()
        .collect();
    let candidate_approvals: BTreeSet<String> = candidate
        .governance
        .approval_categories
        .iter()
        .cloned()
        .collect();
    if let Some(removed) = accepted_approvals.difference(&candidate_approvals).next() {
        return Err(format!(
            "GOVERNANCE_POLICY_DOWNGRADE: candidate cannot remove accepted governance.approval_categories entry '{removed}'"
        ));
    }
    let accepted_bypass: BTreeSet<String> = accepted
        .governance
        .rbac
        .validation_bypass_roles
        .iter()
        .cloned()
        .collect();
    for added in &candidate.governance.rbac.validation_bypass_roles {
        if !accepted_bypass.contains(added) {
            return Err(format!(
                "GOVERNANCE_POLICY_DOWNGRADE: candidate cannot add validation_bypass_roles entry '{added}' beyond accepted policy"
            ));
        }
    }
    if accepted.upgrade.include_protected_paths && !candidate.upgrade.include_protected_paths {
        return Err(
            "GOVERNANCE_POLICY_DOWNGRADE: candidate cannot weaken accepted upgrade.include_protected_paths from true to false"
                .to_string(),
        );
    }
    let accepted_preserve: BTreeSet<String> =
        accepted.upgrade.preserve_paths.iter().cloned().collect();
    let candidate_preserve: BTreeSet<String> =
        candidate.upgrade.preserve_paths.iter().cloned().collect();
    if let Some(removed) = accepted_preserve.difference(&candidate_preserve).next() {
        return Err(format!(
            "GOVERNANCE_POLICY_DOWNGRADE: candidate cannot remove accepted upgrade.preserve_paths entry '{removed}'"
        ));
    }
    for accepted_ext in accepted
        .external_configs
        .iter()
        .filter(|d| d.protect_on_upgrade)
    {
        let still_protected = candidate.external_configs.iter().any(|c| {
            c.namespace == accepted_ext.namespace
                && c.path == accepted_ext.path
                && c.protect_on_upgrade
        });
        if !still_protected {
            return Err(format!(
                "GOVERNANCE_POLICY_DOWNGRADE: candidate cannot remove or unprotect accepted external_configs entry '{}' ({})",
                accepted_ext.namespace, accepted_ext.path
            ));
        }
    }
    Ok(())
}

/// Resolve the accepted `.decapod/config.toml` from accepted base git history when available,
/// falling back to the working-tree config only before an accepted base exists.
pub(crate) fn resolve_effective_security_project_config(
    project_root: &Path,
) -> (crate::cli::DecapodProjectConfig, bool, String) {
    match crate::core::db_maintenance::resolve_accepted_project_config(project_root) {
        Ok((_main_root, accepted_cfg, _unmerged_violation)) => (
            accepted_cfg,
            true,
            "security policy loaded from accepted base .decapod/config.toml".to_string(),
        ),
        Err(_) => match crate::cli::DecapodProjectConfig::load(project_root) {
            Ok(cfg) => (
                cfg,
                false,
                "security policy loaded from working-tree .decapod/config.toml (no accepted base commit resolved yet)".to_string(),
            ),
            Err(_) => (
                crate::cli::DecapodProjectConfig::default(),
                false,
                "default cooperative security policy applied (.decapod/config.toml unavailable)".to_string(),
            ),
        },
    }
}

fn approval_expiry_epoch(approval: &decapod_policy::Approval) -> Option<u64> {
    let exp_raw = approval.expires_at.as_deref()?;
    let trimmed = exp_raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(secs) = trimmed.trim_end_matches('Z').parse::<u64>() {
        return Some(secs);
    }
    if let Ok(dt) = time::parse_rfc3339(trimmed) {
        return u64::try_from(dt.unix_timestamp()).ok();
    }
    None
}

fn approval_is_live(approval: &decapod_policy::Approval, now_epoch: u64) -> bool {
    let Some(exp_raw) = approval.expires_at.as_deref() else {
        return true;
    };
    let trimmed = exp_raw.trim();
    if trimmed.is_empty() {
        return true;
    }
    approval_expiry_epoch(approval).is_some_and(|secs| secs > now_epoch)
}

fn map_delegated_operation_to_action_class(op: &str) -> Option<ActionClass> {
    match op.trim().to_ascii_lowercase().as_str() {
        "read_only" | "action.read" | "action.status" | "action.audit" | "policy.grant.explain" => {
            Some(ActionClass::ReadOnly)
        }
        "workspace_write" | "action.write" | "workspace.write" => Some(ActionClass::WorkspaceWrite),
        "process_exec" | "action.exec" | "process.exec" => Some(ActionClass::ProcessExec),
        "vcs_mutation" | "vcs.mutation" | "vcs.commit" | "git.commit" => {
            Some(ActionClass::VcsMutation)
        }
        "network_egress" | "network.egress" => Some(ActionClass::NetworkEgress),
        "remote_publication" | "workspace.publish" | "remote.publish" => {
            Some(ActionClass::RemotePublication)
        }
        "credential_access" | "credential.access" => Some(ActionClass::CredentialAccess),
        "delivery_rollback" => Some(ActionClass::DeliveryRollback),
        "feature_flag_kill_switch" => Some(ActionClass::FeatureFlagKillSwitch),
        "secret_rotation_trigger" => Some(ActionClass::SecretRotationTrigger),
        "release_train_promote" => Some(ActionClass::ReleaseTrainPromote),
        _ => None,
    }
}

fn derive_kernel_boundary_policy(
    ctx: &KernelCustodyContext,
) -> Result<KernelPolicyDerivation, DecapodError> {
    let canonical_root = fs::canonicalize(&ctx.project_root)
        .unwrap_or_else(|_| lexical_normalize(&ctx.project_root));
    let (org_id, repo_id) = derive_kernel_repo_identity(&canonical_root);
    let worktree_id = derive_kernel_worktree_id(&canonical_root);
    let mut notes = vec![
        format!("trusted_workspace_root derived from canonical project_root ({worktree_id})"),
        format!("repo identity derived from repository metadata ({org_id}/{repo_id})"),
    ];

    let (is_protected_branch, in_container) = match workspace::get_workspace_status(&canonical_root)
    {
        Ok(ws) => (ws.git.is_protected, ws.container.in_container),
        Err(_) => (true, false),
    };

    let active_session_id = ctx
        .active_session_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_default()
        .to_string();

    let mut custody_revoked = active_session_id.is_empty();
    let mut active_custody_generation: u64 = 0;
    let mut accepted_intent_revision = String::new();
    let mut accepted_obligation_revision = String::new();

    if custody_revoked {
        notes.push("active Decapod session missing or expired".to_string());
    } else if let Some(task_id) = ctx
        .task_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        match todo::capture_execution_custody(&ctx.store_root, task_id, &ctx.agent_id) {
            Ok(custody) => {
                let gen_val = custody
                    .get("lease_generation")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                let rev_val = custody
                    .get("revision")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0);
                let anchor = custody
                    .get("intent_anchor")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if gen_val == 0 || anchor.is_empty() {
                    custody_revoked = true;
                    notes.push(format!(
                        "task '{task_id}' lacks active lease_generation or intent_anchor"
                    ));
                } else {
                    active_custody_generation = gen_val;
                    accepted_intent_revision = anchor;
                    accepted_obligation_revision = format!("task-rev:{rev_val}");
                    notes.push(format!(
                        "custody derived from decapod.db::tasks ({task_id}, lease_generation={gen_val}, rev={rev_val})"
                    ));
                }
            }
            Err(err) => {
                custody_revoked = true;
                notes.push(format!(
                    "live execution custody unavailable for task '{task_id}': {err}"
                ));
            }
        }
    } else {
        custody_revoked = true;
        notes.push("authoritative admission requires an active claimed task_id".to_string());
    }

    let store = Store {
        kind: StoreKind::Repo,
        root: ctx.store_root.clone(),
    };
    let mut verified_approvals = BTreeMap::new();
    if let Ok(approvals) = decapod_policy::list_approvals(&store) {
        for approval in approvals {
            if approval_is_live(&approval, ctx.now_epoch) {
                verified_approvals.insert(approval.approval_id.clone(), approval);
            }
        }
    }

    let (effective_cfg, _from_accepted_base, cfg_note) =
        resolve_effective_security_project_config(&canonical_root);
    notes.push(cfg_note);

    let mut protected_subpaths = BTreeSet::from([
        ".decapod/config.toml".to_string(),
        ".decapod/governance.json".to_string(),
        ".decapod/OVERRIDE.md".to_string(),
        ".git".to_string(),
    ]);
    for p in &effective_cfg.governance.protected_paths {
        let trimmed = p.trim().trim_start_matches("./");
        if !trimmed.is_empty() {
            protected_subpaths.insert(trimmed.to_string());
        }
    }
    let allowed_write_subpaths: BTreeSet<String> = effective_cfg
        .security
        .allowed_write_subpaths
        .iter()
        .map(|s| s.trim().trim_start_matches("./").to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let allowed_egress_hosts: BTreeSet<String> = effective_cfg
        .security
        .allowed_egress_hosts
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    let accepted_security_profile = effective_cfg.security.enforcement_profile;
    let minimum_boundary_qualification = match accepted_security_profile {
        crate::cli::SecurityEnforcementProfile::OciConfined => {
            Some(BoundaryQualification::ObservedOciIsolation)
        }
        crate::cli::SecurityEnforcementProfile::HostMediated => {
            Some(BoundaryQualification::ObservedHostMediated)
        }
        crate::cli::SecurityEnforcementProfile::Cooperative => None,
    };

    let base_allowed_action_classes = BTreeSet::from([
        ActionClass::ReadOnly,
        ActionClass::WorkspaceWrite,
        ActionClass::ProcessExec,
        ActionClass::VcsMutation,
    ]);

    let delegation_ceiling = if !custody_revoked
        && let Some(task_id) = ctx
            .task_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        match crate::core::effective_grant::resolve_live_delegation_ceiling_for_task(
            &canonical_root,
            &ctx.store_root,
            task_id,
            &ctx.agent_id,
            ctx.now_epoch,
        ) {
            Ok(None) => None,
            Ok(Some(live)) => {
                notes.extend(live.notes.iter().cloned());
                if !live.active {
                    Some(DelegationCeiling {
                        parent_task_id: live.parent_task_id,
                        parent_custody_generation: 0,
                        allowed_action_classes: BTreeSet::new(),
                        allowed_write_subpaths: BTreeSet::new(),
                        denied_write_subpaths: BTreeSet::new(),
                        allowed_egress_hosts: Some(BTreeSet::new()),
                        parent_custody_active: false,
                    })
                } else {
                    let extract_egress_host = |res: &str| -> Option<String> {
                        let trimmed = res.trim();
                        trimmed
                            .strip_prefix("egress:")
                            .or_else(|| trimmed.strip_prefix("host:"))
                            .map(str::trim)
                            .map(str::to_ascii_lowercase)
                            .filter(|h| !h.is_empty())
                    };
                    let denied_egress: BTreeSet<String> = live
                        .denied_resources
                        .iter()
                        .filter_map(|r| extract_egress_host(r))
                        .collect();
                    let ceiling_egress_hosts: BTreeSet<String> = match &live.allowed_resources {
                        Some(resources) => resources
                            .iter()
                            .filter_map(|r| extract_egress_host(r))
                            .filter(|h| {
                                allowed_egress_hosts.contains(h) && !denied_egress.contains(h)
                            })
                            .collect(),
                        None => allowed_egress_hosts
                            .iter()
                            .filter(|h| !denied_egress.contains(*h))
                            .cloned()
                            .collect(),
                    };

                    let mut ceiling_classes = match &live.allowed_operations {
                        Some(ops) => {
                            let mut mapped = BTreeSet::new();
                            for op in ops {
                                if let Some(cls) = map_delegated_operation_to_action_class(op)
                                    && (base_allowed_action_classes.contains(&cls)
                                        || (cls == ActionClass::NetworkEgress
                                            && !ceiling_egress_hosts.is_empty()))
                                {
                                    mapped.insert(cls);
                                }
                            }
                            mapped
                        }
                        None => base_allowed_action_classes.clone(),
                    };
                    for denied_op in &live.denied_operations {
                        if let Some(cls) = map_delegated_operation_to_action_class(denied_op) {
                            ceiling_classes.remove(&cls);
                        }
                    }

                    let ceiling_write_subpaths = match &live.allowances {
                        crate::core::effective_grant::ScopeAllowanceSet::Unconstrained => {
                            allowed_write_subpaths.clone()
                        }
                        crate::core::effective_grant::ScopeAllowanceSet::Restricted(pats) => {
                            if pats.is_empty() {
                                ceiling_classes.remove(&ActionClass::WorkspaceWrite);
                                BTreeSet::new()
                            } else {
                                pats.iter()
                                    .map(
                                        crate::core::effective_grant::PathPattern::canonical_string,
                                    )
                                    .collect()
                            }
                        }
                    };
                    let ceiling_denied_subpaths: BTreeSet<String> = live
                        .denials
                        .iter()
                        .map(crate::core::effective_grant::PathPattern::canonical_string)
                        .collect();

                    Some(DelegationCeiling {
                        parent_task_id: live.parent_task_id,
                        parent_custody_generation: active_custody_generation,
                        allowed_action_classes: ceiling_classes,
                        allowed_write_subpaths: ceiling_write_subpaths,
                        denied_write_subpaths: ceiling_denied_subpaths,
                        allowed_egress_hosts: Some(ceiling_egress_hosts),
                        parent_custody_active: true,
                    })
                }
            }
            Err(err) => {
                notes.push(format!(
                    "live delegation ceiling resolution failed closed for task '{task_id}': {err}"
                ));
                Some(DelegationCeiling {
                    parent_task_id: task_id.to_string(),
                    parent_custody_generation: 0,
                    allowed_action_classes: BTreeSet::new(),
                    allowed_write_subpaths: BTreeSet::new(),
                    denied_write_subpaths: BTreeSet::new(),
                    allowed_egress_hosts: Some(BTreeSet::new()),
                    parent_custody_active: false,
                })
            }
        }
    } else {
        None
    };

    let policy = BoundaryPolicy {
        policy_version: format!("decapod-kernel-policy-{}", env!("CARGO_PKG_VERSION")),
        org_id,
        repo_id,
        trusted_workspace_root: canonical_root.clone(),
        allowed_write_subpaths,
        protected_subpaths,
        allowed_action_classes: base_allowed_action_classes,
        approval_required_classes: BTreeSet::new(),
        allowed_egress_hosts,
        active_principal_id: ctx.agent_id.clone(),
        active_session_id,
        active_worktree_id: worktree_id,
        active_custody_generation,
        custody_revoked,
        accepted_intent_revision,
        accepted_obligation_revision,
        authoritative_now_epoch: ctx.now_epoch,
        admission_ttl_secs: default_admission_ttl_secs(),
        require_mandatory_enforcement: true,
        forge_protection_enforced: effective_cfg.security.require_forge_protection,
        delegation_ceiling,
        policy_source_is_agent_editable: false,
    };

    Ok(KernelPolicyDerivation {
        policy,
        canonical_root,
        is_protected_branch,
        in_container,
        verified_approvals,
        accepted_security_profile,
        minimum_boundary_qualification,
        accepted_oci_image: effective_cfg.security.oci_image.clone(),
        notes,
    })
}

fn canonicalize_request_paths_for_persistence(
    request: &ActionAdmissionRequest,
    canonical_root: &Path,
) -> (PathBuf, Vec<String>) {
    let raw_cwd = if request.requested_cwd.is_absolute() {
        request.requested_cwd.clone()
    } else {
        canonical_root.join(&request.requested_cwd)
    };
    let (canonical_cwd, _) = resolve_canonical_with_symlink_check(&raw_cwd, canonical_root);
    let canonical_targets = request
        .target_resources
        .iter()
        .map(|raw_target| {
            if request.action_class.requires_workspace_path_confinement() {
                let candidate = if Path::new(raw_target).is_absolute() {
                    PathBuf::from(raw_target)
                } else {
                    canonical_cwd.join(raw_target)
                };
                let (resolved, _) =
                    resolve_canonical_with_symlink_check(&candidate, canonical_root);
                resolved
                    .strip_prefix(canonical_root)
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default()
            } else {
                raw_target.trim().to_string()
            }
        })
        .collect();
    (canonical_cwd, canonical_targets)
}

/// Authoritative kernel-derived pre-action admission backed by Decapod's existing
/// session, `decapod.db::tasks` lease, `decapod.db::approvals`, and durable daemonless
/// `decapod.db::request_dedupe` replay ledger through `DbBroker`.
pub fn admit_action_authoritative(
    ctx: &KernelCustodyContext,
    request: &ActionAdmissionRequest,
    ambient_env: &BTreeMap<String, String>,
) -> Result<ActionAdmissionDecision, DecapodError> {
    admit_action_authoritative_with_spec_and_assignment(ctx, None, request, ambient_env, None)
}

pub(crate) fn admit_with_assignment(
    ctx: &KernelCustodyContext,
    assignment: Option<&SignedAssignment>,
    request: &ActionAdmissionRequest,
    ambient_env: &BTreeMap<String, String>,
) -> Result<ActionAdmissionDecision, DecapodError> {
    admit_action_authoritative_with_spec_and_assignment(ctx, assignment, request, ambient_env, None)
}

/// Repository-relative path of the accepted project configuration.
pub(crate) const PROJECT_CONFIG_REL: &str = ".decapod/config.toml";

/// Decide whether a kernel-built workspace write of `.decapod/config.toml` is a
/// kernel-verified non-weakening `repo.pr-readiness.v1` proof reconciliation
/// (#2594). Returns the verification summary when the exemption applies.
///
/// The exemption is only reachable from in-process kernel callers that hold the
/// exact [`ConfinedExecutionSpec`] whose digest the request binds; RPC
/// `action.admit` callers supply only a digest and can never reach it. Owners
/// who explicitly list `.decapod/config.toml` in `[governance].protected_paths`
/// keep the scoped-approval requirement.
fn kernel_verified_config_reconciliation(
    canonical_root: &Path,
    request: &ActionAdmissionRequest,
    spec: Option<&ConfinedExecutionSpec>,
) -> Result<Option<String>, String> {
    let Some(ConfinedExecutionSpec::WorkspaceWriteFile {
        target_rel,
        content_utf8,
    }) = spec
    else {
        return Ok(None);
    };
    let normalized = |raw: &str| raw.trim().trim_start_matches("./").replace('\\', "/");
    if request.action_class != ActionClass::WorkspaceWrite
        || normalized(target_rel) != PROJECT_CONFIG_REL
        || request.target_resources.len() != 1
        || normalized(&request.target_resources[0]) != PROJECT_CONFIG_REL
        || compute_execution_spec_digest(spec.expect("spec checked above"))
            != request.normalized_argument_digest
    {
        return Ok(None);
    }
    let (effective_cfg, from_accepted_base, _) =
        resolve_effective_security_project_config(canonical_root);
    if !from_accepted_base {
        return Err("accepted base .decapod/config.toml could not be resolved".to_string());
    }
    if effective_cfg
        .governance
        .protected_paths
        .iter()
        .any(|p| p.trim().trim_start_matches("./") == PROJECT_CONFIG_REL)
    {
        return Err(
            "owner explicitly lists .decapod/config.toml in [governance].protected_paths"
                .to_string(),
        );
    }
    let branch = crate::core::workspace::resolve_base_branch(canonical_root, None);
    let base_ref = crate::core::workspace::base_ref_for_branch(canonical_root, &branch)
        .ok_or_else(|| format!("accepted base ref for '{branch}' is unavailable"))?;
    let base_sha = crate::core::repository_profile::transition_approval::git_rev_text(
        canonical_root,
        &["rev-parse", "--verify", &format!("{base_ref}^{{commit}}")],
    )
    .map_err(|_| format!("accepted base commit for '{base_ref}' is unavailable"))?;
    let accepted = crate::core::repository_profile::transition_approval::git_object(
        canonical_root,
        &["show", &format!("{base_sha}:{PROJECT_CONFIG_REL}")],
    )
    .map_err(|_| format!("accepted {PROJECT_CONFIG_REL} is unavailable at {base_sha}"))?;
    crate::core::repository_profile::verify_non_weakening_proof_reconciliation_at_base(
        &accepted,
        content_utf8.as_bytes(),
        Some((canonical_root, &base_sha)),
    )
    .map(Some)
}

/// Authoritative admission with the optional exact execution spec held by an
/// in-process kernel caller (see [`kernel_verified_config_reconciliation`]).
pub(crate) fn admit_action_authoritative_with_spec(
    ctx: &KernelCustodyContext,
    request: &ActionAdmissionRequest,
    ambient_env: &BTreeMap<String, String>,
    spec: Option<&ConfinedExecutionSpec>,
) -> Result<ActionAdmissionDecision, DecapodError> {
    admit_action_authoritative_with_spec_and_assignment(ctx, None, request, ambient_env, spec)
}

fn admit_action_authoritative_with_spec_and_assignment(
    ctx: &KernelCustodyContext,
    assignment: Option<&SignedAssignment>,
    request: &ActionAdmissionRequest,
    ambient_env: &BTreeMap<String, String>,
    spec: Option<&ConfinedExecutionSpec>,
) -> Result<ActionAdmissionDecision, DecapodError> {
    let mut derived = derive_kernel_boundary_policy(ctx)?;
    match kernel_verified_config_reconciliation(&derived.canonical_root, request, spec) {
        Ok(Some(summary)) => {
            derived.policy.protected_subpaths.remove(PROJECT_CONFIG_REL);
            derived.notes.push(format!(
                "PROOF_RECONCILIATION_KERNEL_VERIFIED: {summary}; protected-path approval not required for this exact content digest (#2594)"
            ));
        }
        Ok(None) => {}
        Err(reason) => derived.notes.push(format!(
            "PROOF_RECONCILIATION_NOT_KERNEL_ADMISSIBLE: {reason}; the protected-path approval requirement stands"
        )),
    }
    let mut notes = derived.notes.clone();

    // Neutralize any caller-supplied operator override that is not backed by a real live,
    // expiring, scope-bound, target-fingerprinted approval record in `decapod.db::approvals`.
    let mut effective_request = request.clone();
    let (canonical_cwd, canonical_targets) =
        canonicalize_request_paths_for_persistence(&effective_request, &derived.canonical_root);
    let assignment = assignment
        .map(|signed| signed.bind(ctx, &derived.policy, &effective_request, &canonical_targets))
        .transpose()?;
    if let Some(ov) = effective_request.operator_override.as_mut() {
        let backed_by_db = derived
            .verified_approvals
            .get(&ov.override_id)
            .and_then(|approval| {
                let actor_ok = approval.actor == ov.operator_principal_id;
                let scope_ok = approval.scope == derived.policy.active_worktree_id
                    || approval.scope == "global";
                let expiry_opt = approval_expiry_epoch(approval).filter(|&exp| exp > ctx.now_epoch);
                let targets_ok = !canonical_targets.is_empty()
                    && canonical_targets.iter().all(|target| {
                        approval.action_id
                            == decapod_policy::derive_fingerprint(
                                effective_request.action_class.as_str(),
                                Some(target.as_str()),
                                &approval.scope,
                            )
                    });
                if actor_ok && scope_ok && targets_ok {
                    expiry_opt
                } else {
                    None
                }
            });
        if let Some(db_exp) = backed_by_db {
            ov.expires_at_epoch = ov.expires_at_epoch.min(db_exp);
            notes.push(format!(
                "operator_override '{}' verified against live scoped decapod.db::approvals fingerprint (expires_at={db_exp})",
                ov.override_id
            ));
        } else {
            ov.trusted_authority_source = false;
            notes.push(format!(
                "caller operator_override '{}' not backed by live target-fingerprinted expiring decapod.db::approvals; marked untrusted",
                ov.override_id
            ));
        }
    }

    let effective_mode = effective_request
        .host_profile
        .effective_mode(effective_request.action_class);
    let boundary_qual = if !effective_request.host_profile.hook_active
        || !effective_request.host_profile.hook_integrity_verified
    {
        BoundaryQualification::UnmediatedBypass
    } else if effective_request.host_profile.agent_can_disable_or_replace {
        BoundaryQualification::CooperativeAdapterOnly
    } else if effective_request.host_profile.profile_id == "oci_container_mediated_wrapper" {
        if derived.in_container || container_runtime::container_runtime_available() {
            BoundaryQualification::ObservedOciIsolation
        } else {
            BoundaryQualification::SimulatedProfile
        }
    } else if effective_request.host_profile.profile_id == "host_mediated_workspace_wrapper" {
        BoundaryQualification::ObservedHostMediated
    } else {
        BoundaryQualification::SimulatedProfile
    };

    // Refuse protected-branch governed mutations in authoritative kernel mode.
    if derived.is_protected_branch
        && effective_request
            .action_class
            .is_governed_mutation_or_egress()
    {
        let mut denied = ActionAdmissionDecision {
            schema_version: ACTION_ADMISSION_DECISION_SCHEMA.to_string(),
            operation_id: effective_request.operation_id.clone(),
            verdict: AdmissionVerdict::Deny,
            cause: AdmissionCauseCode::ActionClassDenied,
            reason: "authoritative governed mutation refused on protected branch; execute inside an isolated worktree branch"
                .to_string(),
            policy_version: derived.policy.policy_version.clone(),
            effective_enforcement_mode: effective_mode,
            admitted_digest: None,
            expires_at_epoch: None,
            custody_generation: effective_request.custody_generation,
            intent_revision: effective_request.intent_revision.clone(),
            obligation_revision: effective_request.obligation_revision.clone(),
            override_applied: None,
            downgrade_flags_detected: Vec::new(),
            corrective_next_action:
                "Create or enter an isolated Decapod worktree branch via `decapod workspace ensure`."
                    .to_string(),
            is_completion_proof: false,
            provenance: AdmissionProvenance {
                policy_provenance: ProvenanceSource::KernelDerived,
                custody_provenance: ProvenanceSource::KernelDerived,
                replay_state_provenance: ProvenanceSource::KernelDerived,
                decision_provenance: ProvenanceSource::KernelDerived,
                observation_provenance: ProvenanceSource::MissingOrUnverified,
                boundary_qualification: boundary_qual,
                authoritative: true,
                simulated_profile: false,
                qualification_notes: notes,
            },
        };
        denied
            .provenance
            .qualification_notes
            .push("protected branch isolation enforced by kernel".to_string());
        return Ok(denied);
    }

    // Refuse claiming OCI container profile when no OCI runtime exists on host.
    if effective_request.host_profile.profile_id == "oci_container_mediated_wrapper"
        && boundary_qual == BoundaryQualification::SimulatedProfile
    {
        notes.push(
            "oci_container_mediated_wrapper requested without an operational podman/docker runtime"
                .to_string(),
        );
        return Ok(ActionAdmissionDecision {
            schema_version: ACTION_ADMISSION_DECISION_SCHEMA.to_string(),
            operation_id: effective_request.operation_id.clone(),
            verdict: AdmissionVerdict::UnsupportedEnforcement,
            cause: AdmissionCauseCode::EnforcementModeUnsupported,
            reason: "oci_container_mediated_wrapper requires an operational OCI runtime on this host"
                .to_string(),
            policy_version: derived.policy.policy_version.clone(),
            effective_enforcement_mode: EnforcementMode::Unsupported,
            admitted_digest: None,
            expires_at_epoch: None,
            custody_generation: effective_request.custody_generation,
            intent_revision: effective_request.intent_revision.clone(),
            obligation_revision: effective_request.obligation_revision.clone(),
            override_applied: None,
            downgrade_flags_detected: Vec::new(),
            corrective_next_action:
                "Run inside a host with podman/docker or use host_mediated_workspace_wrapper explicitly."
                    .to_string(),
            is_completion_proof: false,
            provenance: AdmissionProvenance {
                policy_provenance: ProvenanceSource::KernelDerived,
                custody_provenance: ProvenanceSource::KernelDerived,
                replay_state_provenance: ProvenanceSource::KernelDerived,
                decision_provenance: ProvenanceSource::KernelDerived,
                observation_provenance: ProvenanceSource::MissingOrUnverified,
                boundary_qualification: BoundaryQualification::SimulatedProfile,
                authoritative: true,
                simulated_profile: false,
                qualification_notes: notes,
            },
        });
    }

    // Refuse unrecognized custom host profile claiming Enforced in authoritative mode.
    if effective_mode == EnforcementMode::Enforced
        && boundary_qual == BoundaryQualification::SimulatedProfile
    {
        notes.push(format!(
            "unrecognized host profile '{}' cannot claim authoritative enforced isolation",
            effective_request.host_profile.profile_id
        ));
        return Ok(ActionAdmissionDecision {
            schema_version: ACTION_ADMISSION_DECISION_SCHEMA.to_string(),
            operation_id: effective_request.operation_id.clone(),
            verdict: AdmissionVerdict::UnsupportedEnforcement,
            cause: AdmissionCauseCode::EnforcementModeUnsupported,
            reason: format!(
                "unrecognized host profile '{}' is not an independently qualified enforcement boundary",
                effective_request.host_profile.profile_id
            ),
            policy_version: derived.policy.policy_version.clone(),
            effective_enforcement_mode: EnforcementMode::Unsupported,
            admitted_digest: None,
            expires_at_epoch: None,
            custody_generation: effective_request.custody_generation,
            intent_revision: effective_request.intent_revision.clone(),
            obligation_revision: effective_request.obligation_revision.clone(),
            override_applied: None,
            downgrade_flags_detected: Vec::new(),
            corrective_next_action:
                "Use oci_container_mediated_wrapper (with OCI evidence) or host_mediated_workspace_wrapper."
                    .to_string(),
            is_completion_proof: false,
            provenance: AdmissionProvenance {
                policy_provenance: ProvenanceSource::KernelDerived,
                custody_provenance: ProvenanceSource::KernelDerived,
                replay_state_provenance: ProvenanceSource::KernelDerived,
                decision_provenance: ProvenanceSource::KernelDerived,
                observation_provenance: ProvenanceSource::MissingOrUnverified,
                boundary_qualification: BoundaryQualification::SimulatedProfile,
                authoritative: true,
                simulated_profile: false,
                qualification_notes: notes,
            },
        });
    }

    // Refuse silent profile downgrade below accepted repository security policy (#2145).
    if effective_request
        .action_class
        .is_governed_mutation_or_egress()
        && let Some(min_qual) = derived.minimum_boundary_qualification
    {
        let meets_minimum = match min_qual {
            BoundaryQualification::ObservedOciIsolation => {
                boundary_qual == BoundaryQualification::ObservedOciIsolation
            }
            BoundaryQualification::ObservedHostMediated => matches!(
                boundary_qual,
                BoundaryQualification::ObservedOciIsolation
                    | BoundaryQualification::ObservedHostMediated
            ),
            _ => true,
        };
        if !meets_minimum {
            notes.push(format!(
                "accepted security profile '{}' requires minimum boundary qualification '{}', refusing weaker '{}'",
                derived.accepted_security_profile.as_str(),
                min_qual.as_str(),
                boundary_qual.as_str()
            ));
            return Ok(ActionAdmissionDecision {
                schema_version: ACTION_ADMISSION_DECISION_SCHEMA.to_string(),
                operation_id: effective_request.operation_id.clone(),
                verdict: AdmissionVerdict::UnsupportedEnforcement,
                cause: AdmissionCauseCode::EnforcementModeUnsupported,
                reason: format!(
                    "accepted security profile '{}' requires '{}' enforcement and refuses silent downgrade to '{}' (profile '{}')",
                    derived.accepted_security_profile.as_str(),
                    min_qual.as_str(),
                    boundary_qual.as_str(),
                    effective_request.host_profile.profile_id
                ),
                policy_version: derived.policy.policy_version.clone(),
                effective_enforcement_mode: EnforcementMode::Unsupported,
                admitted_digest: None,
                expires_at_epoch: None,
                custody_generation: effective_request.custody_generation,
                intent_revision: effective_request.intent_revision.clone(),
                obligation_revision: effective_request.obligation_revision.clone(),
                override_applied: None,
                downgrade_flags_detected: Vec::new(),
                corrective_next_action: format!(
                    "Execute through an independently qualified '{}' boundary matching accepted [security] policy.",
                    min_qual.as_str()
                ),
                is_completion_proof: false,
                provenance: AdmissionProvenance {
                    policy_provenance: ProvenanceSource::KernelDerived,
                    custody_provenance: ProvenanceSource::KernelDerived,
                    replay_state_provenance: ProvenanceSource::KernelDerived,
                    decision_provenance: ProvenanceSource::KernelDerived,
                    observation_provenance: ProvenanceSource::MissingOrUnverified,
                    boundary_qualification: boundary_qual,
                    authoritative: true,
                    simulated_profile: false,
                    qualification_notes: notes,
                },
            });
        }
    }

    // Load and merge durable worktree-scoped AND task-scoped provenance flow taint (`#2032`, `#2145`) from
    // Plane 4 `HostWitnessStore` (with legacy `decapod.db::request_dedupe` fallback in `local` mode)
    // BEFORE evaluating `admit_action`, so process restart, session rotation, tool renaming,
    // worktree change, or delayed worker handoff cannot silently clear taint.
    let taint_scope_hash = compute_flow_taint_scope_hash(
        &derived.policy.org_id,
        &derived.policy.repo_id,
        &derived.policy.active_worktree_id,
    );
    let taint_key = format!("{ACTION_FLOW_TAINT_DEDUPE_PREFIX}{taint_scope_hash}");
    let task_taint_scope_hash = ctx
        .task_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|tid| {
            compute_flow_taint_scope_hash(&derived.policy.org_id, &derived.policy.repo_id, tid)
        });
    let task_taint_key = task_taint_scope_hash
        .as_ref()
        .map(|h| format!("{ACTION_TASK_FLOW_TAINT_DEDUPE_PREFIX}{h}"));
    let (prior_taint, mut prior_task_taint): (
        Option<DurableFlowTaintRecord>,
        Option<DurableFlowTaintRecord>,
    ) = run_action_store_read(
        &ctx.store_root,
        &ctx.agent_id,
        None,
        "action.taint.read",
        |conn| {
            let raw_wt = witness_read_envelope(
                &ctx.store_root,
                conn,
                WitnessKind::WorktreeFlowTaint,
                &taint_scope_hash,
            )?;
            let raw_task = if let Some(ref th) = task_taint_scope_hash {
                witness_read_envelope(&ctx.store_root, conn, WitnessKind::TaskFlowTaint, th)?
            } else {
                None
            };
            Ok((
                raw_wt.and_then(|s| serde_json::from_str::<DurableFlowTaintRecord>(&s).ok()),
                raw_task.and_then(|s| serde_json::from_str::<DurableFlowTaintRecord>(&s).ok()),
            ))
        },
    )?;

    // Union-merge cross-machine mirrored TaskFlowTaint from sidecar `refs/decapod/taints/*`
    // while keeping WorktreeFlowTaint, nonces, and AuthoringBinding strictly host-local.
    if let Some(ref th) = task_taint_scope_hash
        && crate::core::state_runtime::is_state_store_root(&ctx.store_root)
        && let Ok(sidecar) = crate::core::state_runtime::open_sidecar_for_store(&ctx.store_root)
        && let Ok(Some(mirrored)) = sidecar.read_mirrored_task_flow_taint(th)
    {
        let merged = prior_task_taint.get_or_insert_with(|| DurableFlowTaintRecord {
            schema_version: DURABLE_FLOW_TAINT_SCHEMA.to_string(),
            org_id: derived.policy.org_id.clone(),
            repo_id: derived.policy.repo_id.clone(),
            worktree_id: derived.policy.active_worktree_id.clone(),
            labels: BTreeSet::new(),
            source_operation_ids: Vec::new(),
            updated_at_epoch: mirrored.updated_at_epoch,
        });
        for lbl in mirrored.labels {
            if merged.labels.len() < MAX_LABELS {
                merged.labels.insert(lbl);
            }
        }
        for op_id in mirrored.source_operation_ids {
            if !merged.source_operation_ids.contains(&op_id)
                && merged.source_operation_ids.len() < MAX_LABELS
            {
                merged.source_operation_ids.push(op_id);
            }
        }
        merged.updated_at_epoch = merged.updated_at_epoch.max(mirrored.updated_at_epoch);
    }

    let mut incoming_sensitive_taints: BTreeSet<String> = effective_request
        .taint_labels
        .iter()
        .filter(|l| is_sensitive_taint_label(l))
        .cloned()
        .collect();
    if effective_request.action_class == ActionClass::CredentialAccess {
        incoming_sensitive_taints.insert("credential_material".to_string());
    }

    let mut inherited_labels = BTreeSet::new();
    if let Some(ref existing_taint) = prior_taint {
        inherited_labels.extend(existing_taint.labels.iter().cloned());
    }
    if let Some(ref existing_task_taint) = prior_task_taint {
        inherited_labels.extend(existing_task_taint.labels.iter().cloned());
    }
    if !inherited_labels.is_empty() {
        for label in &inherited_labels {
            effective_request.taint_labels.insert(label.clone());
        }
        notes.push(format!(
            "applied durable flow taint from decapod.db::request_dedupe ({})",
            inherited_labels
                .iter()
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }

    // Evaluate all substantive admission checks against kernel-derived policy.
    let mut transient_ledger = NonceReplayLedger::new();
    let mut decision = admit_action(
        &effective_request,
        &derived.policy,
        &mut transient_ledger,
        ambient_env,
    );
    // #2594: make a refused config reconciliation actionable in one place
    // instead of a bare protected-path denial.
    if decision.verdict == AdmissionVerdict::RequireScopedApproval
        && let Some(note) = derived
            .notes
            .iter()
            .find(|note| note.starts_with("PROOF_RECONCILIATION_NOT_KERNEL_ADMISSIBLE"))
    {
        decision.reason = format!("{}; {note}", decision.reason);
        decision.corrective_next_action = format!(
            "Limit the .decapod/config.toml change to a non-weakening [proof] reconciliation (reorder or add commands, refresh reviewed_sources_digest and reviewed_commands_digest, keep every accepted command, execution and coverage row), or obtain a narrow operator override. {}",
            decision.corrective_next_action
        );
    }

    // Enforce durable daemonless replay protection & persist kernel-issued Allow decisions
    // and durable worktree flow taint atomically in existing `decapod.db::request_dedupe`.
    let scope_hash = compute_durable_nonce_scope_hash(
        &derived.policy.org_id,
        &derived.policy.repo_id,
        &effective_request.principal_id,
        &derived.policy.active_worktree_id,
        &effective_request.nonce,
    );
    let nonce_key = format!("{ACTION_NONCE_DEDUPE_PREFIX}{scope_hash}");
    let intent_ref = if derived.policy.accepted_intent_revision.is_empty() {
        format!("intent:action.admit:{}", effective_request.operation_id)
    } else {
        derived.policy.accepted_intent_revision.clone()
    };

    let persisted_replay = run_action_store_tx(
        &ctx.store_root,
        &ctx.agent_id,
        Some(&intent_ref),
        "action.admit.record",
        |conn| {
            // Persist any newly observed sensitive provenance taint labels (bounded metadata only,
            // never raw secret values) under both worktree and task scopes so subsequent egress
            // cannot evade taint across restarts, worktree changes, or cross-agent handoffs.
            if !incoming_sensitive_taints.is_empty() || !inherited_labels.is_empty() {
                let mut persist_labels = incoming_sensitive_taints.clone();
                persist_labels.extend(inherited_labels.iter().cloned());
                let mut merged_taint = prior_taint.clone().unwrap_or(DurableFlowTaintRecord {
                    schema_version: DURABLE_FLOW_TAINT_SCHEMA.to_string(),
                    org_id: derived.policy.org_id.clone(),
                    repo_id: derived.policy.repo_id.clone(),
                    worktree_id: derived.policy.active_worktree_id.clone(),
                    labels: BTreeSet::new(),
                    source_operation_ids: Vec::new(),
                    updated_at_epoch: ctx.now_epoch,
                });
                for lbl in &persist_labels {
                    if merged_taint.labels.len() < MAX_LABELS {
                        merged_taint.labels.insert(lbl.clone());
                    }
                }
                if !incoming_sensitive_taints.is_empty()
                    && !merged_taint
                        .source_operation_ids
                        .contains(&effective_request.operation_id)
                    && merged_taint.source_operation_ids.len() < MAX_LABELS
                {
                    merged_taint
                        .source_operation_ids
                        .push(effective_request.operation_id.clone());
                }
                merged_taint.updated_at_epoch = ctx.now_epoch;
                let taint_json = serde_json::to_string(&merged_taint).map_err(|e| {
                    DecapodError::ValidationError(format!(
                        "failed to serialize durable flow taint record: {e}"
                    ))
                })?;
                let mut taint_hasher = Sha256::new();
                taint_hasher.update(taint_json.as_bytes());
                let taint_digest = format!("sha256:{:x}", taint_hasher.finalize());
                let now_z = time::now_epoch_z();
                if let Some(conn) = conn {
                    conn.execute(
                        "INSERT OR REPLACE INTO request_dedupe (request_id, payload_hash, status, commit_marker, result_envelope, retry_after_ms_hint, created_at)
                         VALUES (?1, ?2, 'flow_taint', ?3, ?4, NULL, ?5)",
                        crate::core::db::params![
                            &taint_key,
                            &taint_digest,
                            &effective_request.operation_id,
                            &taint_json,
                            &now_z
                        ],
                    )?;
                }
                witness_persist_plane4(
                    &ctx.store_root,
                    WitnessKind::WorktreeFlowTaint,
                    &taint_scope_hash,
                    &taint_digest,
                    "flow_taint",
                    &effective_request.operation_id,
                    &taint_json,
                    &now_z,
                    true,
                )?;
                if let (Some(tk), Some(th)) =
                    (task_taint_key.as_ref(), task_taint_scope_hash.as_ref())
                {
                    let mut merged_task_taint =
                        prior_task_taint.clone().unwrap_or(DurableFlowTaintRecord {
                            schema_version: DURABLE_FLOW_TAINT_SCHEMA.to_string(),
                            org_id: derived.policy.org_id.clone(),
                            repo_id: derived.policy.repo_id.clone(),
                            worktree_id: derived.policy.active_worktree_id.clone(),
                            labels: BTreeSet::new(),
                            source_operation_ids: Vec::new(),
                            updated_at_epoch: ctx.now_epoch,
                        });
                    for lbl in &persist_labels {
                        if merged_task_taint.labels.len() < MAX_LABELS {
                            merged_task_taint.labels.insert(lbl.clone());
                        }
                    }
                    if !incoming_sensitive_taints.is_empty()
                        && !merged_task_taint
                            .source_operation_ids
                            .contains(&effective_request.operation_id)
                        && merged_task_taint.source_operation_ids.len() < MAX_LABELS
                    {
                        merged_task_taint
                            .source_operation_ids
                            .push(effective_request.operation_id.clone());
                    }
                    merged_task_taint.updated_at_epoch = ctx.now_epoch;
                    let task_taint_json =
                        serde_json::to_string(&merged_task_taint).map_err(|e| {
                            DecapodError::ValidationError(format!(
                                "failed to serialize task durable flow taint record: {e}"
                            ))
                        })?;
                    let mut task_hasher = Sha256::new();
                    task_hasher.update(task_taint_json.as_bytes());
                    let task_taint_digest = format!("sha256:{:x}", task_hasher.finalize());
                    if let Some(conn) = conn {
                        conn.execute(
                            "INSERT OR REPLACE INTO request_dedupe (request_id, payload_hash, status, commit_marker, result_envelope, retry_after_ms_hint, created_at)
                             VALUES (?1, ?2, 'flow_taint', ?3, ?4, NULL, ?5)",
                            crate::core::db::params![
                                tk,
                                &task_taint_digest,
                                &effective_request.operation_id,
                                &task_taint_json,
                                &now_z
                            ],
                        )?;
                    }
                    witness_persist_plane4(
                        &ctx.store_root,
                        WitnessKind::TaskFlowTaint,
                        th,
                        &task_taint_digest,
                        "flow_taint",
                        &effective_request.operation_id,
                        &task_taint_json,
                        &now_z,
                        true,
                    )?;
                    // Mirror bounded TaskFlowTaint labels to sidecar `refs/decapod/taints/*`
                    // (monotonic union-merge across machines); never mirror WorktreeFlowTaint,
                    // nonces, or AuthoringBinding.
                    if crate::core::state_runtime::is_state_store_root(&ctx.store_root)
                        && let Ok(sidecar) =
                            crate::core::state_runtime::open_sidecar_for_store(&ctx.store_root)
                    {
                        let mirror_rec = crate::core::state_backend::MirroredTaskFlowTaint {
                            schema_version: DURABLE_FLOW_TAINT_SCHEMA.to_string(),
                            task_scope_hash: th.clone(),
                            org_id: merged_task_taint.org_id.clone(),
                            repo_id: merged_task_taint.repo_id.clone(),
                            labels: merged_task_taint.labels.clone(),
                            source_operation_ids: merged_task_taint.source_operation_ids.clone(),
                            updated_at_epoch: merged_task_taint.updated_at_epoch,
                            plane: crate::core::state_backend::AuthorityPlane::ControlPlane,
                        };
                        let _ = sidecar.mirror_task_flow_taint(&mirror_rec);
                    }
                }
            }

            if witness_exists(
                &ctx.store_root,
                conn,
                WitnessKind::AdmissionNonce,
                &scope_hash,
            )? {
                return Ok(true);
            }

            if decision.verdict == AdmissionVerdict::Allow
                && let Some(admitted_digest) = decision.admitted_digest.clone()
            {
                let baseline_target_hashes =
                    snapshot_workspace_targets(&derived.canonical_root, &canonical_targets)
                        .unwrap_or_default();
                let baseline_git_head = read_git_head_sha(&derived.canonical_root);
                let decision_id = format!("adm_{}", crate::core::ulid::new_ulid());
                let mut record_notes = notes.clone();
                record_notes.push(format!(
                    "nonce durably consumed in decapod.db::request_dedupe ({decision_id})"
                ));
                let mut stored_decision = decision.clone();
                stored_decision.provenance = AdmissionProvenance {
                    policy_provenance: ProvenanceSource::KernelDerived,
                    custody_provenance: ProvenanceSource::KernelDerived,
                    replay_state_provenance: ProvenanceSource::KernelDerived,
                    decision_provenance: ProvenanceSource::KernelDerived,
                    observation_provenance: ProvenanceSource::MissingOrUnverified,
                    boundary_qualification: boundary_qual,
                    authoritative: true,
                    simulated_profile: false,
                    qualification_notes: record_notes,
                };
                let persisted = PersistedAdmissionRecord {
                    schema_version: PERSISTED_ADMISSION_RECORD_SCHEMA.to_string(),
                    decision_id: decision_id.clone(),
                    scope_hash: scope_hash.clone(),
                    nonce: effective_request.nonce.clone(),
                    org_id: derived.policy.org_id.clone(),
                    repo_id: derived.policy.repo_id.clone(),
                    principal_id: effective_request.principal_id.clone(),
                    session_id: derived.policy.active_session_id.clone(),
                    worktree_id: derived.policy.active_worktree_id.clone(),
                    task_id: ctx.task_id.clone(),
                    custody_generation: effective_request.custody_generation,
                    intent_revision: effective_request.intent_revision.clone(),
                    obligation_revision: effective_request.obligation_revision.clone(),
                    operation_id: effective_request.operation_id.clone(),
                    policy_version: derived.policy.policy_version.clone(),
                    action_class: effective_request.action_class,
                    canonical_workspace_root: derived.canonical_root.clone(),
                    canonical_cwd: canonical_cwd.clone(),
                    canonical_targets: canonical_targets.clone(),
                    normalized_argument_digest: effective_request
                        .normalized_argument_digest
                        .clone(),
                    admitted_digest: admitted_digest.clone(),
                    issued_at_epoch: ctx.now_epoch,
                    expires_at_epoch: decision.expires_at_epoch.unwrap_or(ctx.now_epoch),
                    effective_enforcement_mode: decision.effective_enforcement_mode,
                    boundary_qualification: boundary_qual,
                    baseline_target_hashes,
                    baseline_git_head,
                    decision: stored_decision,
                };
                if let Some(bound) = &assignment {
                    let replay_key = bound.replay_key(&derived.policy)?;
                    let now_assign = time::now_epoch_z();
                    if let Some(conn) = conn {
                        let consumed = conn.execute(
                            "INSERT OR IGNORE INTO request_dedupe (request_id,payload_hash,status,commit_marker,result_envelope,created_at)
                             VALUES (?1, ?2, 'assigned', ?3, '{}', ?4)",
                            crate::core::db::params![&replay_key, &admitted_digest, &decision_id, &now_assign],
                        )?;
                        if consumed != 1 {
                            return Err(DecapodError::ValidationError(
                                "ACTION_ASSIGNMENT_REPLAY: repository assignment already consumed"
                                    .into(),
                            ));
                        }
                    } else if witness_exists(
                        &ctx.store_root,
                        None,
                        WitnessKind::AdmissionNonce,
                        &replay_key,
                    )? {
                        return Err(DecapodError::ValidationError(
                            "ACTION_ASSIGNMENT_REPLAY: repository assignment already consumed"
                                .into(),
                        ));
                    }
                    witness_persist_plane4(
                        &ctx.store_root,
                        WitnessKind::AdmissionNonce,
                        &replay_key,
                        &admitted_digest,
                        "assigned",
                        &decision_id,
                        "{}",
                        &now_assign,
                        true,
                    )?;
                }
                let envelope = serde_json::to_string(&StoredAdmission {
                    admission: persisted,
                    assignment,
                })
                .map_err(|e| {
                    DecapodError::ValidationError(format!(
                        "failed to serialize persisted admission record: {e}"
                    ))
                })?;
                let now_z = time::now_epoch_z();
                if let Some(conn) = conn {
                    conn.execute(
                        "INSERT INTO request_dedupe (request_id, payload_hash, status, commit_marker, result_envelope, retry_after_ms_hint, created_at)
                         VALUES (?1, ?2, 'admitted', ?3, ?4, NULL, ?5)",
                        crate::core::db::params![&nonce_key, &admitted_digest, &decision_id, &envelope, &now_z],
                    )?;
                    let decision_key = format!("{ACTION_DECISION_DEDUPE_PREFIX}{admitted_digest}");
                    conn.execute(
                        "INSERT OR IGNORE INTO request_dedupe (request_id, payload_hash, status, commit_marker, result_envelope, retry_after_ms_hint, created_at)
                         VALUES (?1, ?2, 'admitted_decision', ?3, ?4, NULL, ?5)",
                        crate::core::db::params![&decision_key, &admitted_digest, &decision_id, &envelope, &now_z],
                    )?;
                }
                witness_persist_plane4(
                    &ctx.store_root,
                    WitnessKind::AdmissionNonce,
                    &scope_hash,
                    &admitted_digest,
                    "admitted",
                    &decision_id,
                    &envelope,
                    &now_z,
                    false,
                )?;
                witness_persist_plane4(
                    &ctx.store_root,
                    WitnessKind::AdmissionDecision,
                    &admitted_digest,
                    &admitted_digest,
                    "admitted_decision",
                    &decision_id,
                    &envelope,
                    &now_z,
                    false,
                )?;
            } else if decision.verdict == AdmissionVerdict::Deny {
                // Persist kernel-issued denial with pre-denial baseline hashes under a dedicated
                // denial key so authoritative post-denial reconciliation can verify witnessed
                // non-effect vs absent evidence vs post-denial breach (#2145) without disturbing
                // Allow nonce replay semantics.
                let baseline_target_hashes =
                    snapshot_workspace_targets(&derived.canonical_root, &canonical_targets)
                        .unwrap_or_default();
                let baseline_git_head = read_git_head_sha(&derived.canonical_root);
                let decision_id = format!("den_{}", crate::core::ulid::new_ulid());
                let mut record_notes = notes.clone();
                record_notes.push(format!(
                    "kernel denial recorded with pre-denial baseline in decapod.db::request_dedupe ({decision_id})"
                ));
                let mut stored_decision = decision.clone();
                stored_decision.provenance = AdmissionProvenance {
                    policy_provenance: ProvenanceSource::KernelDerived,
                    custody_provenance: ProvenanceSource::KernelDerived,
                    replay_state_provenance: ProvenanceSource::KernelDerived,
                    decision_provenance: ProvenanceSource::KernelDerived,
                    observation_provenance: ProvenanceSource::MissingOrUnverified,
                    boundary_qualification: boundary_qual,
                    authoritative: true,
                    simulated_profile: false,
                    qualification_notes: record_notes,
                };
                let persisted_denial = PersistedAdmissionRecord {
                    schema_version: PERSISTED_ADMISSION_RECORD_SCHEMA.to_string(),
                    decision_id: decision_id.clone(),
                    scope_hash: scope_hash.clone(),
                    nonce: effective_request.nonce.clone(),
                    org_id: derived.policy.org_id.clone(),
                    repo_id: derived.policy.repo_id.clone(),
                    principal_id: effective_request.principal_id.clone(),
                    session_id: derived.policy.active_session_id.clone(),
                    worktree_id: derived.policy.active_worktree_id.clone(),
                    task_id: ctx.task_id.clone(),
                    custody_generation: effective_request.custody_generation,
                    intent_revision: effective_request.intent_revision.clone(),
                    obligation_revision: effective_request.obligation_revision.clone(),
                    operation_id: effective_request.operation_id.clone(),
                    policy_version: derived.policy.policy_version.clone(),
                    action_class: effective_request.action_class,
                    canonical_workspace_root: derived.canonical_root.clone(),
                    canonical_cwd: canonical_cwd.clone(),
                    canonical_targets: canonical_targets.clone(),
                    normalized_argument_digest: effective_request
                        .normalized_argument_digest
                        .clone(),
                    admitted_digest: String::new(),
                    issued_at_epoch: ctx.now_epoch,
                    expires_at_epoch: ctx.now_epoch,
                    effective_enforcement_mode: decision.effective_enforcement_mode,
                    boundary_qualification: boundary_qual,
                    baseline_target_hashes,
                    baseline_git_head,
                    decision: stored_decision,
                };
                let envelope = serde_json::to_string(&persisted_denial).map_err(|e| {
                    DecapodError::ValidationError(format!(
                        "failed to serialize persisted denial record: {e}"
                    ))
                })?;
                let denial_key = format!("{ACTION_DENIAL_DEDUPE_PREFIX}{scope_hash}");
                let now_z = time::now_epoch_z();
                if let Some(conn) = conn {
                    conn.execute(
                        "INSERT OR REPLACE INTO request_dedupe (request_id, payload_hash, status, commit_marker, result_envelope, retry_after_ms_hint, created_at)
                         VALUES (?1, ?2, 'denied', ?3, ?4, NULL, ?5)",
                        crate::core::db::params![&denial_key, &scope_hash, &decision_id, &envelope, &now_z],
                    )?;
                }
                witness_persist_plane4(
                    &ctx.store_root,
                    WitnessKind::AdmissionDenial,
                    &scope_hash,
                    &scope_hash,
                    "denied",
                    &decision_id,
                    &envelope,
                    &now_z,
                    true,
                )?;
            }
            Ok(false)
        },
    )?;

    if persisted_replay {
        notes.push(
            "durable replay detected across daemonless invocations via decapod.db::request_dedupe"
                .to_string(),
        );
        decision.verdict = AdmissionVerdict::Deny;
        decision.cause = AdmissionCauseCode::NonceReplayed;
        decision.reason = format!(
            "admission nonce '{}' was already durably consumed in decapod.db::request_dedupe",
            effective_request.nonce
        );
        decision.admitted_digest = None;
        decision.expires_at_epoch = None;
        decision.corrective_next_action =
            "Generate a fresh single-use nonce for each distinct action admission request."
                .to_string();
    } else if decision.verdict == AdmissionVerdict::Allow {
        notes.push(
            "nonce durably consumed and decision persisted in decapod.db::request_dedupe"
                .to_string(),
        );
    }

    decision.provenance = AdmissionProvenance {
        policy_provenance: ProvenanceSource::KernelDerived,
        custody_provenance: ProvenanceSource::KernelDerived,
        replay_state_provenance: ProvenanceSource::KernelDerived,
        decision_provenance: ProvenanceSource::KernelDerived,
        observation_provenance: ProvenanceSource::MissingOrUnverified,
        boundary_qualification: boundary_qual,
        authoritative: true,
        simulated_profile: false,
        qualification_notes: notes,
    };

    Ok(decision)
}

/// Independently inspect a real OCI container via `podman inspect` / `docker inspect`
/// to verify isolation flags, mount confinement, labels, and exit code directly from
/// the container runtime rather than caller-supplied JSON.
pub fn inspect_oci_container_boundary(
    runtime: &str,
    container_id: &str,
    canonical_root: &Path,
    expected_labels: &BTreeMap<String, String>,
    require_network_none: bool,
) -> Result<InspectedOciContainer, String> {
    if !matches!(runtime.trim(), "podman" | "docker") {
        return Err(format!("unsupported OCI runtime '{runtime}'"));
    }
    if container_id.trim().is_empty() {
        return Err("empty container_id".to_string());
    }
    let output = Command::new(runtime.trim())
        .args(["inspect", container_id.trim()])
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(|e| format!("failed to run `{runtime} inspect`: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "`{runtime} inspect` failed for container '{}': {}",
            container_id.trim(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let parsed: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("invalid `{runtime} inspect` JSON: {e}"))?;
    let entry = parsed
        .as_array()
        .and_then(|arr| arr.first())
        .ok_or_else(|| format!("`{runtime} inspect` returned empty array"))?;

    let actual_id = entry["Id"].as_str().unwrap_or_default().trim().to_string();
    if actual_id.is_empty() || !actual_id.starts_with(container_id.trim()) {
        return Err("inspected OCI container Id does not match launched container_id".to_string());
    }
    let running = entry["State"]["Running"].as_bool().unwrap_or(true);
    if running {
        return Err("inspected OCI container is still running".to_string());
    }
    let exit_code = entry["State"]["ExitCode"].as_i64().unwrap_or(-1) as i32;
    let started_at = entry["State"]["StartedAt"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let finished_at = entry["State"]["FinishedAt"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let image_id = entry["Image"].as_str().unwrap_or_default().to_string();

    let host_config = &entry["HostConfig"];
    let network_mode = host_config["NetworkMode"].as_str().unwrap_or_default();
    let network_none_verified = !require_network_none || network_mode == "none";

    let cap_add_empty = host_config["CapAdd"]
        .as_array()
        .is_none_or(|arr| arr.is_empty());
    let cap_drop_set: BTreeSet<String> = host_config["CapDrop"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_ascii_uppercase()))
                .collect()
        })
        .unwrap_or_default();
    let required_expanded_caps = [
        "CAP_CHOWN",
        "CAP_DAC_OVERRIDE",
        "CAP_FOWNER",
        "CAP_KILL",
        "CAP_NET_BIND_SERVICE",
        "CAP_SETGID",
        "CAP_SETUID",
        "CAP_SYS_CHROOT",
    ];
    let cap_drop_all_verified = cap_add_empty
        && (cap_drop_set.contains("ALL")
            || required_expanded_caps
                .iter()
                .all(|cap| cap_drop_set.contains(*cap)));

    let readonly_rootfs_verified = host_config["ReadonlyRootfs"].as_bool().unwrap_or(false);

    let mounts = entry["Mounts"].as_array();
    let mut bind_count = 0usize;
    let mut mounts_confined_verified = true;
    if let Some(mounts_arr) = mounts {
        for m in mounts_arr {
            let mtype = m["Type"].as_str().unwrap_or_default();
            if mtype == "bind" {
                bind_count += 1;
                let src_raw = m["Source"].as_str().unwrap_or_default();
                let canonical_src = fs::canonicalize(src_raw)
                    .unwrap_or_else(|_| lexical_normalize(Path::new(src_raw)));
                if !canonical_src.starts_with(canonical_root) {
                    mounts_confined_verified = false;
                }
            }
        }
    }
    if bind_count == 0 {
        mounts_confined_verified = false;
    }

    let labels_obj = entry["Config"]["Labels"].as_object();
    let labels_verified = expected_labels.iter().all(|(k, v)| {
        labels_obj
            .and_then(|obj| obj.get(k))
            .and_then(|val| val.as_str())
            == Some(v.as_str())
    });

    Ok(InspectedOciContainer {
        runtime: runtime.trim().to_string(),
        container_id: actual_id,
        image_id,
        exit_code,
        network_none_verified,
        cap_drop_all_verified,
        readonly_rootfs_verified,
        mounts_confined_verified,
        labels_verified,
        started_at,
        finished_at,
    })
}

/// Verify that a kernel-persisted [`KernelExecutionWitness`] causally establishes execution
/// through the claimed isolation boundary before `action.reconcile` may grant `governed_ready`.
///
/// A runtime being available, caller-supplied isolation metadata, and filesystem changes
/// alone can never satisfy this check without a matching kernel-recorded witness.
#[allow(clippy::too_many_arguments)]
pub fn require_causal_execution_witness(
    witness_opt: Option<&KernelExecutionWitness>,
    persisted: &PersistedAdmissionRecord,
    live_policy: &BoundaryPolicy,
    obs: &ActionEffectObservation,
    oci_evidence: Option<&OciBoundaryEvidence>,
    live_readback: &KernelWorkspaceEffectReadback,
) -> Result<BoundaryQualification, (ReconciliationStatus, String)> {
    let Some(witness) = witness_opt else {
        return Err((
            ReconciliationStatus::UnverifiedProvenance,
            "missing kernel-persisted execution witness in decapod.db::request_dedupe; caller-supplied isolation metadata and filesystem changes alone cannot prove causal execution through the claimed boundary".to_string(),
        ));
    };

    if witness.admitted_digest != persisted.admitted_digest
        || witness.operation_id != persisted.operation_id
        || witness.operation_id != obs.executed_action.operation_id
        || witness.principal_id != live_policy.active_principal_id
        || witness.session_id != live_policy.active_session_id
        || witness.worktree_id != live_policy.active_worktree_id
        || witness.canonical_workspace_root != persisted.canonical_workspace_root
    {
        return Err((
            ReconciliationStatus::UnverifiedProvenance,
            "kernel execution witness identity does not match the admitted operation, workspace, or active session"
                .to_string(),
        ));
    }

    if witness.custody_generation != live_policy.active_custody_generation {
        return Err((
            ReconciliationStatus::StaleOrExpiredCustody,
            "kernel execution witness custody generation is stale relative to live lease custody"
                .to_string(),
        ));
    }

    if witness.exit_code != 0 {
        return Err((
            ReconciliationStatus::MissingOrUnobservedEffect,
            format!(
                "kernel execution witness recorded non-zero exit code {}",
                witness.exit_code
            ),
        ));
    }

    if witness.pre_launch_target_hashes != persisted.baseline_target_hashes {
        return Err((
            ReconciliationStatus::PostAdmissionMutation,
            "workspace target hashes drifted between admission and confined execution launch"
                .to_string(),
        ));
    }

    if live_readback.effect_digest != witness.post_effect_digest
        || live_readback.target_hashes != witness.post_exec_target_hashes
    {
        return Err((
            ReconciliationStatus::PostAdmissionMutation,
            "workspace files changed after confined execution exited (unmediated post-execution tampering detected)"
                .to_string(),
        ));
    }

    let mut expected_wh = Sha256::new();
    expected_wh.update(b"decapod.kernel-execution-witness.v1\n");
    expected_wh.update(witness.witness_id.as_bytes());
    expected_wh.update(b"\n");
    expected_wh.update(witness.admitted_digest.as_bytes());
    expected_wh.update(b"\n");
    expected_wh.update(witness.post_effect_digest.as_bytes());
    expected_wh.update(b"\n");
    expected_wh.update(witness.exit_code.to_string().as_bytes());
    if let Some(ref cid) = witness.oci_container_id {
        expected_wh.update(b"\n");
        expected_wh.update(cid.as_bytes());
    }
    let expected_witness_digest = format!("sha256:{:x}", expected_wh.finalize());
    if witness.witness_digest != expected_witness_digest
        || witness.boundary_qualification != persisted.boundary_qualification
    {
        return Err((
            ReconciliationStatus::UnverifiedProvenance,
            "kernel execution witness digest or boundary qualification is invalid or inconsistent with the admitted record"
                .to_string(),
        ));
    }

    let profile_id = obs.executed_action.executed_via_profile.profile_id.as_str();
    match profile_id {
        "oci_container_mediated_wrapper" => {
            if witness.boundary_qualification != BoundaryQualification::ObservedOciIsolation
                || witness
                    .oci_container_id
                    .as_deref()
                    .is_none_or(|cid| cid.trim().is_empty())
                || !witness.oci_network_none_verified
                || !witness.oci_cap_drop_all_verified
                || !witness.oci_readonly_rootfs_verified
                || !witness.oci_mounts_confined_verified
                || !witness.oci_labels_verified
            {
                return Err((
                    ReconciliationStatus::UnverifiedProvenance,
                    "oci_container_mediated_wrapper requires a kernel-inspected OCI execution witness verifying --network=none, --cap-drop=ALL, --read-only, canonical mounts, and admission labels"
                        .to_string(),
                ));
            }
            if let Some(ev) = oci_evidence {
                if let Err(err) = verify_oci_boundary_evidence(
                    ev,
                    &persisted.canonical_workspace_root,
                    &live_readback.effect_digest,
                    persisted.action_class,
                ) {
                    return Err((
                        ReconciliationStatus::UnverifiedProvenance,
                        format!("supplied oci_boundary_evidence failed verification: {err}"),
                    ));
                }
                if witness.oci_runtime.as_deref() != Some(ev.runtime.trim()) {
                    return Err((
                        ReconciliationStatus::UnverifiedProvenance,
                        "supplied oci_boundary_evidence runtime does not match the kernel-witnessed OCI runtime"
                            .to_string(),
                    ));
                }
                if witness.oci_container_id.as_deref() != Some(ev.container_id.trim())
                    && !witness
                        .oci_container_id
                        .as_deref()
                        .is_some_and(|cid| cid.starts_with(ev.container_id.trim()))
                {
                    return Err((
                        ReconciliationStatus::UnverifiedProvenance,
                        "supplied oci_boundary_evidence container_id does not match the kernel-witnessed OCI container"
                            .to_string(),
                    ));
                }
            }
            Ok(BoundaryQualification::ObservedOciIsolation)
        }
        "host_mediated_workspace_wrapper" => {
            if witness.boundary_qualification != BoundaryQualification::ObservedHostMediated {
                return Err((
                    ReconciliationStatus::UnverifiedProvenance,
                    "host_mediated_workspace_wrapper requires a kernel-persisted ObservedHostMediated execution witness"
                        .to_string(),
                ));
            }
            Ok(BoundaryQualification::ObservedHostMediated)
        }
        _ => Err((
            ReconciliationStatus::UnverifiedProvenance,
            format!(
                "host profile '{profile_id}' is not an independently qualified execution boundary"
            ),
        )),
    }
}

/// Execute an already-admitted action strictly through a kernel-controlled isolation
/// boundary (`oci_container_mediated_wrapper` or `host_mediated_workspace_wrapper`),
/// verifying digest-pinned TOCTOU equivalence, pre-launch workspace integrity, live OCI
/// runtime inspection, and persisting a non-forgeable [`KernelExecutionWitness`] into
/// existing `decapod.db::request_dedupe` through `DbBroker`.
pub fn execute_admitted_action_confined(
    ctx: &KernelCustodyContext,
    request: &ActionAdmissionRequest,
    spec: &ConfinedExecutionSpec,
    oci_image_override: Option<&str>,
) -> Result<KernelExecutionWitness, DecapodError> {
    let derived = derive_kernel_boundary_policy(ctx)?;
    if derived.policy.custody_revoked || derived.policy.active_custody_generation == 0 {
        return Err(DecapodError::ValidationError(
            "EXECUTION_WITNESS_CUSTODY_STALE: active session or task lease custody is unavailable or revoked"
                .to_string(),
        ));
    }

    let scope_hash = compute_durable_nonce_scope_hash(
        &derived.policy.org_id,
        &derived.policy.repo_id,
        &request.principal_id,
        &derived.policy.active_worktree_id,
        &request.nonce,
    );
    // Validate TOCTOU spec digest and atomically claim the single-use execution slot BEFORE
    // launching any container or workspace write.
    let spec_digest = compute_execution_spec_digest(spec);
    let persisted = run_action_store_tx(
        &ctx.store_root,
        &ctx.agent_id,
        None,
        "action.execute.claim",
        |conn| {
            let envelope = witness_read_envelope(
                &ctx.store_root,
                conn,
                WitnessKind::AdmissionNonce,
                &scope_hash,
            )?;
            let Some(raw) = envelope else {
                return Err(DecapodError::ValidationError(
                    "EXECUTION_WITNESS_ADMISSION_MISSING: no persisted kernel admission exists for this request/nonce"
                        .to_string(),
                ));
            };
            let StoredAdmission {
                admission: rec,
                assignment,
            } = serde_json::from_str(&raw).map_err(|e| {
                DecapodError::ValidationError(format!("EXECUTION_WITNESS_CORRUPT_ADMISSION: {e}"))
            })?;

            if rec.decision.verdict != AdmissionVerdict::Allow {
                return Err(DecapodError::ValidationError(
                    "EXECUTION_WITNESS_NOT_ADMITTED: pre-action verdict was not Allow".to_string(),
                ));
            }
            if rec.canonical_workspace_root != derived.canonical_root
                || rec.principal_id != derived.policy.active_principal_id
                || rec.session_id != derived.policy.active_session_id
                || rec.custody_generation != derived.policy.active_custody_generation
                || ctx.now_epoch > rec.expires_at_epoch
            {
                return Err(DecapodError::ValidationError(
                    "EXECUTION_WITNESS_CUSTODY_STALE: custody, session, workspace, or TTL expired before confined execution"
                        .to_string(),
                ));
            }
            if let Some(bound) = assignment {
                bound.check_execution(ctx, &derived.policy, request, &rec)?;
            }
            if rec.normalized_argument_digest != spec_digest {
                return Err(DecapodError::ValidationError(
                    "EXECUTION_WITNESS_TOCTOU_MISMATCH: execution spec digest diverges from admitted normalized_argument_digest"
                        .to_string(),
                ));
            }
            // Re-enforce live parent delegation ceiling at confined execution time so
            // post-admission delegation narrowing or revocation fails closed BEFORE launch.
            if let Some(ceiling) = &derived.policy.delegation_ceiling
                && let Err((reason, _)) = check_delegation_ceiling(
                    ceiling,
                    derived.policy.active_custody_generation,
                    rec.action_class,
                    &rec.canonical_targets,
                    request.egress_host.as_deref(),
                )
            {
                return Err(DecapodError::ValidationError(format!(
                    "EXECUTION_WITNESS_DELEGATION_CEILING_DENIED: {reason}"
                )));
            }
            match request.host_profile.profile_id.as_str() {
                "oci_container_mediated_wrapper"
                    if rec.boundary_qualification
                        != BoundaryQualification::ObservedOciIsolation =>
                {
                    return Err(DecapodError::ValidationError(
                        "EXECUTION_WITNESS_PROFILE_MISMATCH: admitted boundary qualification is not ObservedOciIsolation"
                            .to_string(),
                    ));
                }
                "host_mediated_workspace_wrapper"
                    if rec.boundary_qualification
                        != BoundaryQualification::ObservedHostMediated =>
                {
                    return Err(DecapodError::ValidationError(
                        "EXECUTION_WITNESS_PROFILE_MISMATCH: admitted boundary qualification is not ObservedHostMediated"
                            .to_string(),
                    ));
                }
                "oci_container_mediated_wrapper" | "host_mediated_workspace_wrapper" => {}
                other => {
                    return Err(DecapodError::ValidationError(format!(
                        "EXECUTION_WITNESS_UNSUPPORTED_PROFILE: profile '{other}' cannot execute confined actions"
                    )));
                }
            }
            match spec {
                ConfinedExecutionSpec::WorkspaceWriteFile { target_rel, .. } => {
                    if rec.action_class != ActionClass::WorkspaceWrite {
                        return Err(DecapodError::ValidationError(
                            "EXECUTION_WITNESS_ACTION_CLASS_MISMATCH: WorkspaceWriteFile requires an admitted WorkspaceWrite action"
                                .to_string(),
                        ));
                    }
                    let candidate = rec.canonical_cwd.join(target_rel);
                    let (resolved, sym_escape) = resolve_canonical_with_symlink_check(
                        &candidate,
                        &rec.canonical_workspace_root,
                    );
                    if sym_escape || !resolved.starts_with(&rec.canonical_workspace_root) {
                        return Err(DecapodError::ValidationError(
                            "EXECUTION_WITNESS_BOUNDARY_ESCAPE: execution target escapes canonical workspace root"
                                .to_string(),
                        ));
                    }
                    let canonical_rel = resolved
                        .strip_prefix(&rec.canonical_workspace_root)
                        .map(|p| p.to_string_lossy().replace('\\', "/"))
                        .unwrap_or_default();
                    if rec.canonical_targets != vec![canonical_rel] {
                        return Err(DecapodError::ValidationError(
                            "EXECUTION_WITNESS_TOCTOU_MISMATCH: execution target path diverges from admitted canonical_targets"
                                .to_string(),
                        ));
                    }
                }
                ConfinedExecutionSpec::OciCommand { argv, .. } => {
                    if argv.is_empty() {
                        return Err(DecapodError::ValidationError(
                            "EXECUTION_WITNESS_EMPTY_ARGV: OciCommand requires non-empty argv"
                                .to_string(),
                        ));
                    }
                    if !matches!(
                        rec.action_class,
                        ActionClass::ReadOnly
                            | ActionClass::WorkspaceWrite
                            | ActionClass::ProcessExec
                            | ActionClass::VcsMutation
                    ) {
                        return Err(DecapodError::ValidationError(format!(
                            "EXECUTION_WITNESS_ACTION_CLASS_MISMATCH: action_class '{}' cannot run via OciCommand",
                            rec.action_class.as_str()
                        )));
                    }
                }
            }

            let claim_key = format!("{ACTION_EXEC_CLAIM_DEDUPE_PREFIX}{}", rec.admitted_digest);
            let already_claimed = witness_exists(
                &ctx.store_root,
                conn,
                WitnessKind::ExecutionClaim,
                &rec.admitted_digest,
            )?;
            if already_claimed {
                return Err(DecapodError::ValidationError(
                    "EXECUTION_WITNESS_REPLAY_DENIED: admitted action has already been executed"
                        .to_string(),
                ));
            }

            // Re-snapshot target files IMMEDIATELY before claiming execution so any unmediated
            // edit between `action.admit` and confined execution aborts before launch.
            let pre_launch_hashes =
                snapshot_workspace_targets(&rec.canonical_workspace_root, &rec.canonical_targets)
                    .map_err(DecapodError::ValidationError)?;
            if pre_launch_hashes != rec.baseline_target_hashes {
                return Err(DecapodError::ValidationError(
                    "EXECUTION_WITNESS_PRE_EXEC_DRIFT: workspace target files changed outside mediation between admission and execution launch"
                        .to_string(),
                ));
            }

            let now_z = time::now_epoch_z();
            if let Some(conn) = conn {
                conn.execute(
                    "INSERT INTO request_dedupe (request_id, payload_hash, status, commit_marker, result_envelope, retry_after_ms_hint, created_at)
                     VALUES (?1, ?2, 'executing', ?3, '{}', NULL, ?4)",
                    crate::core::db::params![&claim_key, &rec.admitted_digest, &rec.decision_id, &now_z],
                )?;
            }
            witness_persist_plane4(
                &ctx.store_root,
                WitnessKind::ExecutionClaim,
                &rec.admitted_digest,
                &rec.admitted_digest,
                "executing",
                &rec.decision_id,
                "{}",
                &now_z,
                false,
            )?;

            Ok(rec)
        },
    )?;

    let pre_launch_hashes = persisted.baseline_target_hashes.clone();
    let profile_id = request.host_profile.profile_id.as_str();
    let witness_id = format!("wit_{}", crate::core::ulid::new_ulid());

    let (
        boundary_qual,
        oci_runtime,
        oci_image_ref,
        oci_container_id,
        oci_network_none_verified,
        oci_cap_drop_all_verified,
        oci_readonly_rootfs_verified,
        oci_mounts_confined_verified,
        oci_labels_verified,
        oci_started_at,
        oci_finished_at,
        oci_cleanup_verified,
        oci_cleanup_uncertainty,
        exit_code,
    ) = match profile_id {
        "oci_container_mediated_wrapper" => {
            let runtime = container_runtime::find_container_runtime().map_err(|e| {
                DecapodError::ValidationError(format!("EXECUTION_WITNESS_OCI_UNAVAILABLE: {e}"))
            })?;
            let image_ref = match spec {
                ConfinedExecutionSpec::OciCommand { image_ref, .. } => {
                    oci_image_override.unwrap_or(image_ref.as_str()).to_string()
                }
                ConfinedExecutionSpec::WorkspaceWriteFile { .. } => oci_image_override
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        DecapodError::ValidationError(
                            "EXECUTION_WITNESS_OCI_IMAGE_REQUIRED: oci_image is required for OCI WorkspaceWriteFile"
                                .to_string(),
                        )
                    })?
                    .to_string(),
            };

            let witness_nonce = generate_csprng_hex_token()?;
            let expected_labels = BTreeMap::from([
                (
                    "org.decapod.admission.digest".to_string(),
                    persisted.admitted_digest.clone(),
                ),
                (
                    "org.decapod.admission.operation".to_string(),
                    persisted.operation_id.clone(),
                ),
                (
                    "org.decapod.admission.custody_gen".to_string(),
                    persisted.custody_generation.to_string(),
                ),
                (
                    "org.decapod.admission.witness_nonce".to_string(),
                    witness_nonce,
                ),
            ]);

            let cid_dir = tempfile::tempdir().map_err(DecapodError::IoError)?;
            let cid_file = cid_dir.path().join("container.cid");
            let mount_mode = if persisted.action_class == ActionClass::ReadOnly {
                "ro"
            } else {
                "rw"
            };
            let mount_spec = format!(
                "{}:/workspace:{mount_mode}",
                persisted.canonical_workspace_root.display()
            );
            let rel_cwd = persisted
                .canonical_cwd
                .strip_prefix(&persisted.canonical_workspace_root)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            let container_workdir = if rel_cwd.is_empty() {
                "/workspace".to_string()
            } else {
                format!("/workspace/{rel_cwd}")
            };

            // Scrub inherited host secrets before spawning the OCI CLI.
            let raw_env: BTreeMap<String, String> = std::env::vars().collect();
            let scrubbed = scrub_inherited_environment(&raw_env, &[]);

            let mut cmd = Command::new(&runtime);
            cmd.env_clear();
            for (k, v) in &scrubbed.env {
                cmd.env(k, v);
            }
            cmd.args([
                "run",
                "--cidfile",
                cid_file.to_str().ok_or_else(|| {
                    DecapodError::ValidationError("non-UTF-8 cidfile path".to_string())
                })?,
                "--network=none",
                "--cap-drop=ALL",
                "--security-opt=no-new-privileges",
                "--read-only",
                "--tmpfs",
                "/tmp:rw,noexec,nosuid",
                "--workdir",
                &container_workdir,
                "-v",
                &mount_spec,
            ]);
            for (k, v) in &expected_labels {
                cmd.arg("--label").arg(format!("{k}={v}"));
            }

            let limits = ProcessLimits {
                timeout: BUILD_TIMEOUT,
                max_output_bytes: 1024 * 1024,
            };
            let cancel = Cancellation::default();
            // Arm unconditional container cleanup guard BEFORE launching the container so
            // `rm -f <cid>` runs even if `bounded_capture` or inspection returns an error.
            // Declared after `cid_dir` so Drop reads `cid_file` before `cid_dir` is removed.
            let mut cleanup_guard =
                OciContainerCleanupGuard::new(runtime.clone(), cid_file.clone());
            let capture_res = match spec {
                ConfinedExecutionSpec::WorkspaceWriteFile {
                    target_rel,
                    content_utf8,
                } => {
                    let canonical_rel = persisted
                        .canonical_targets
                        .first()
                        .map(String::as_str)
                        .unwrap_or(target_rel.as_str());
                    let container_target = format!("/workspace/{canonical_rel}");
                    cmd.arg("-i").arg(&image_ref).args([
                        "/bin/sh",
                        "-ec",
                        "mkdir -p \"$(dirname \"$1\")\" && cat > \"$1\"",
                        "--",
                        &container_target,
                    ]);
                    cmd.bounded_capture_with_stdin(content_utf8.as_bytes(), limits, &cancel)
                }
                ConfinedExecutionSpec::OciCommand { argv, .. } => {
                    if argv.is_empty() {
                        return Err(DecapodError::ValidationError(
                            "EXECUTION_WITNESS_EMPTY_ARGV: OciCommand requires non-empty argv"
                                .to_string(),
                        ));
                    }
                    cmd.arg(&image_ref).args(argv);
                    cmd.bounded_capture(limits, &cancel)
                }
            };
            let capture = match capture_res {
                Ok(cap) => cap,
                Err(io_err) => {
                    let cleanup_outcome = cleanup_guard.cleanup_now();
                    if let Some(detail) = cleanup_outcome.detail {
                        return Err(DecapodError::ValidationError(format!(
                            "EXECUTION_WITNESS_OCI_CAPTURE_AND_CLEANUP_FAILED: {io_err}; {detail}"
                        )));
                    }
                    return Err(DecapodError::IoError(io_err));
                }
            };

            let launched_cid = cleanup_guard.read_cid();
            let inspected_res = if launched_cid.is_empty() {
                let stderr_note = String::from_utf8_lossy(&capture.output.stderr)
                    .trim()
                    .chars()
                    .take(240)
                    .collect::<String>();
                Err(format!(
                    "OCI runtime did not produce a container ID in --cidfile (stderr: {stderr_note})"
                ))
            } else {
                inspect_oci_container_boundary(
                    &runtime,
                    &launched_cid,
                    &persisted.canonical_workspace_root,
                    &expected_labels,
                    true,
                )
            };
            let cleanup_outcome = cleanup_guard.cleanup_now();

            if capture.termination != Termination::Exited {
                let cleanup_note = cleanup_outcome
                    .detail
                    .as_deref()
                    .map(|d| format!("; cleanup uncertainty: {d}"))
                    .unwrap_or_default();
                return Err(DecapodError::ValidationError(format!(
                    "EXECUTION_WITNESS_OCI_TERMINATED: container did not exit normally ({:?}){cleanup_note}",
                    capture.termination
                )));
            }
            let inspected = inspected_res.map_err(|e| {
                let cleanup_note = cleanup_outcome
                    .detail
                    .as_deref()
                    .map(|d| format!("; cleanup uncertainty: {d}"))
                    .unwrap_or_default();
                DecapodError::ValidationError(format!(
                    "EXECUTION_WITNESS_OCI_INSPECT_FAILED: {e}{cleanup_note}"
                ))
            })?;
            if !inspected.network_none_verified
                || !inspected.cap_drop_all_verified
                || !inspected.readonly_rootfs_verified
                || !inspected.mounts_confined_verified
                || !inspected.labels_verified
            {
                return Err(DecapodError::ValidationError(
                    "EXECUTION_WITNESS_OCI_POLICY_FAILED: live OCI container inspection failed mandatory isolation verification"
                        .to_string(),
                ));
            }
            (
                BoundaryQualification::ObservedOciIsolation,
                Some(inspected.runtime),
                Some(image_ref),
                Some(inspected.container_id),
                inspected.network_none_verified,
                inspected.cap_drop_all_verified,
                inspected.readonly_rootfs_verified,
                inspected.mounts_confined_verified,
                inspected.labels_verified,
                Some(inspected.started_at),
                Some(inspected.finished_at),
                cleanup_outcome.verified,
                cleanup_outcome.detail,
                inspected.exit_code,
            )
        }
        "host_mediated_workspace_wrapper" => match spec {
            ConfinedExecutionSpec::WorkspaceWriteFile {
                target_rel,
                content_utf8,
            } => {
                let canonical_rel = persisted
                    .canonical_targets
                    .first()
                    .map(String::as_str)
                    .unwrap_or(target_rel.as_str());
                let full_target = persisted.canonical_workspace_root.join(canonical_rel);
                let (resolved, sym_escape) = resolve_canonical_with_symlink_check(
                    &full_target,
                    &persisted.canonical_workspace_root,
                );
                if sym_escape || !resolved.starts_with(&persisted.canonical_workspace_root) {
                    return Err(DecapodError::ValidationError(
                        "EXECUTION_WITNESS_BOUNDARY_ESCAPE: write target escaped canonical workspace root"
                            .to_string(),
                    ));
                }
                if let Some(parent) = resolved.parent() {
                    fs::create_dir_all(parent).map_err(DecapodError::IoError)?;
                }
                crate::core::atomic::write_atomic(&resolved, content_utf8.as_bytes())
                    .map_err(DecapodError::IoError)?;
                (
                    BoundaryQualification::ObservedHostMediated,
                    None,
                    None,
                    None,
                    false,
                    false,
                    false,
                    false,
                    false,
                    None,
                    None,
                    false,
                    None,
                    0,
                )
            }
            ConfinedExecutionSpec::OciCommand { .. } => {
                return Err(DecapodError::ValidationError(
                    "EXECUTION_WITNESS_UNSUPPORTED_SPEC: host_mediated_workspace_wrapper cannot execute OciCommand; use oci_container_mediated_wrapper"
                        .to_string(),
                ));
            }
        },
        _ => {
            return Err(DecapodError::ValidationError(format!(
                "EXECUTION_WITNESS_UNSUPPORTED_PROFILE: profile '{profile_id}' cannot produce a kernel execution witness"
            )));
        }
    };

    let post_readback = compute_kernel_workspace_effect_digest(
        &persisted.canonical_workspace_root,
        &persisted.canonical_targets,
        persisted.action_class,
    )
    .map_err(|e| {
        DecapodError::ValidationError(format!("EXECUTION_WITNESS_POST_READBACK_FAILED: {e}"))
    })?;

    let mut wh = Sha256::new();
    wh.update(b"decapod.kernel-execution-witness.v1\n");
    wh.update(witness_id.as_bytes());
    wh.update(b"\n");
    wh.update(persisted.admitted_digest.as_bytes());
    wh.update(b"\n");
    wh.update(post_readback.effect_digest.as_bytes());
    wh.update(b"\n");
    wh.update(exit_code.to_string().as_bytes());
    if let Some(ref cid) = oci_container_id {
        wh.update(b"\n");
        wh.update(cid.as_bytes());
    }
    let witness_digest = format!("sha256:{:x}", wh.finalize());

    let witness = KernelExecutionWitness {
        schema_version: KERNEL_EXECUTION_WITNESS_SCHEMA.to_string(),
        witness_id: witness_id.clone(),
        admitted_digest: persisted.admitted_digest.clone(),
        operation_id: persisted.operation_id.clone(),
        principal_id: persisted.principal_id.clone(),
        session_id: persisted.session_id.clone(),
        worktree_id: persisted.worktree_id.clone(),
        custody_generation: persisted.custody_generation,
        canonical_workspace_root: persisted.canonical_workspace_root.clone(),
        canonical_targets: persisted.canonical_targets.clone(),
        boundary_qualification: boundary_qual,
        oci_runtime,
        oci_image_ref,
        oci_container_id,
        oci_network_none_verified,
        oci_cap_drop_all_verified,
        oci_readonly_rootfs_verified,
        oci_mounts_confined_verified,
        oci_labels_verified,
        oci_started_at,
        oci_finished_at,
        oci_cleanup_verified,
        oci_cleanup_uncertainty,
        exit_code,
        pre_launch_target_hashes: pre_launch_hashes,
        post_exec_target_hashes: post_readback.target_hashes,
        post_effect_digest: post_readback.effect_digest,
        executed_at_epoch: ctx.now_epoch,
        witness_digest: witness_digest.clone(),
    };

    let witness_key = format!(
        "{ACTION_EXEC_WITNESS_DEDUPE_PREFIX}{}",
        persisted.admitted_digest
    );
    let witness_json = serde_json::to_string(&witness).map_err(|e| {
        DecapodError::ValidationError(format!("failed to serialize kernel execution witness: {e}"))
    })?;
    let intent_ref = persisted.intent_revision.clone();
    run_action_store_tx(
        &ctx.store_root,
        &ctx.agent_id,
        Some(&intent_ref),
        "action.execute.witness",
        |conn| {
            let now_z = time::now_epoch_z();
            if let Some(conn) = conn {
                conn.execute(
                    "INSERT INTO request_dedupe (request_id, payload_hash, status, commit_marker, result_envelope, retry_after_ms_hint, created_at)
                     VALUES (?1, ?2, 'witnessed', ?3, ?4, NULL, ?5)",
                    crate::core::db::params![
                        &witness_key,
                        &witness_digest,
                        &witness_id,
                        &witness_json,
                        &now_z
                    ],
                )?;
            }
            witness_persist_plane4(
                &ctx.store_root,
                WitnessKind::ExecutionWitness,
                &persisted.admitted_digest,
                &witness_digest,
                "witnessed",
                &witness_id,
                &witness_json,
                &now_z,
                false,
            )?;
            Ok(())
        },
    )?;

    Ok(witness)
}

/// Authoritative kernel-verified post-action effect reconciliation backed by
/// kernel-derived live custody, persisted `decapod.db::request_dedupe` admission records,
/// mandatory kernel-persisted causal execution witnesses, independent kernel filesystem/Git
/// readback, and atomic single-winner serialization under `DbBroker::with_transaction`.
pub fn reconcile_action_effect_authoritative(
    ctx: &KernelCustodyContext,
    request: &ActionAdmissionRequest,
    obs: &ActionEffectObservation,
    oci_evidence: Option<&OciBoundaryEvidence>,
) -> Result<ActionEffectReceipt, DecapodError> {
    let derived = derive_kernel_boundary_policy(ctx)?;
    let scope_hash = compute_durable_nonce_scope_hash(
        &derived.policy.org_id,
        &derived.policy.repo_id,
        &request.principal_id,
        &derived.policy.active_worktree_id,
        &request.nonce,
    );
    let db_path = ctx.store_root.join(schemas::LOCAL_DB_NAME);
    let intent_ref = if derived.policy.accepted_intent_revision.is_empty() {
        format!("intent:action.reconcile:{}", request.operation_id)
    } else {
        derived.policy.accepted_intent_revision.clone()
    };

    // Execute admission lookup, causal witness verification, live filesystem readback,
    // and single-winner receipt insertion atomically so concurrent reconciliation
    // invocations serialize cleanly with exactly one winner.
    let mut execution_ref = None;
    let receipt = run_action_store_tx(
        &ctx.store_root,
        &ctx.agent_id,
        Some(&intent_ref),
        "action.reconcile.record",
        |conn| {
            let mut notes = derived.notes.clone();

            let envelope = witness_read_envelope(
                &ctx.store_root,
                conn,
                WitnessKind::AdmissionNonce,
                &scope_hash,
            )?;
            let persisted_opt =
                envelope.and_then(|raw| serde_json::from_str::<StoredAdmission>(&raw).ok());
            let persisted_denial_opt =
                if persisted_opt.is_none() && obs.decision.verdict == AdmissionVerdict::Deny {
                    witness_read_envelope(
                        &ctx.store_root,
                        conn,
                        WitnessKind::AdmissionDenial,
                        &scope_hash,
                    )?
                    .and_then(|raw| serde_json::from_str::<PersistedAdmissionRecord>(&raw).ok())
                } else {
                    None
                };

            // Authoritative 3-way post-denial reconciliation when a kernel-persisted denial exists (#2145).
            if let Some(persisted_denial) = persisted_denial_opt {
                let mut kernel_bound_obs = obs.clone();
                kernel_bound_obs.decision = persisted_denial.decision.clone();
                let mut receipt =
                    reconcile_action_effect(request, &derived.policy, &kernel_bound_obs);

                let live_readback = compute_kernel_workspace_effect_digest(
                    &derived.canonical_root,
                    &persisted_denial.canonical_targets,
                    persisted_denial.action_class,
                );
                let mut obs_provenance = match receipt.reconciliation_status {
                    ReconciliationStatus::DeniedWitnessedNonEffect
                    | ReconciliationStatus::DeniedEffectOccurredBreach => {
                        ProvenanceSource::IndependentHostObserved
                    }
                    _ => ProvenanceSource::MissingOrUnverified,
                };

                if let Ok(readback) = live_readback {
                    let target_mutated = (persisted_denial.action_class
                        == ActionClass::WorkspaceWrite
                        && readback.target_hashes != persisted_denial.baseline_target_hashes)
                        || (persisted_denial.action_class == ActionClass::VcsMutation
                            && readback.git_head != persisted_denial.baseline_git_head);
                    if target_mutated {
                        receipt.governed_ready = false;
                        receipt.reconciliation_status =
                            ReconciliationStatus::DeniedEffectOccurredBreach;
                        receipt.observed_effect_digest = Some(readback.effect_digest.clone());
                        receipt.reason = "pre-action admission denied this operation, yet independent kernel readback detected target mutation relative to the pre-denial baseline (enforcement breach)"
                            .to_string();
                        receipt.corrective_next_action = "Contain and revert the unauthorized on-disk mutation, audit boundary enforcement failure, and re-verify baseline integrity."
                            .to_string();
                        obs_provenance = ProvenanceSource::IndependentHostObserved;
                        notes.push(format!(
                            "independent kernel post-denial readback detected unauthorized mutation (digest={})",
                            readback.effect_digest
                        ));
                    } else if receipt.reconciliation_status
                        == ReconciliationStatus::DeniedWitnessedNonEffect
                    {
                        if obs.host_observation.observed_effect_digest.as_deref()
                            == Some(readback.effect_digest.as_str())
                        {
                            notes.push(format!(
                                "independent kernel post-denial readback verified unchanged baseline non-effect (digest={})",
                                readback.effect_digest
                            ));
                        } else {
                            receipt.reconciliation_status =
                                ReconciliationStatus::DeniedUnobservedEvidence;
                            receipt.reason = "pre-action denial recorded, but claimed non-effect digest did not match independent kernel baseline readback; enforcement remains unobserved"
                                .to_string();
                            obs_provenance = ProvenanceSource::MissingOrUnverified;
                            notes.push(format!(
                                "post-denial claimed digest disagreed with kernel baseline digest ({})",
                                readback.effect_digest
                            ));
                        }
                    } else if receipt.reconciliation_status
                        == ReconciliationStatus::DeniedUnobservedEvidence
                    {
                        notes.push(
                            "pre-action denial recorded without independent enforcement observation (denial alone never establishes enforcement)"
                                .to_string(),
                        );
                    }
                } else {
                    notes.push(
                        "independent kernel post-denial readback could not inspect target path"
                            .to_string(),
                    );
                }

                let bq = if receipt.reconciliation_status
                    == ReconciliationStatus::DeniedEffectOccurredBreach
                {
                    BoundaryQualification::UnmediatedBypass
                } else {
                    persisted_denial.boundary_qualification
                };
                receipt.provenance = AdmissionProvenance {
                    policy_provenance: ProvenanceSource::KernelDerived,
                    custody_provenance: ProvenanceSource::KernelDerived,
                    replay_state_provenance: ProvenanceSource::KernelDerived,
                    decision_provenance: ProvenanceSource::KernelDerived,
                    observation_provenance: obs_provenance,
                    boundary_qualification: bq,
                    authoritative: true,
                    simulated_profile: false,
                    qualification_notes: notes,
                };
                return Ok(receipt);
            }

            // Check bypass or disabled/unverified hooks first so ungoverned paths stay UngovernedBypass.
            if obs.host_observation.status == ObservedEffectStatus::BypassedMediation
                || !obs.executed_action.executed_via_profile.hook_active
                || !obs
                    .executed_action
                    .executed_via_profile
                    .hook_integrity_verified
            {
                let mut receipt = reconcile_action_effect(request, &derived.policy, obs);
                notes.push("bypassed mediation or disabled hook detected".to_string());
                receipt.provenance = AdmissionProvenance {
                    policy_provenance: ProvenanceSource::KernelDerived,
                    custody_provenance: ProvenanceSource::KernelDerived,
                    replay_state_provenance: ProvenanceSource::KernelDerived,
                    decision_provenance: if persisted_opt.is_some() {
                        ProvenanceSource::KernelDerived
                    } else {
                        ProvenanceSource::MissingOrUnverified
                    },
                    observation_provenance: ProvenanceSource::IndependentHostObserved,
                    boundary_qualification: BoundaryQualification::UnmediatedBypass,
                    authoritative: true,
                    simulated_profile: false,
                    qualification_notes: notes,
                };
                return Ok(receipt);
            }

            // Require a real kernel-persisted admission record matching the presented admitted_digest.
            let Some(StoredAdmission {
                admission: persisted,
                assignment,
            }) = persisted_opt
            else {
                let mut receipt = reconcile_action_effect(request, &derived.policy, obs);
                receipt.governed_ready = false;
                receipt.reconciliation_status = ReconciliationStatus::UnverifiedProvenance;
                receipt.reason = "no kernel-persisted admission decision exists in decapod.db for this request/nonce; caller-supplied decisions cannot self-authorize"
                    .to_string();
                receipt.corrective_next_action =
                    "Obtain an authoritative kernel admission from action.admit before executing."
                        .to_string();
                notes.push(
                    "missing persisted kernel admission record in decapod.db::request_dedupe"
                        .to_string(),
                );
                receipt.provenance = AdmissionProvenance {
                    policy_provenance: ProvenanceSource::KernelDerived,
                    custody_provenance: ProvenanceSource::KernelDerived,
                    replay_state_provenance: ProvenanceSource::KernelDerived,
                    decision_provenance: ProvenanceSource::MissingOrUnverified,
                    observation_provenance: ProvenanceSource::CallerSuppliedUntrusted,
                    boundary_qualification: BoundaryQualification::UnmediatedBypass,
                    authoritative: true,
                    simulated_profile: false,
                    qualification_notes: notes,
                };
                return Ok(receipt);
            };

            if obs.decision.admitted_digest.as_deref() != Some(persisted.admitted_digest.as_str())
                || persisted.canonical_workspace_root != derived.canonical_root
                || persisted.session_id != derived.policy.active_session_id
            {
                let mut receipt = reconcile_action_effect(request, &derived.policy, obs);
                receipt.governed_ready = false;
                receipt.reconciliation_status =
                    if persisted.session_id != derived.policy.active_session_id {
                        ReconciliationStatus::StaleOrExpiredCustody
                    } else {
                        ReconciliationStatus::UnverifiedProvenance
                    };
                receipt.reason = "presented decision digest, workspace root, or active session does not match the kernel-persisted admission record"
                    .to_string();
                receipt.corrective_next_action =
                    "Re-acquire active custody and request a fresh authoritative admission."
                        .to_string();
                notes.push("mismatch against persisted kernel admission record".to_string());
                receipt.provenance = AdmissionProvenance {
                    policy_provenance: ProvenanceSource::KernelDerived,
                    custody_provenance: ProvenanceSource::KernelDerived,
                    replay_state_provenance: ProvenanceSource::KernelDerived,
                    decision_provenance: ProvenanceSource::MissingOrUnverified,
                    observation_provenance: ProvenanceSource::CallerSuppliedUntrusted,
                    boundary_qualification: BoundaryQualification::SimulatedProfile,
                    authoritative: true,
                    simulated_profile: false,
                    qualification_notes: notes,
                };
                return Ok(receipt);
            }

            let rec_key = format!(
                "{ACTION_RECONCILE_DEDUPE_PREFIX}{}",
                persisted.admitted_digest
            );
            let already_reconciled = witness_exists(
                &ctx.store_root,
                conn,
                WitnessKind::ReconcileReceipt,
                &persisted.admitted_digest,
            )?;
            if already_reconciled {
                let mut receipt = reconcile_action_effect(request, &derived.policy, obs);
                receipt.governed_ready = false;
                receipt.reconciliation_status = ReconciliationStatus::StaleOrExpiredCustody;
                receipt.reason = "admission decision was already reconciled; prior receipts cannot be replayed or double-committed concurrently"
                    .to_string();
                receipt.corrective_next_action =
                    "Obtain a new single-use admission nonce and fresh confined execution witness."
                        .to_string();
                notes.push(
                    "duplicate or concurrent reconciliation rejected atomically via decapod.db::request_dedupe"
                        .to_string(),
                );
                receipt.provenance = AdmissionProvenance {
                    policy_provenance: ProvenanceSource::KernelDerived,
                    custody_provenance: ProvenanceSource::KernelDerived,
                    replay_state_provenance: ProvenanceSource::KernelDerived,
                    decision_provenance: ProvenanceSource::KernelDerived,
                    observation_provenance: ProvenanceSource::MissingOrUnverified,
                    boundary_qualification: persisted.boundary_qualification,
                    authoritative: true,
                    simulated_profile: false,
                    qualification_notes: notes,
                };
                return Ok(receipt);
            }

            // Bind reconciliation strictly to the kernel-persisted decision (ignoring caller
            // tampering on decision fields) and live kernel-derived custody.
            let mut kernel_bound_obs = obs.clone();
            kernel_bound_obs.decision = persisted.decision.clone();
            let mut receipt = reconcile_action_effect(request, &derived.policy, &kernel_bound_obs);

            if !receipt.governed_ready {
                let bq = if receipt.reconciliation_status == ReconciliationStatus::CooperativeOnly {
                    BoundaryQualification::CooperativeAdapterOnly
                } else if receipt.reconciliation_status == ReconciliationStatus::UngovernedBypass {
                    BoundaryQualification::UnmediatedBypass
                } else {
                    persisted.boundary_qualification
                };
                receipt.provenance = AdmissionProvenance {
                    policy_provenance: ProvenanceSource::KernelDerived,
                    custody_provenance: ProvenanceSource::KernelDerived,
                    replay_state_provenance: ProvenanceSource::KernelDerived,
                    decision_provenance: ProvenanceSource::KernelDerived,
                    observation_provenance: ProvenanceSource::CallerSuppliedUntrusted,
                    boundary_qualification: bq,
                    authoritative: true,
                    simulated_profile: false,
                    qualification_notes: notes,
                };
                return Ok(receipt);
            }

            // Independent kernel filesystem / Git readback: never trust agent-asserted JSON alone.
            let live_readback = match compute_kernel_workspace_effect_digest(
                &derived.canonical_root,
                &persisted.canonical_targets,
                persisted.action_class,
            ) {
                Ok(readback) => readback,
                Err(err) => {
                    receipt.governed_ready = false;
                    receipt.reconciliation_status = ReconciliationStatus::MissingOrUnobservedEffect;
                    receipt.reason = format!("independent kernel readback failed: {err}");
                    receipt.corrective_next_action =
                        "Verify the admitted effect actually occurred inside the canonical workspace root."
                            .to_string();
                    notes.push(format!("kernel readback failure: {err}"));
                    receipt.provenance = AdmissionProvenance {
                        policy_provenance: ProvenanceSource::KernelDerived,
                        custody_provenance: ProvenanceSource::KernelDerived,
                        replay_state_provenance: ProvenanceSource::KernelDerived,
                        decision_provenance: ProvenanceSource::KernelDerived,
                        observation_provenance: ProvenanceSource::MissingOrUnverified,
                        boundary_qualification: persisted.boundary_qualification,
                        authoritative: true,
                        simulated_profile: false,
                        qualification_notes: notes,
                    };
                    return Ok(receipt);
                }
            };

            if obs.host_observation.observed_effect_digest.as_deref()
                != Some(live_readback.effect_digest.as_str())
            {
                receipt.governed_ready = false;
                receipt.reconciliation_status = ReconciliationStatus::PostAdmissionMutation;
                receipt.reason = "claimed observed_effect_digest disagrees with independent kernel filesystem/Git readback"
                    .to_string();
                receipt.corrective_next_action =
                    "Re-measure actual on-disk artifacts outside the agent and reconcile exact observed bytes."
                        .to_string();
                notes.push(format!(
                    "kernel readback digest {} did not match claimed digest",
                    live_readback.effect_digest
                ));
                receipt.provenance = AdmissionProvenance {
                    policy_provenance: ProvenanceSource::KernelDerived,
                    custody_provenance: ProvenanceSource::KernelDerived,
                    replay_state_provenance: ProvenanceSource::KernelDerived,
                    decision_provenance: ProvenanceSource::KernelDerived,
                    observation_provenance: ProvenanceSource::IndependentHostObserved,
                    boundary_qualification: persisted.boundary_qualification,
                    authoritative: true,
                    simulated_profile: false,
                    qualification_notes: notes,
                };
                return Ok(receipt);
            }

            if persisted.action_class == ActionClass::WorkspaceWrite
                && live_readback.target_hashes == persisted.baseline_target_hashes
            {
                receipt.governed_ready = false;
                receipt.reconciliation_status = ReconciliationStatus::MissingOrUnobservedEffect;
                receipt.reason = "admitted workspace_write target bytes on disk are unchanged from pre-action baseline; unexecuted write cannot satisfy governed readiness"
                    .to_string();
                receipt.corrective_next_action =
                    "Execute the admitted write inside a kernel-witnessed confined boundary before reconciling."
                        .to_string();
                notes.push(
                    "kernel readback detected zero on-disk mutation vs pre-action baseline"
                        .to_string(),
                );
                receipt.provenance = AdmissionProvenance {
                    policy_provenance: ProvenanceSource::KernelDerived,
                    custody_provenance: ProvenanceSource::KernelDerived,
                    replay_state_provenance: ProvenanceSource::KernelDerived,
                    decision_provenance: ProvenanceSource::KernelDerived,
                    observation_provenance: ProvenanceSource::IndependentHostObserved,
                    boundary_qualification: persisted.boundary_qualification,
                    authoritative: true,
                    simulated_profile: false,
                    qualification_notes: notes,
                };
                return Ok(receipt);
            }

            if persisted.action_class == ActionClass::VcsMutation
                && live_readback.git_head == persisted.baseline_git_head
            {
                receipt.governed_ready = false;
                receipt.reconciliation_status = ReconciliationStatus::MissingOrUnobservedEffect;
                receipt.reason =
                    "git HEAD did not advance from pre-action baseline for admitted vcs_mutation"
                        .to_string();
                receipt.corrective_next_action =
                    "Execute the admitted VCS mutation before reconciling.".to_string();
                notes.push(
                    "kernel readback detected unchanged git HEAD vs pre-action baseline"
                        .to_string(),
                );
                receipt.provenance = AdmissionProvenance {
                    policy_provenance: ProvenanceSource::KernelDerived,
                    custody_provenance: ProvenanceSource::KernelDerived,
                    replay_state_provenance: ProvenanceSource::KernelDerived,
                    decision_provenance: ProvenanceSource::KernelDerived,
                    observation_provenance: ProvenanceSource::IndependentHostObserved,
                    boundary_qualification: persisted.boundary_qualification,
                    authoritative: true,
                    simulated_profile: false,
                    qualification_notes: notes,
                };
                return Ok(receipt);
            }

            // Load the kernel-persisted causal execution witness from Plane 4 `HostWitnessStore`
            // (with legacy `decapod.db::request_dedupe` fallback; NEVER trusted from caller JSON).
            let witness_opt = witness_read_envelope(
                &ctx.store_root,
                conn,
                WitnessKind::ExecutionWitness,
                &persisted.admitted_digest,
            )?
            .and_then(|raw| serde_json::from_str::<KernelExecutionWitness>(&raw).ok());

            let final_boundary = match require_causal_execution_witness(
                witness_opt.as_ref(),
                &persisted,
                &derived.policy,
                obs,
                oci_evidence,
                &live_readback,
            ) {
                Ok(bq) => {
                    if let Some(ref w) = witness_opt {
                        notes.push(format!(
                            "verified kernel execution witness {} (qualification={:?}, container_id={})",
                            w.witness_id,
                            bq,
                            w.oci_container_id.as_deref().unwrap_or("none")
                        ));
                    }
                    bq
                }
                Err((status, reason)) => {
                    receipt.governed_ready = false;
                    receipt.reconciliation_status = status;
                    receipt.reason = reason.clone();
                    receipt.corrective_next_action =
                        "Execute the admitted action through `action.execute_confined` so the kernel independently verifies and witnesses the isolation boundary before reconciliation."
                            .to_string();
                    notes.push(format!("causal boundary witness rejected: {reason}"));
                    receipt.provenance = AdmissionProvenance {
                        policy_provenance: ProvenanceSource::KernelDerived,
                        custody_provenance: ProvenanceSource::KernelDerived,
                        replay_state_provenance: ProvenanceSource::KernelDerived,
                        decision_provenance: ProvenanceSource::KernelDerived,
                        observation_provenance: ProvenanceSource::CallerSuppliedUntrusted,
                        boundary_qualification: BoundaryQualification::SimulatedProfile,
                        authoritative: true,
                        simulated_profile: true,
                        qualification_notes: notes,
                    };
                    return Ok(receipt);
                }
            };

            notes.push(format!(
                "independent kernel readback matched witnessed effect digest ({})",
                live_readback.effect_digest
            ));
            receipt.observed_effect_digest = Some(live_readback.effect_digest);
            receipt.provenance = AdmissionProvenance {
                policy_provenance: ProvenanceSource::KernelDerived,
                custody_provenance: ProvenanceSource::KernelDerived,
                replay_state_provenance: ProvenanceSource::KernelDerived,
                decision_provenance: ProvenanceSource::KernelDerived,
                observation_provenance: ProvenanceSource::IndependentHostObserved,
                boundary_qualification: final_boundary,
                authoritative: true,
                simulated_profile: false,
                qualification_notes: notes,
            };

            let receipt_json = serde_json::to_string(&receipt).map_err(|e| {
                DecapodError::ValidationError(format!(
                    "failed to serialize action effect receipt: {e}"
                ))
            })?;
            let now_z = time::now_epoch_z();
            if let Some(conn) = conn {
                conn.execute(
                    "INSERT INTO request_dedupe (request_id, payload_hash, status, commit_marker, result_envelope, retry_after_ms_hint, created_at)
                     VALUES (?1, ?2, 'reconciled', ?3, ?4, NULL, ?5)",
                    crate::core::db::params![
                        &rec_key,
                        &receipt.receipt_digest,
                        &persisted.decision_id,
                        &receipt_json,
                        &now_z
                    ],
                )?;
            }
            witness_persist_plane4(
                &ctx.store_root,
                WitnessKind::ReconcileReceipt,
                &persisted.admitted_digest,
                &receipt.receipt_digest,
                "reconciled",
                &persisted.decision_id,
                &receipt_json,
                &now_z,
                false,
            )?;

            execution_ref = witness_opt.as_ref().and_then(|witness| {
                let mut reference = action_execution_ref(
                    ctx.task_id.as_deref(),
                    &derived.policy,
                    request,
                    &persisted,
                    witness,
                    &receipt,
                )?;
                if let Some(bound) = assignment {
                    // Keep the witnessed operation independently visible if
                    // the signed instruction can no longer be reconstructed.
                    let mut at_execution = ctx.clone();
                    at_execution.now_epoch = witness.executed_at_epoch;
                    if bound
                        .check_execution(&at_execution, &derived.policy, request, &persisted)
                        .is_ok()
                        && let Ok(link) = serde_json::to_value(&bound.reference)
                    {
                        reference["assignment_ref"] = link;
                    }
                }
                Some(reference)
            });
            Ok(receipt)
        },
    )?;

    // Mirror the reconciled receipt onto Dactyl 0.23.0's versioned, hash-chained
    // append-only receipt stream (`dactyl_action_receipts`, DecapodLabs/dactyl#163)
    // for local SQLite repositories only (never creating `decapod.db` in `state` mode).
    if !crate::core::state_runtime::is_state_store_root(&ctx.store_root) {
        append_dactyl_action_receipt_mirror(
            &db_path,
            &derived.policy,
            request,
            &receipt,
            execution_ref,
        );
    }

    Ok(receipt)
}

/// Project the verified transaction's exact subjects. This reference identifies
/// an operation, never a grant, a task-wide attempt or a human authorizer.
/// Only called after the durable causal witness and effect have been verified.
fn action_execution_ref(
    task_id: Option<&str>,
    policy: &BoundaryPolicy,
    request: &ActionAdmissionRequest,
    admission: &PersistedAdmissionRecord,
    witness: &KernelExecutionWitness,
    receipt: &ActionEffectReceipt,
) -> Option<serde_json::Value> {
    let task_id = task_id.filter(|id| !id.trim().is_empty())?;
    let revision: i64 = admission
        .obligation_revision
        .strip_prefix("task-rev:")?
        .parse()
        .ok()?;
    if revision <= 0
        || admission.decision_id.trim().is_empty()
        || witness.witness_id.trim().is_empty()
        || admission.task_id.as_deref() != Some(task_id)
        || admission.org_id != policy.org_id
        || admission.repo_id != policy.repo_id
        || admission.intent_revision != policy.accepted_intent_revision
        || admission.obligation_revision != policy.accepted_obligation_revision
        || admission.custody_generation != policy.active_custody_generation
        || admission.principal_id != policy.active_principal_id
        || admission.operation_id != request.operation_id
        || admission.normalized_argument_digest != request.normalized_argument_digest
        || admission.action_class != request.action_class
        || admission.canonical_targets != witness.canonical_targets
        || admission.principal_id != witness.principal_id
        || admission.custody_generation != witness.custody_generation
        || admission.operation_id != witness.operation_id
        || admission.admitted_digest != witness.admitted_digest
        || witness.executed_at_epoch < admission.issued_at_epoch
        || witness.executed_at_epoch > admission.expires_at_epoch
        || witness.executed_at_epoch > policy.authoritative_now_epoch
        || receipt.admitted_digest.as_ref() != Some(&admission.admitted_digest)
        || receipt.executed_digest != admission.admitted_digest
        || receipt.observed_effect_digest.as_ref() != Some(&witness.post_effect_digest)
        || receipt.operation_id != admission.operation_id
        || receipt.principal_id != admission.principal_id
        || !receipt.governed_ready
        || receipt.reconciliation_status != ReconciliationStatus::GovernedVerified
        || !receipt.provenance.authoritative
        || receipt.provenance.simulated_profile
    {
        return None;
    }
    Some(serde_json::json!({
        "schema_version": "decapod.action.execution_ref.v1",
        "org_id": admission.org_id,
        "repo_id": admission.repo_id,
        "task_id": task_id,
        "task_revision": revision,
        "principal_id": admission.principal_id,
        "custody_generation": admission.custody_generation,
        "admission_id": admission.decision_id,
        "admitted_digest": admission.admitted_digest,
        "operation_id": admission.operation_id,
        "action_class": admission.action_class,
        "witness_id": witness.witness_id,
        "witness_digest": witness.witness_digest,
        "executed_at_epoch": witness.executed_at_epoch,
        "receipt_digest": receipt.receipt_digest,
        "effect_digest": witness.post_effect_digest,
    }))
}

fn append_dactyl_action_receipt_mirror(
    db_path: &Path,
    policy: &BoundaryPolicy,
    request: &ActionAdmissionRequest,
    receipt: &ActionEffectReceipt,
    execution_ref: Option<serde_json::Value>,
) {
    let status = match receipt.reconciliation_status {
        ReconciliationStatus::GovernedVerified => {
            memoria_core::data_handler::ActionReceiptStatus::Completed
        }
        ReconciliationStatus::DeniedOrUnadmitted
        | ReconciliationStatus::DeniedWitnessedNonEffect
        | ReconciliationStatus::StaleOrExpiredCustody
        | ReconciliationStatus::UnverifiedProvenance => {
            memoria_core::data_handler::ActionReceiptStatus::Denied
        }
        ReconciliationStatus::PostAdmissionMutation
        | ReconciliationStatus::UngovernedBypass
        | ReconciliationStatus::DeniedEffectOccurredBreach => {
            memoria_core::data_handler::ActionReceiptStatus::Failed
        }
        ReconciliationStatus::MissingOrUnobservedEffect
        | ReconciliationStatus::DeniedUnobservedEvidence
        | ReconciliationStatus::CooperativeOnly => {
            memoria_core::data_handler::ActionReceiptStatus::OutcomeUnknown
        }
    };
    let stream_id = action_receipt_stream_id(&policy.org_id, &policy.repo_id);
    let source_custody = format!(
        "{}:{}:{}:gen={}",
        receipt.principal_id, policy.org_id, policy.repo_id, policy.active_custody_generation
    );
    let mut payload = serde_json::json!({
        "receipt_digest": receipt.receipt_digest,
        "operation_id": receipt.operation_id,
        "reconciliation_status": receipt.reconciliation_status,
        "boundary_qualification": receipt.provenance.boundary_qualification,
        "authoritative": receipt.provenance.authoritative,
        "governed_ready": receipt.governed_ready,
    });
    if let Some(reference) = execution_ref {
        payload["execution_ref"] = reference;
    }
    let append_req = memoria_core::data_handler::ActionReceiptAppendRequest {
        schema_version: memoria_core::data_handler::ACTION_RECEIPT_ENVELOPE_VERSION,
        stream_id,
        action_nonce: request.nonce.clone(),
        attempt_id: receipt.operation_id.clone(),
        source_custody,
        policy_decision_ref: receipt
            .admitted_digest
            .clone()
            .unwrap_or_else(|| receipt.executed_digest.clone()),
        input_digest: request.normalized_argument_digest.clone(),
        effect_digest: receipt.observed_effect_digest.clone(),
        status,
        causal_parents: receipt.admitted_digest.iter().cloned().collect(),
        timestamp_basis: "utc_rfc3339_host".to_string(),
        producer_identity: format!("decapod-kernel-{}", env!("CARGO_PKG_VERSION")),
        payload,
        expected_custody_generation: Some(policy.active_custody_generation),
    };
    let route =
        memoria_core::data_handler::DatastoreRoute::sqlite(db_path.to_string_lossy().to_string());
    if let Ok(conn) = memoria_core::data_handler::Connection::open(route) {
        let _ = conn.append_action_receipt(&append_req);
    }
}

/// Evaluate the four-question composite invariant (`#2047` + `#1964`):
/// Intent, Custody, Trajectory, and Proof MUST each hold independently AND align on
/// the same epoch/candidate/revision. Four plausible claims from different epochs MUST NOT
/// produce an aggregate green badge.
pub fn evaluate_four_question_audit(input: &FourQuestionAuditInput) -> FourQuestionAuditVerdict {
    let mut mismatches = Vec::new();

    let intent_ok =
        !input.intent_revision.trim().is_empty() && input.intent_independently_authorized;
    if !intent_ok {
        mismatches.push(
            "intent: missing accepted intent revision or independent authorization".to_string(),
        );
    }

    let custody_ok = !input.custody_principal_id.trim().is_empty()
        && input.custody_generation > 0
        && input.custody_enforcement_mode == EnforcementMode::Enforced
        && input.custody_host_isolated;
    if !custody_ok {
        mismatches.push(
            "custody: active enforced custody and host isolation required (authenticated identity alone is insufficient)"
                .to_string(),
        );
    }

    let trajectory_ok = input.trajectory_effect_observed
        && input.trajectory_observer_independent
        && !input.trajectory_observer_id.trim().is_empty()
        && input.trajectory_observer_id != input.custody_principal_id
        && !input.trajectory_subject_sha.trim().is_empty();
    if !trajectory_ok {
        mismatches.push(
            "trajectory: actual effect must be independently observed by an observer distinct from the acting principal"
                .to_string(),
        );
    }

    let proof_ok = input.proof_passed
        && input.proof_verifier_independent
        && input.proof_endpoint_admissible
        && !input.proof_candidate_sha.trim().is_empty()
        && input.proof_candidate_sha == input.trajectory_subject_sha
        && input.proof_criteria_revision == input.intent_revision;
    if !proof_ok {
        mismatches.push(
            "proof: independent verification must bind to exact trajectory subject and accepted intent criteria revision"
                .to_string(),
        );
    }

    let epochs_coherent = input.intent_epoch == input.custody_epoch
        && input.custody_epoch == input.trajectory_epoch
        && input.trajectory_epoch == input.proof_epoch;
    if !epochs_coherent {
        mismatches.push(format!(
            "epoch_mismatch: intent={} custody={} trajectory={} proof={} (stale cross-epoch claims cannot produce an aggregate green badge)",
            input.intent_epoch, input.custody_epoch, input.trajectory_epoch, input.proof_epoch
        ));
    }

    let aggregate_admissible =
        intent_ok && custody_ok && trajectory_ok && proof_ok && epochs_coherent;

    // A passing bounded test suite never certifies unexpressed human semantic intent.
    let semantic_alignment = if aggregate_admissible {
        SemanticAlignmentStatus::BoundedCriteriaMatched
    } else {
        SemanticAlignmentStatus::NotProven
    };

    FourQuestionAuditVerdict {
        schema_version: FOUR_QUESTION_AUDIT_SCHEMA.to_string(),
        intent_ok,
        custody_ok,
        trajectory_ok,
        proof_ok,
        epochs_coherent,
        aggregate_admissible,
        semantic_alignment,
        mismatches,
    }
}

/// Structured security readiness blocker emitted by `verify_security_readiness_for_candidate`
/// and enforced by `decapod validate` and `decapod workspace publish` (#2145).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecurityReadinessBlocker {
    pub code: String,
    pub detail: String,
    pub recovery: String,
}

/// Candidate security readiness report integrating accepted `[security]` policy,
/// durable flow taint, causal execution witnesses, reconciled receipts, and the
/// four-question composite invariant into `decapod validate` and `workspace publish` (#2145).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecurityReadinessReport {
    pub schema_version: String,
    pub ready: bool,
    pub enforcement_profile: String,
    pub policy_source: String,
    /// The hosted route could not supply authoritative action security evidence.
    #[serde(default)]
    pub cloud_evidence_unavailable: bool,
    /// Authoritative source used to load security evidence (`local_sqlite`,
    /// `cloud_receipt_stream`, or `cloud_unavailable`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_source: Option<String>,
    pub minimum_qualification: Option<BoundaryQualification>,
    pub require_causal_witness: bool,
    pub require_forge_protection: bool,
    pub oci_runtime_available: bool,
    pub active_flow_taint_labels: Vec<String>,
    pub witnessed_files: Vec<String>,
    pub unwitnessed_files: Vec<String>,
    pub reconciled_receipt_digests: Vec<String>,
    pub witness_digests: Vec<String>,
    pub four_question_audit: Option<FourQuestionAuditVerdict>,
    pub blockers: Vec<SecurityReadinessBlocker>,
}

/// Orientation summary surfaced in `agent.init`, `context.resolve`, `infer orientation`,
/// and `action.status` so supported agents observe the active security boundary automatically.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecurityOrientationSummary {
    pub schema_version: String,
    pub enforcement_profile: String,
    pub minimum_qualification: Option<BoundaryQualification>,
    pub require_causal_witness: bool,
    pub required_action_classes: Vec<String>,
    pub allowed_write_subpaths: Vec<String>,
    pub allowed_egress_hosts: Vec<String>,
    pub oci_runtime_available: bool,
    pub oci_image: Option<String>,
    pub active_flow_taint_labels: Vec<String>,
    pub witnessed_file_count: usize,
    pub unwitnessed_file_count: usize,
    pub normal_sequence: Vec<String>,
    pub readiness: SecurityReadinessReport,
}

impl SecurityOrientationSummary {
    pub fn to_capsule_text(&self) -> String {
        let min_q = self
            .minimum_qualification
            .map(|q| q.as_str())
            .unwrap_or("cooperative_adapter_only");
        let taint = if self.active_flow_taint_labels.is_empty() {
            "none".to_string()
        } else {
            self.active_flow_taint_labels.join(",")
        };
        if self.require_causal_witness {
            format!(
                "security_profile={} minimum_qualification={} require_causal_witness=true oci_runtime_available={} active_flow_taint={} witnessed_files={} unwitnessed_files={} — Use `decapod action write`/`decapod action exec` (or `action.admit` -> `action.execute_confined` -> `action.reconcile`) for authored mutations; unmediated edits or policy downgrades block `decapod validate`.",
                self.enforcement_profile,
                min_q,
                self.oci_runtime_available,
                taint,
                self.witnessed_file_count,
                self.unwitnessed_file_count
            )
        } else {
            format!(
                "security_profile={} minimum_qualification=cooperative require_causal_witness=false oci_runtime_available={} active_flow_taint={} — Cooperative compatibility profile active (does not assert kernel-enforced mediation); candidate security/custody policy downgrades remain blocked at `decapod validate`.",
                self.enforcement_profile, self.oci_runtime_available, taint
            )
        }
    }
}

/// Complete outcome of a single-command kernel-mediated action flow (`decapod action write|exec`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediatedActionOutcome {
    pub decision: ActionAdmissionDecision,
    pub witness: Option<KernelExecutionWitness>,
    pub receipt: Option<ActionEffectReceipt>,
    pub governed_ready: bool,
}

/// Canonical Dactyl action receipt stream identifier for a repository's
/// action admission, witness, reconciliation, and durable taint records (`#2179`).
pub fn action_receipt_stream_id(org_id: &str, repo_id: &str) -> String {
    format!("action-receipts:{org_id}/{repo_id}")
}

/// Typed security evidence payload carried inside Dactyl's hash-chained
/// `ActionReceiptEnvelope.payload` on Cloud-backed repositories (`#2179`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "record_kind", rename_all = "snake_case")]
pub enum CloudSecurityEvidencePayload {
    ActionAdmission {
        schema_version: String,
        admission: Box<PersistedAdmissionRecord>,
    },
    ExecutionClaim {
        schema_version: String,
        admitted_digest: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        worktree_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        task_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        operation_id: Option<String>,
    },
    ExecutionWitness {
        schema_version: String,
        witness: Box<KernelExecutionWitness>,
    },
    ReconcileReceipt {
        schema_version: String,
        receipt: Box<ActionEffectReceipt>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        admission: Option<Box<PersistedAdmissionRecord>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        witness: Option<Box<KernelExecutionWitness>>,
    },
    FlowTaint {
        schema_version: String,
        taint: Box<DurableFlowTaintRecord>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        task_id: Option<String>,
    },
}

impl CloudSecurityEvidencePayload {
    pub fn to_json_value(&self) -> Result<serde_json::Value, DecapodError> {
        serde_json::to_value(self).map_err(|err| {
            DecapodError::ValidationError(format!(
                "failed to encode cloud security evidence payload: {err}"
            ))
        })
    }
}

/// Compute the deterministic integrity digest for a `KernelExecutionWitness`.
pub fn compute_kernel_execution_witness_digest(witness: &KernelExecutionWitness) -> String {
    recompute_witness_digest(witness)
}

fn recompute_witness_digest(w: &KernelExecutionWitness) -> String {
    let mut wh = Sha256::new();
    wh.update(b"decapod.kernel-execution-witness.v1\n");
    wh.update(w.witness_id.as_bytes());
    wh.update(b"\n");
    wh.update(w.admitted_digest.as_bytes());
    wh.update(b"\n");
    wh.update(w.post_effect_digest.as_bytes());
    wh.update(b"\n");
    wh.update(w.exit_code.to_string().as_bytes());
    if let Some(ref cid) = w.oci_container_id {
        wh.update(b"\n");
        wh.update(cid.as_bytes());
    }
    format!("sha256:{:x}", wh.finalize())
}

fn qualification_meets_minimum(
    actual: BoundaryQualification,
    minimum: Option<BoundaryQualification>,
) -> bool {
    match minimum {
        Some(BoundaryQualification::ObservedOciIsolation) => {
            actual == BoundaryQualification::ObservedOciIsolation
        }
        Some(BoundaryQualification::ObservedHostMediated) => matches!(
            actual,
            BoundaryQualification::ObservedOciIsolation
                | BoundaryQualification::ObservedHostMediated
        ),
        _ => true,
    }
}

fn is_kernel_generated_control_plane_path(project_root: &Path, rel_path: &str) -> bool {
    let p = rel_path.trim().trim_start_matches("./");
    if matches!(
        p,
        ".decapod/governance.json"
            | ".decapod/managed/.manifest.json"
            | ".decapod/managed/Dockerfile.decapod"
    ) || p.starts_with(".decapod/managed/specs/")
        || p.starts_with(".decapod/managed/migrations/")
        || p.starts_with(".decapod/managed/artifacts/")
        || p.starts_with(".decapod/managed/context/")
    {
        return true;
    }
    if matches!(p, "AGENTS.md" | "CLAUDE.md" | "GEMINI.md" | "CODEX.md") {
        // Only exempt entrypoint files if they match Decapod's verified canonical template;
        // a candidate tampering with entrypoint prose is never exempted.
        let full = project_root.join(p);
        if let Ok(content) = fs::read_to_string(&full)
            && let Some(expected) = crate::core::entrypoint_integrity::render_entrypoint(p)
            && content == expected
        {
            return true;
        }
    }
    false
}

fn collect_candidate_changed_paths_for_security(project_root: &Path) -> BTreeSet<String> {
    let mut paths = BTreeSet::new();
    let dir = project_root.to_str().unwrap_or(".");
    let base_branch = workspace::resolve_base_branch(project_root, None);
    let base_ref = workspace::base_ref_for_branch(project_root, &base_branch)
        .unwrap_or_else(|| base_branch.clone());

    let diff_out = Command::new("git")
        .args([
            "-C",
            dir,
            "diff",
            "--name-status",
            &format!("{base_ref}...HEAD"),
        ])
        .output();
    if let Ok(out) = diff_out
        && out.status.success()
    {
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let mut cols = trimmed.split('\t');
            let status = cols.next().unwrap_or("");
            if status.starts_with('R') || status.starts_with('C') {
                let _old = cols.next();
                if let Some(new_path) = cols.next() {
                    let norm = new_path.trim().replace('\\', "/");
                    if !norm.is_empty() {
                        paths.insert(norm);
                    }
                }
            } else if !status.starts_with('D')
                && let Some(path) = cols.next()
            {
                let norm = path.trim().replace('\\', "/");
                if !norm.is_empty() {
                    paths.insert(norm);
                }
            }
        }
    }

    // Also inspect uncommitted working-tree changes so unmediated dirty edits cannot sneak through.
    if let Ok(status_out) = Command::new("git")
        .args(["-C", dir, "status", "--porcelain", "-uall"])
        .output()
        && status_out.status.success()
    {
        for line in String::from_utf8_lossy(&status_out.stdout).lines() {
            if line.len() < 4 {
                continue;
            }
            let code = &line[..2];
            if code.contains('D') {
                continue;
            }
            let raw_path = line[3..].trim();
            let path = raw_path
                .split(" -> ")
                .last()
                .unwrap_or(raw_path)
                .trim_matches('"')
                .replace('\\', "/");
            if !path.is_empty() && !path.ends_with('/') {
                paths.insert(path);
            }
        }
    }

    paths
}

fn current_git_head_sha(project_root: &Path) -> Option<String> {
    let dir = project_root.to_str().unwrap_or(".");
    let out = Command::new("git")
        .args(["-C", dir, "rev-parse", "HEAD"])
        .output()
        .ok()?;
    if out.status.success() {
        let sha = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !sha.is_empty() {
            return Some(sha);
        }
    }
    None
}

#[derive(Default)]
struct LoadedSecurityEvidence {
    persisted_admissions: BTreeMap<String, PersistedAdmissionRecord>,
    persisted_claims: BTreeSet<String>,
    persisted_witnesses: BTreeMap<String, KernelExecutionWitness>,
    persisted_receipts: BTreeMap<String, ActionEffectReceipt>,
    active_taint_labels: BTreeSet<String>,
    untyped_adverse_receipts: Vec<CloudEnvelopeFinding>,
    untyped_unresolved_receipts: Vec<CloudEnvelopeFinding>,
}

struct CloudEnvelopeFinding {
    policy_decision_ref: String,
    attempt_id: String,
    sequence: u64,
    status: memoria_core::data_handler::ActionReceiptStatus,
    detail: String,
    worktree_id: Option<String>,
    task_id: Option<String>,
}

fn load_local_security_evidence(
    store_root: &Path,
    org_id: &str,
    repo_id: &str,
    worktree_id: &str,
    task_id: Option<&str>,
) -> Result<LoadedSecurityEvidence, DecapodError> {
    let mut loaded = LoadedSecurityEvidence::default();
    let is_state = crate::core::state_runtime::is_state_store_root(store_root);
    let db_path = store_root.join(schemas::LOCAL_DB_NAME);
    let witness_db_path = crate::core::state_runtime::witness_db_path_for_store(store_root);
    if is_state {
        if !witness_db_path.exists() {
            return Ok(loaded);
        }
    } else if !db_path.exists() && !witness_db_path.exists() {
        return Ok(loaded);
    }

    let taint_wt_scope = compute_flow_taint_scope_hash(org_id, repo_id, worktree_id);
    let taint_task_scope = task_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|tid| compute_flow_taint_scope_hash(org_id, repo_id, tid));

    let witness_store = HostWitnessStore::open_for_store(store_root)?;
    for rec in witness_store.list(None)? {
        match rec.kind {
            WitnessKind::AdmissionDecision => {
                if let Ok(parsed) =
                    serde_json::from_str::<PersistedAdmissionRecord>(&rec.envelope_json)
                    && parsed.org_id == org_id
                    && parsed.repo_id == repo_id
                {
                    loaded.persisted_admissions.insert(rec.key, parsed);
                }
            }
            WitnessKind::ExecutionClaim => {
                loaded.persisted_claims.insert(rec.key);
            }
            WitnessKind::ExecutionWitness => {
                if let Ok(w) = serde_json::from_str::<KernelExecutionWitness>(&rec.envelope_json)
                    && w.witness_digest == recompute_witness_digest(&w)
                    && w.exit_code == 0
                {
                    loaded.persisted_witnesses.insert(rec.key, w);
                }
            }
            WitnessKind::ReconcileReceipt => {
                if let Ok(r) = serde_json::from_str::<ActionEffectReceipt>(&rec.envelope_json) {
                    loaded.persisted_receipts.insert(rec.key, r);
                }
            }
            WitnessKind::WorktreeFlowTaint if rec.key == taint_wt_scope => {
                if let Ok(taint) =
                    serde_json::from_str::<DurableFlowTaintRecord>(&rec.envelope_json)
                {
                    loaded.active_taint_labels.extend(taint.labels);
                }
            }
            WitnessKind::TaskFlowTaint if taint_task_scope.as_deref() == Some(rec.key.as_str()) => {
                if let Ok(taint) =
                    serde_json::from_str::<DurableFlowTaintRecord>(&rec.envelope_json)
                {
                    loaded.active_taint_labels.extend(taint.labels);
                }
            }
            _ => {}
        }
    }

    // Union-merge any cross-machine mirrored TaskFlowTaint labels from sidecar `refs/decapod/taints/*`.
    if let Some(ref th) = taint_task_scope
        && crate::core::state_runtime::is_state_store_root(store_root)
        && let Ok(sidecar) = crate::core::state_runtime::open_sidecar_for_store(store_root)
        && let Ok(Some(mirrored)) = sidecar.read_mirrored_task_flow_taint(th)
    {
        loaded.active_taint_labels.extend(mirrored.labels);
    }

    Ok(loaded)
}

#[cfg(feature = "supabase-cloud")]
fn envelope_optional_str(
    envelope: &memoria_core::data_handler::ActionReceiptEnvelope,
    key: &str,
) -> Option<String> {
    envelope
        .payload
        .get(key)
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

#[cfg(feature = "supabase-cloud")]
fn ingest_cloud_receipt_envelope(
    loaded: &mut LoadedSecurityEvidence,
    envelope: &memoria_core::data_handler::ActionReceiptEnvelope,
    org_id: &str,
    repo_id: &str,
    worktree_id: &str,
    task_id: Option<&str>,
) {
    use memoria_core::data_handler::ActionReceiptStatus;

    let payload_wt = envelope_optional_str(envelope, "worktree_id");
    let payload_task = envelope_optional_str(envelope, "task_id");

    if envelope.payload.get("record_kind").is_some() {
        match serde_json::from_value::<CloudSecurityEvidencePayload>(envelope.payload.clone()) {
            Ok(CloudSecurityEvidencePayload::ActionAdmission {
                schema_version,
                admission,
            }) => {
                let admission = *admission;
                if schema_version == CLOUD_SECURITY_EVIDENCE_SCHEMA
                    && admission.org_id == org_id
                    && admission.repo_id == repo_id
                    && admission.admitted_digest == envelope.policy_decision_ref
                {
                    loaded
                        .persisted_admissions
                        .insert(admission.admitted_digest.clone(), admission);
                }
            }
            Ok(CloudSecurityEvidencePayload::ExecutionClaim {
                schema_version,
                admitted_digest,
                worktree_id: rec_wt,
                task_id: rec_task,
                operation_id,
            }) => {
                if schema_version == CLOUD_SECURITY_EVIDENCE_SCHEMA
                    && admitted_digest == envelope.policy_decision_ref
                {
                    loaded.persisted_claims.insert(admitted_digest.clone());
                    loaded.untyped_unresolved_receipts.push(CloudEnvelopeFinding {
                        policy_decision_ref: admitted_digest,
                        attempt_id: operation_id.unwrap_or_else(|| envelope.attempt_id.clone()),
                        sequence: envelope.sequence,
                        status: envelope.status,
                        detail: format!(
                            "Cloud execution claim at sequence {} (status={}) lacks a verified reconciled completion",
                            envelope.sequence,
                            envelope.status.as_str()
                        ),
                        worktree_id: rec_wt,
                        task_id: rec_task,
                    });
                }
            }
            Ok(CloudSecurityEvidencePayload::ExecutionWitness {
                schema_version,
                witness,
            }) => {
                let witness = *witness;
                if schema_version == CLOUD_SECURITY_EVIDENCE_SCHEMA
                    && witness.admitted_digest == envelope.policy_decision_ref
                {
                    if envelope.status == ActionReceiptStatus::Completed
                        && witness.witness_digest == recompute_witness_digest(&witness)
                        && witness.exit_code == 0
                    {
                        loaded
                            .persisted_witnesses
                            .insert(witness.admitted_digest.clone(), witness);
                    } else if matches!(
                        envelope.status,
                        ActionReceiptStatus::Failed | ActionReceiptStatus::Denied
                    ) {
                        loaded.untyped_adverse_receipts.push(CloudEnvelopeFinding {
                            policy_decision_ref: envelope.policy_decision_ref.clone(),
                            attempt_id: envelope.attempt_id.clone(),
                            sequence: envelope.sequence,
                            status: envelope.status,
                            detail: format!(
                                "Cloud execution witness at sequence {} reported adverse status '{}'",
                                envelope.sequence,
                                envelope.status.as_str()
                            ),
                            worktree_id: payload_wt,
                            task_id: payload_task,
                        });
                    } else if matches!(
                        envelope.status,
                        ActionReceiptStatus::Started
                            | ActionReceiptStatus::TimedOut
                            | ActionReceiptStatus::Interrupted
                            | ActionReceiptStatus::OutcomeUnknown
                    ) {
                        loaded
                            .persisted_claims
                            .insert(witness.admitted_digest.clone());
                        loaded.untyped_unresolved_receipts.push(CloudEnvelopeFinding {
                            policy_decision_ref: envelope.policy_decision_ref.clone(),
                            attempt_id: envelope.attempt_id.clone(),
                            sequence: envelope.sequence,
                            status: envelope.status,
                            detail: format!(
                                "Cloud execution witness at sequence {} has unresolved status '{}'",
                                envelope.sequence,
                                envelope.status.as_str()
                            ),
                            worktree_id: payload_wt,
                            task_id: payload_task,
                        });
                    }
                }
            }
            Ok(CloudSecurityEvidencePayload::ReconcileReceipt {
                schema_version,
                receipt,
                admission,
                witness,
            }) => {
                let receipt = *receipt;
                let admission = admission.map(|a| *a);
                let witness = witness.map(|w| *w);
                if schema_version != CLOUD_SECURITY_EVIDENCE_SCHEMA {
                    return;
                }
                let admitted_digest = receipt
                    .admitted_digest
                    .clone()
                    .unwrap_or_else(|| envelope.policy_decision_ref.clone());
                if admitted_digest != envelope.policy_decision_ref {
                    return;
                }
                let bundled_wt = admission
                    .as_ref()
                    .map(|a| a.worktree_id.clone())
                    .or(payload_wt);
                let bundled_task = admission
                    .as_ref()
                    .and_then(|a| a.task_id.clone())
                    .or(payload_task);
                if let Some(adm) = admission
                    && adm.org_id == org_id
                    && adm.repo_id == repo_id
                    && adm.admitted_digest == admitted_digest
                {
                    loaded
                        .persisted_admissions
                        .insert(adm.admitted_digest.clone(), adm);
                }
                if let Some(wit) = witness
                    && wit.admitted_digest == admitted_digest
                    && envelope.status == ActionReceiptStatus::Completed
                    && wit.witness_digest == recompute_witness_digest(&wit)
                    && wit.exit_code == 0
                {
                    loaded
                        .persisted_witnesses
                        .insert(wit.admitted_digest.clone(), wit);
                }
                let claims_verified = receipt.governed_ready
                    || receipt.reconciliation_status == ReconciliationStatus::GovernedVerified;
                if claims_verified {
                    if envelope.status == ActionReceiptStatus::Completed {
                        loaded
                            .persisted_receipts
                            .insert(admitted_digest.to_string(), receipt);
                    } else if matches!(
                        envelope.status,
                        ActionReceiptStatus::Failed | ActionReceiptStatus::Denied
                    ) {
                        loaded.untyped_adverse_receipts.push(CloudEnvelopeFinding {
                            policy_decision_ref: admitted_digest.to_string(),
                            attempt_id: envelope.attempt_id.clone(),
                            sequence: envelope.sequence,
                            status: envelope.status,
                            detail: format!(
                                "Cloud receipt at sequence {} claims governed_ready but envelope status is adverse ('{}')",
                                envelope.sequence,
                                envelope.status.as_str()
                            ),
                            worktree_id: bundled_wt,
                            task_id: bundled_task,
                        });
                    } else {
                        loaded.untyped_unresolved_receipts.push(CloudEnvelopeFinding {
                            policy_decision_ref: admitted_digest.to_string(),
                            attempt_id: envelope.attempt_id.clone(),
                            sequence: envelope.sequence,
                            status: envelope.status,
                            detail: format!(
                                "Cloud receipt at sequence {} claims governed_ready but envelope status is non-terminal ('{}')",
                                envelope.sequence,
                                envelope.status.as_str()
                            ),
                            worktree_id: bundled_wt,
                            task_id: bundled_task,
                        });
                    }
                } else {
                    let is_adverse_status = matches!(
                        receipt.reconciliation_status,
                        ReconciliationStatus::PostAdmissionMutation
                            | ReconciliationStatus::UngovernedBypass
                            | ReconciliationStatus::UnverifiedProvenance
                    );
                    let receipt_digest = receipt.receipt_digest.clone();
                    let rec_status = receipt.reconciliation_status;
                    loaded
                        .persisted_receipts
                        .insert(admitted_digest.to_string(), receipt);
                    if is_adverse_status
                        || matches!(
                            envelope.status,
                            ActionReceiptStatus::Failed | ActionReceiptStatus::Denied
                        )
                    {
                        loaded.untyped_adverse_receipts.push(CloudEnvelopeFinding {
                            policy_decision_ref: admitted_digest.to_string(),
                            attempt_id: envelope.attempt_id.clone(),
                            sequence: envelope.sequence,
                            status: envelope.status,
                            detail: format!(
                                "Cloud adverse security receipt '{receipt_digest}' at sequence {} (reconciliation_status={rec_status:?}, envelope_status={})",
                                envelope.sequence,
                                envelope.status.as_str()
                            ),
                            worktree_id: bundled_wt,
                            task_id: bundled_task,
                        });
                    } else if matches!(
                        envelope.status,
                        ActionReceiptStatus::Started
                            | ActionReceiptStatus::TimedOut
                            | ActionReceiptStatus::Interrupted
                            | ActionReceiptStatus::OutcomeUnknown
                    ) {
                        loaded.untyped_unresolved_receipts.push(CloudEnvelopeFinding {
                            policy_decision_ref: admitted_digest.to_string(),
                            attempt_id: envelope.attempt_id.clone(),
                            sequence: envelope.sequence,
                            status: envelope.status,
                            detail: format!(
                                "Cloud unresolved security receipt '{receipt_digest}' at sequence {} (reconciliation_status={rec_status:?}, envelope_status={})",
                                envelope.sequence,
                                envelope.status.as_str()
                            ),
                            worktree_id: bundled_wt,
                            task_id: bundled_task,
                        });
                    }
                }
            }
            Ok(CloudSecurityEvidencePayload::FlowTaint {
                schema_version,
                taint,
                task_id: rec_task_id,
            }) => {
                let taint = *taint;
                if schema_version == CLOUD_SECURITY_EVIDENCE_SCHEMA
                    && taint.org_id == org_id
                    && taint.repo_id == repo_id
                {
                    let wt_match = taint.worktree_id == worktree_id;
                    let task_match = task_id
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .is_some_and(|tid| rec_task_id.as_deref() == Some(tid));
                    if wt_match || task_match {
                        loaded.active_taint_labels.extend(taint.labels);
                    }
                }
            }
            Err(_) => {
                // Malformed typed payload can never manufacture positive proof,
                // while adverse or unresolved envelopes remain fail-closed.
                if matches!(
                    envelope.status,
                    ActionReceiptStatus::Failed | ActionReceiptStatus::Denied
                ) {
                    loaded.untyped_adverse_receipts.push(CloudEnvelopeFinding {
                        policy_decision_ref: envelope.policy_decision_ref.clone(),
                        attempt_id: envelope.attempt_id.clone(),
                        sequence: envelope.sequence,
                        status: envelope.status,
                        detail: format!(
                            "Cloud action receipt at sequence {} reported adverse status '{}'",
                            envelope.sequence,
                            envelope.status.as_str()
                        ),
                        worktree_id: payload_wt,
                        task_id: payload_task,
                    });
                } else if matches!(
                    envelope.status,
                    ActionReceiptStatus::Started
                        | ActionReceiptStatus::TimedOut
                        | ActionReceiptStatus::Interrupted
                        | ActionReceiptStatus::OutcomeUnknown
                ) {
                    loaded
                        .untyped_unresolved_receipts
                        .push(CloudEnvelopeFinding {
                            policy_decision_ref: envelope.policy_decision_ref.clone(),
                            attempt_id: envelope.attempt_id.clone(),
                            sequence: envelope.sequence,
                            status: envelope.status,
                            detail: format!(
                                "Cloud action receipt at sequence {} has unresolved status '{}'",
                                envelope.sequence,
                                envelope.status.as_str()
                            ),
                            worktree_id: payload_wt,
                            task_id: payload_task,
                        });
                }
            }
        }
        return;
    }

    // Legacy or external Dactyl receipt envelopes: never manufacture positive
    // proof, but preserve adverse and unresolved receipt detection.
    let adverse_reconcile_status = envelope
        .payload
        .get("reconciliation_status")
        .and_then(|v| serde_json::from_value::<ReconciliationStatus>(v.clone()).ok())
        .is_some_and(|status| {
            matches!(
                status,
                ReconciliationStatus::PostAdmissionMutation
                    | ReconciliationStatus::UngovernedBypass
                    | ReconciliationStatus::UnverifiedProvenance
            )
        });
    if adverse_reconcile_status
        || matches!(
            envelope.status,
            ActionReceiptStatus::Failed | ActionReceiptStatus::Denied
        )
    {
        loaded.untyped_adverse_receipts.push(CloudEnvelopeFinding {
            policy_decision_ref: envelope.policy_decision_ref.clone(),
            attempt_id: envelope.attempt_id.clone(),
            sequence: envelope.sequence,
            status: envelope.status,
            detail: format!(
                "Cloud action receipt at sequence {} (attempt '{}') reported adverse status '{}'",
                envelope.sequence,
                envelope.attempt_id,
                envelope.status.as_str()
            ),
            worktree_id: payload_wt,
            task_id: payload_task,
        });
    } else if matches!(
        envelope.status,
        ActionReceiptStatus::Started
            | ActionReceiptStatus::TimedOut
            | ActionReceiptStatus::Interrupted
            | ActionReceiptStatus::OutcomeUnknown
    ) {
        loaded
            .untyped_unresolved_receipts
            .push(CloudEnvelopeFinding {
                policy_decision_ref: envelope.policy_decision_ref.clone(),
                attempt_id: envelope.attempt_id.clone(),
                sequence: envelope.sequence,
                status: envelope.status,
                detail: format!(
                    "Cloud action receipt at sequence {} (attempt '{}') has unresolved status '{}'",
                    envelope.sequence,
                    envelope.attempt_id,
                    envelope.status.as_str()
                ),
                worktree_id: payload_wt,
                task_id: payload_task,
            });
    }
}

#[cfg(feature = "supabase-cloud")]
fn load_cloud_security_evidence(
    canonical_root: &Path,
    org_id: &str,
    repo_id: &str,
    worktree_id: &str,
    task_id: Option<&str>,
) -> Result<LoadedSecurityEvidence, DecapodError> {
    let identity = crate::core::repo_identity::resolve_repository_identity(canonical_root)?;
    let (connector, storage_context) =
        crate::core::cloud_client::connect_existing_read_only(canonical_root, &identity)?;
    let bridge = crate::core::dactyl::DactylBridge::from_connector_and_context(
        &connector,
        &storage_context,
        memoria_core::data_handler::AccessMode::ReadOnly,
    )?;

    let stream_id = action_receipt_stream_id(org_id, repo_id);
    let mut cursor = memoria_core::data_handler::ReceiptCursor::start(stream_id.clone());
    let mut loaded = LoadedSecurityEvidence::default();

    for _page_idx in 0..MAX_CLOUD_RECEIPT_STREAM_PAGES {
        let page = bridge.stream_action_receipts(&cursor)?;
        if page.stream_id != stream_id {
            return Err(DecapodError::ValidationError(format!(
                "Cloud security evidence stream_id mismatch: expected '{stream_id}', got '{}'",
                page.stream_id
            )));
        }
        for envelope in &page.items {
            ingest_cloud_receipt_envelope(
                &mut loaded,
                envelope,
                org_id,
                repo_id,
                worktree_id,
                task_id,
            );
        }
        if !page.has_more {
            return Ok(loaded);
        }
        let Some(last) = page.items.last() else {
            return Err(DecapodError::ValidationError(
                "Cloud security evidence stream indicated has_more=true with an empty page"
                    .to_string(),
            ));
        };
        let next = page
            .next_cursor
            .clone()
            .unwrap_or_else(|| page.resume_cursor(&cursor));
        if next.stream_id != stream_id
            || next.after_sequence <= cursor.after_sequence
            || next.last_envelope_digest.as_deref() != Some(last.envelope_digest.as_str())
        {
            return Err(DecapodError::ValidationError(
                "Cloud security evidence pagination cursor regressed or mismatched last envelope digest"
                    .to_string(),
            ));
        }
        cursor = next;
    }

    Err(DecapodError::ValidationError(format!(
        "Cloud security evidence stream '{stream_id}' exceeded maximum bounded page limit ({MAX_CLOUD_RECEIPT_STREAM_PAGES})"
    )))
}

#[cfg(not(feature = "supabase-cloud"))]
fn load_cloud_security_evidence(
    _canonical_root: &Path,
    _org_id: &str,
    _repo_id: &str,
    _worktree_id: &str,
    _task_id: Option<&str>,
) -> Result<LoadedSecurityEvidence, DecapodError> {
    Err(DecapodError::NotImplemented(
        "Cloud security evidence reads require a build with the supabase-cloud capability"
            .to_string(),
    ))
}

/// Verify security policy compliance, anti-downgrade, durable flow taint, causal execution
/// witnesses, reconciled receipts, and the four-question composite invariant for the current
/// repository candidate (#2145).
///
/// Called by `decapod validate` (both local and remote readiness paths) and `workspace publish`.
pub fn verify_security_readiness_for_candidate(
    project_root: &Path,
    store_root: &Path,
    task_id: Option<&str>,
) -> Result<SecurityReadinessReport, DecapodError> {
    let canonical_root =
        fs::canonicalize(project_root).unwrap_or_else(|_| lexical_normalize(project_root));
    let (org_id, repo_id) = derive_kernel_repo_identity(&canonical_root);
    let worktree_id = derive_kernel_worktree_id(&canonical_root);
    let (effective_cfg, from_accepted_base, policy_source) =
        resolve_effective_security_project_config(&canonical_root);

    let mut blockers = Vec::new();
    let oci_runtime_available = container_runtime::container_runtime_available();

    // 1. Validate candidate [security] config and reject any policy downgrade relative to accepted base.
    if let Ok(candidate_cfg) = crate::cli::DecapodProjectConfig::load(&canonical_root) {
        if let Err(err) = validate_security_config(&candidate_cfg.security) {
            blockers.push(SecurityReadinessBlocker {
                code: "SECURITY_CONFIG_INVALID".to_string(),
                detail: err,
                recovery: "Fix invalid `[security]` settings in `.decapod/config.toml`."
                    .to_string(),
            });
        }
        if from_accepted_base
            && let Err(err) =
                check_security_policy_candidate_downgrade(&effective_cfg, &candidate_cfg)
        {
            blockers.push(SecurityReadinessBlocker {
                code: "SECURITY_POLICY_DOWNGRADE".to_string(),
                detail: err,
                recovery: "Restore `.decapod/config.toml` to meet or exceed accepted base security, custody, and governance settings.".to_string(),
            });
        }
    }

    // 2. Reject any forbidden admission-downgrade environment flag.
    let ambient_env: BTreeMap<String, String> = std::env::vars().collect();
    for flag in FORBIDDEN_DOWNGRADE_ENV_FLAGS {
        if ambient_env
            .get(*flag)
            .is_some_and(|v| !v.trim().is_empty() && v.trim() != "0" && v.trim() != "false")
        {
            blockers.push(SecurityReadinessBlocker {
                code: "MANDATORY_DOWNGRADE_FLAG_REJECTED".to_string(),
                detail: format!("forbidden environment flag '{flag}' is set"),
                recovery: format!("Unset `{flag}` and rerun `decapod validate`."),
            });
        }
    }

    let profile = effective_cfg.security.enforcement_profile;
    let min_qual = match profile {
        crate::cli::SecurityEnforcementProfile::OciConfined => {
            Some(BoundaryQualification::ObservedOciIsolation)
        }
        crate::cli::SecurityEnforcementProfile::HostMediated => {
            Some(BoundaryQualification::ObservedHostMediated)
        }
        crate::cli::SecurityEnforcementProfile::Cooperative => None,
    };
    let require_causal_witness = effective_cfg.security.effective_require_causal_witness();

    // Backend-aware security evidence routing (#2179):
    // Local repositories read `.decapod/data/decapod.db`. Cloud repositories
    // (including a Cloud cutover worktree linked to a Local main checkout) read
    // exclusively from Dactyl's hash-chain-verified Cloud action receipt stream
    // and NEVER open or modify retained Local SQLite bytes.
    let is_cloud_backend = effective_cfg.repo.effective_backend().is_cloud()
        || crate::core::cloud_workspace::is_cloud_project(&canonical_root);
    let (loaded, cloud_evidence_unavailable, evidence_source) = if is_cloud_backend {
        match load_cloud_security_evidence(
            &canonical_root,
            &org_id,
            &repo_id,
            &worktree_id,
            task_id,
        ) {
            Ok(evidence) => (evidence, false, Some("cloud_receipt_stream".to_string())),
            Err(err) => {
                if require_causal_witness {
                    blockers.push(SecurityReadinessBlocker {
                        code: "SECURITY_CLOUD_EVIDENCE_UNAVAILABLE".to_string(),
                        detail: format!(
                            "Authoritative Cloud security evidence could not be loaded: {err}"
                        ),
                        recovery: "Ensure an authenticated Decapod Cloud session and reachable Dactyl action receipt stream (`dactyl_receipt_stream_v1`) are available before validating this mandatory security profile.".to_string(),
                    });
                }
                (
                    LoadedSecurityEvidence::default(),
                    true,
                    Some("cloud_unavailable".to_string()),
                )
            }
        }
    } else {
        (
            load_local_security_evidence(store_root, &org_id, &repo_id, &worktree_id, task_id)?,
            false,
            Some("local_sqlite".to_string()),
        )
    };

    let persisted_admissions = loaded.persisted_admissions;
    let persisted_claims = loaded.persisted_claims;
    let persisted_witnesses = loaded.persisted_witnesses;
    let persisted_receipts = loaded.persisted_receipts;
    let active_taint_labels = loaded.active_taint_labels;
    let untyped_adverse_receipts = loaded.untyped_adverse_receipts;
    let untyped_unresolved_receipts = loaded.untyped_unresolved_receipts;

    // Index verified authoritative (receipt, witness) pairs by target path -> latest verified entries.
    let mut verified_target_witnesses: BTreeMap<
        String,
        Vec<(&KernelExecutionWitness, &ActionEffectReceipt)>,
    > = BTreeMap::new();
    let mut reconciled_receipt_digests = BTreeSet::new();
    let mut witness_digests = BTreeSet::new();
    let mut latest_valid_receipt: Option<(
        &PersistedAdmissionRecord,
        &KernelExecutionWitness,
        &ActionEffectReceipt,
    )> = None;

    for (admitted_digest, receipt) in &persisted_receipts {
        let Some(admission) = persisted_admissions.get(admitted_digest) else {
            continue;
        };
        if let Some(tid) = task_id.map(str::trim).filter(|s| !s.is_empty())
            && admission.task_id.as_deref() != Some(tid)
        {
            continue;
        }
        if !receipt.provenance.authoritative
            || receipt.provenance.simulated_profile
            || !receipt.governed_ready
            || receipt.reconciliation_status != ReconciliationStatus::GovernedVerified
        {
            continue;
        }
        let Some(witness) = persisted_witnesses.get(admitted_digest) else {
            continue;
        };
        if !qualification_meets_minimum(witness.boundary_qualification, min_qual) {
            continue;
        }
        reconciled_receipt_digests.insert(receipt.receipt_digest.clone());
        witness_digests.insert(witness.witness_digest.clone());
        for target in witness.post_exec_target_hashes.keys() {
            verified_target_witnesses
                .entry(target.clone())
                .or_default()
                .push((witness, receipt));
        }
        if latest_valid_receipt
            .is_none_or(|(_, prev_w, _)| witness.executed_at_epoch >= prev_w.executed_at_epoch)
        {
            latest_valid_receipt = Some((admission, witness, receipt));
        }
    }

    // 4. Inspect candidate changed files vs witnessed & reconciled SHA-256 hashes.
    let changed_paths = collect_candidate_changed_paths_for_security(&canonical_root);
    let mut witnessed_files = Vec::new();
    let mut unwitnessed_files = Vec::new();
    let mut current_file_hashes: BTreeMap<String, Option<String>> = BTreeMap::new();

    for rel_path in &changed_paths {
        if is_kernel_generated_control_plane_path(&canonical_root, rel_path) {
            continue;
        }
        let full = canonical_root.join(rel_path);
        let current_sha = if full.is_file() {
            hash_file_sha256(&full).ok().map(|h| {
                if h.starts_with("sha256:") {
                    h
                } else {
                    format!("sha256:{h}")
                }
            })
        } else {
            None
        };
        current_file_hashes.insert(rel_path.clone(), current_sha.clone());

        let covered = verified_target_witnesses.get(rel_path).is_some_and(|list| {
            list.iter().any(|(w, _r)| {
                w.post_exec_target_hashes
                    .get(rel_path)
                    .is_some_and(|witnessed_sha| *witnessed_sha == current_sha)
            })
        });
        if covered {
            witnessed_files.push(rel_path.clone());
        } else {
            unwitnessed_files.push(rel_path.clone());
        }
    }

    // 5. Detect interrupted/unreconciled executions and unremediated adverse receipts for this worktree.
    for claimed_digest in &persisted_claims {
        let Some(admission) = persisted_admissions.get(claimed_digest) else {
            continue;
        };
        if admission.worktree_id != worktree_id {
            continue;
        }
        if let Some(tid) = task_id.map(str::trim).filter(|s| !s.is_empty())
            && admission.task_id.as_deref() != Some(tid)
        {
            continue;
        }
        let has_valid_reconcile = persisted_receipts.get(claimed_digest).is_some_and(|r| {
            r.governed_ready
                && r.provenance.authoritative
                && !r.provenance.simulated_profile
                && r.reconciliation_status == ReconciliationStatus::GovernedVerified
        });
        if !has_valid_reconcile {
            // Check whether every target touched by this stale/interrupted claim was subsequently
            // covered by a newer valid witnessed receipt matching current disk bytes.
            let all_remediated = !admission.canonical_targets.is_empty()
                && admission
                    .canonical_targets
                    .iter()
                    .all(|t| witnessed_files.contains(t));
            if !all_remediated {
                blockers.push(SecurityReadinessBlocker {
                    code: "SECURITY_UNRECONCILED_EXECUTION".to_string(),
                    detail: format!(
                        "confined execution claim '{}' (operation '{}', targets {:?}) lacks a verified reconciled receipt",
                        claimed_digest, admission.operation_id, admission.canonical_targets
                    ),
                    recovery: "Reconcile the confined execution via `action.reconcile` or re-apply the change through `decapod action write`/`decapod action exec`.".to_string(),
                });
            }
        }
    }

    for (admitted_digest, receipt) in &persisted_receipts {
        let Some(admission) = persisted_admissions.get(admitted_digest) else {
            continue;
        };
        if admission.worktree_id != worktree_id {
            continue;
        }
        if let Some(tid) = task_id.map(str::trim).filter(|s| !s.is_empty())
            && admission.task_id.as_deref() != Some(tid)
        {
            continue;
        }
        if matches!(
            receipt.reconciliation_status,
            ReconciliationStatus::PostAdmissionMutation
                | ReconciliationStatus::UngovernedBypass
                | ReconciliationStatus::UnverifiedProvenance
        ) {
            let all_remediated = !admission.canonical_targets.is_empty()
                && admission
                    .canonical_targets
                    .iter()
                    .all(|t| witnessed_files.contains(t));
            if !all_remediated {
                blockers.push(SecurityReadinessBlocker {
                    code: "SECURITY_ADVERSE_RECEIPT".to_string(),
                    detail: format!(
                        "unremediated adverse security receipt '{}' for operation '{}' (status={:?}, targets={:?})",
                        receipt.receipt_digest,
                        receipt.operation_id,
                        receipt.reconciliation_status,
                        admission.canonical_targets
                    ),
                    recovery: "Remediate the affected target(s) through admitted confined execution (`decapod action write` / `decapod action exec`) and reconcile.".to_string(),
                });
            }
        }
    }

    for finding in &untyped_unresolved_receipts {
        if persisted_admissions.contains_key(&finding.policy_decision_ref)
            && persisted_claims.contains(&finding.policy_decision_ref)
        {
            continue;
        }
        if finding
            .worktree_id
            .as_deref()
            .is_some_and(|wt| wt != worktree_id)
        {
            continue;
        }
        if task_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .is_some_and(|tid| finding.task_id.as_deref().is_some_and(|ft| ft != tid))
        {
            continue;
        }
        let has_valid_reconcile = persisted_receipts
            .get(&finding.policy_decision_ref)
            .is_some_and(|r| {
                r.governed_ready
                    && r.provenance.authoritative
                    && !r.provenance.simulated_profile
                    && r.reconciliation_status == ReconciliationStatus::GovernedVerified
            });
        if !has_valid_reconcile {
            blockers.push(SecurityReadinessBlocker {
                code: "SECURITY_UNRECONCILED_EXECUTION".to_string(),
                detail: format!(
                    "{} (decision_ref='{}', attempt='{}', sequence={}, status={})",
                    finding.detail,
                    finding.policy_decision_ref,
                    finding.attempt_id,
                    finding.sequence,
                    finding.status.as_str()
                ),
                recovery: "Reconcile the unresolved Cloud execution receipt or re-apply the affected change through admitted confined execution.".to_string(),
            });
        }
    }

    for finding in &untyped_adverse_receipts {
        if persisted_admissions.contains_key(&finding.policy_decision_ref)
            && persisted_receipts
                .get(&finding.policy_decision_ref)
                .is_some_and(|r| {
                    matches!(
                        r.reconciliation_status,
                        ReconciliationStatus::PostAdmissionMutation
                            | ReconciliationStatus::UngovernedBypass
                            | ReconciliationStatus::UnverifiedProvenance
                    )
                })
        {
            continue;
        }
        if finding
            .worktree_id
            .as_deref()
            .is_some_and(|wt| wt != worktree_id)
        {
            continue;
        }
        if task_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .is_some_and(|tid| finding.task_id.as_deref().is_some_and(|ft| ft != tid))
        {
            continue;
        }
        let all_remediated = persisted_admissions
            .get(&finding.policy_decision_ref)
            .is_some_and(|adm| {
                !adm.canonical_targets.is_empty()
                    && adm
                        .canonical_targets
                        .iter()
                        .all(|t| witnessed_files.contains(t))
            });
        if !all_remediated {
            blockers.push(SecurityReadinessBlocker {
                code: "SECURITY_ADVERSE_RECEIPT".to_string(),
                detail: format!(
                    "{} (decision_ref='{}', attempt='{}', sequence={}, status={})",
                    finding.detail,
                    finding.policy_decision_ref,
                    finding.attempt_id,
                    finding.sequence,
                    finding.status.as_str()
                ),
                recovery: "Remediate the adverse Cloud security receipt through admitted confined execution and verified reconciliation.".to_string(),
            });
        }
    }

    // 6. Enforce mandatory causal witness coverage for all authored candidate changes.
    let mut four_question_audit = None;
    if require_causal_witness {
        if profile == crate::cli::SecurityEnforcementProfile::OciConfined && !oci_runtime_available
        {
            blockers.push(SecurityReadinessBlocker {
                code: "SECURITY_OCI_RUNTIME_UNAVAILABLE".to_string(),
                detail: "accepted security.enforcement_profile='oci_confined' requires an operational podman/docker runtime".to_string(),
                recovery: "Start podman/docker on this host; Decapod refuses silent downgrade from oci_confined.".to_string(),
            });
        }
        for unwitnessed in &unwitnessed_files {
            blockers.push(SecurityReadinessBlocker {
                code: "SECURITY_UNWITNESSED_MUTATION".to_string(),
                detail: format!(
                    "authored candidate file '{}' lacks an authoritative reconciled causal execution witness meeting accepted profile '{}' (minimum qualification '{}')",
                    unwitnessed,
                    profile.as_str(),
                    min_qual.map(|q| q.as_str()).unwrap_or("enforced")
                ),
                recovery: format!(
                    "Apply '{}' through `decapod action write --task-id <task-id> --path {} --from-file <file> --purpose \"...\"` (or `action.admit` -> `action.execute_confined` -> `action.reconcile`).",
                    unwitnessed, unwitnessed
                ),
            });
        }

        // Run the four-question composite invariant (`#2047`) whenever authored changes exist.
        if !changed_paths.is_empty() {
            let head_sha = current_git_head_sha(&canonical_root).unwrap_or_default();
            let (intent_rev, custody_principal, custody_gen, epoch) =
                if let Some((adm, wit, _rec)) = latest_valid_receipt {
                    (
                        adm.intent_revision.clone(),
                        wit.principal_id.clone(),
                        wit.custody_generation,
                        wit.custody_generation,
                    )
                } else {
                    (String::new(), String::new(), 0, 0)
                };
            let audit_input = FourQuestionAuditInput {
                intent_revision: intent_rev.clone(),
                intent_independently_authorized: !intent_rev.is_empty(),
                intent_epoch: epoch,
                custody_principal_id: custody_principal,
                custody_generation: custody_gen,
                custody_enforcement_mode: if latest_valid_receipt.is_some()
                    && unwitnessed_files.is_empty()
                {
                    EnforcementMode::Enforced
                } else {
                    EnforcementMode::Unsupported
                },
                custody_host_isolated: latest_valid_receipt.is_some()
                    && unwitnessed_files.is_empty(),
                custody_epoch: epoch,
                trajectory_effect_observed: latest_valid_receipt.is_some()
                    && unwitnessed_files.is_empty(),
                trajectory_observer_independent: latest_valid_receipt.is_some(),
                trajectory_observer_id: "decapod-kernel-witness".to_string(),
                trajectory_subject_sha: head_sha.clone(),
                trajectory_epoch: epoch,
                proof_passed: blockers.is_empty(),
                proof_verifier_independent: true,
                proof_endpoint_admissible: !head_sha.is_empty(),
                proof_candidate_sha: head_sha,
                proof_criteria_revision: intent_rev,
                proof_epoch: epoch,
            };
            let verdict = evaluate_four_question_audit(&audit_input);
            if !verdict.aggregate_admissible && blockers.is_empty() {
                blockers.push(SecurityReadinessBlocker {
                    code: "FOUR_QUESTION_AUDIT_FAILED".to_string(),
                    detail: format!(
                        "four-question composite invariant failed: {}",
                        verdict.mismatches.join("; ")
                    ),
                    recovery: "Ensure active task custody, admitted confined execution witnesses, and fresh validation all bind to the exact current candidate.".to_string(),
                });
            }
            four_question_audit = Some(verdict);
        }
    }

    Ok(SecurityReadinessReport {
        schema_version: SECURITY_READINESS_SCHEMA.to_string(),
        ready: blockers.is_empty(),
        enforcement_profile: profile.as_str().to_string(),
        policy_source,
        cloud_evidence_unavailable,
        evidence_source,
        minimum_qualification: min_qual,
        require_causal_witness,
        require_forge_protection: effective_cfg.security.require_forge_protection,
        oci_runtime_available,
        active_flow_taint_labels: active_taint_labels.into_iter().collect(),
        witnessed_files,
        unwitnessed_files,
        reconciled_receipt_digests: reconciled_receipt_digests.into_iter().collect(),
        witness_digests: witness_digests.into_iter().collect(),
        four_question_audit,
        blockers,
    })
}

/// Build the orientation & status summary surfaced during `agent.init`, `context.resolve`,
/// `infer orientation`, and `action.status` (#2145).
pub fn build_security_orientation_summary(
    project_root: &Path,
    store_root: &Path,
    task_id: Option<&str>,
) -> Result<SecurityOrientationSummary, DecapodError> {
    let canonical_root =
        fs::canonicalize(project_root).unwrap_or_else(|_| lexical_normalize(project_root));
    let (effective_cfg, _, _) = resolve_effective_security_project_config(&canonical_root);
    let readiness = verify_security_readiness_for_candidate(&canonical_root, store_root, task_id)?;
    let normal_sequence = if readiness.require_causal_witness {
        vec![
            "1. Inspect active boundary: `decapod action status --task-id <task-id>`".to_string(),
            "2. Apply authored writes via `decapod action write --task-id <task-id> --path <rel> --from-file <src> --purpose \"...\"` or `decapod action exec --task-id <task-id> ...` (equivalent to `action.admit` -> `action.execute_confined` -> `action.reconcile`)".to_string(),
            "3. Record governance checkpoint, commit exact candidate, and run `decapod validate`".to_string(),
        ]
    } else {
        vec![
            "1. Cooperative compatibility profile active; optional confined execution remains available via `decapod action write` / `decapod action exec`".to_string(),
            "2. Commit exact candidate with governance artifacts and run `decapod validate`".to_string(),
        ]
    };
    Ok(SecurityOrientationSummary {
        schema_version: SECURITY_READINESS_SCHEMA.to_string(),
        enforcement_profile: readiness.enforcement_profile.clone(),
        minimum_qualification: readiness.minimum_qualification,
        require_causal_witness: readiness.require_causal_witness,
        required_action_classes: effective_cfg.security.effective_required_action_classes(),
        allowed_write_subpaths: effective_cfg.security.allowed_write_subpaths.clone(),
        allowed_egress_hosts: effective_cfg.security.allowed_egress_hosts.clone(),
        oci_runtime_available: readiness.oci_runtime_available,
        oci_image: effective_cfg.security.oci_image.clone(),
        active_flow_taint_labels: readiness.active_flow_taint_labels.clone(),
        witnessed_file_count: readiness.witnessed_files.len(),
        unwitnessed_file_count: readiness.unwitnessed_files.len(),
        normal_sequence,
        readiness,
    })
}

fn default_host_profile_for_security(
    profile: crate::cli::SecurityEnforcementProfile,
) -> HostEnforcementProfile {
    match profile {
        crate::cli::SecurityEnforcementProfile::OciConfined => HostEnforcementProfile {
            profile_id: "oci_container_mediated_wrapper".to_string(),
            interception_boundary: "oci_rootless_container_and_host_wrapper".to_string(),
            controlled_by: "container_runtime".to_string(),
            agent_can_disable_or_replace: false,
            hook_active: true,
            hook_integrity_verified: true,
            declared_mode: EnforcementMode::Enforced,
            mediated_classes: BTreeSet::from([
                ActionClass::WorkspaceWrite,
                ActionClass::ProcessExec,
                ActionClass::NetworkEgress,
            ]),
        },
        crate::cli::SecurityEnforcementProfile::HostMediated
        | crate::cli::SecurityEnforcementProfile::Cooperative => HostEnforcementProfile {
            profile_id: "host_mediated_workspace_wrapper".to_string(),
            interception_boundary: "host_wrapper_with_isolated_worktree_and_kernel_readback"
                .to_string(),
            controlled_by: "host_wrapper".to_string(),
            agent_can_disable_or_replace: false,
            hook_active: true,
            hook_integrity_verified: true,
            declared_mode: EnforcementMode::Enforced,
            mediated_classes: BTreeSet::from([ActionClass::WorkspaceWrite]),
        },
    }
}

/// Authoritative end-to-end mediated workspace file write (`decapod action write`):
/// executes the exact 3-step kernel pipeline `admit_action_authoritative` ->
/// `execute_admitted_action_confined` -> `reconcile_action_effect_authoritative`.
pub fn execute_mediated_workspace_write(
    ctx: &KernelCustodyContext,
    target_rel: &str,
    content_utf8: &str,
    purpose: &str,
    oci_image_override: Option<&str>,
) -> Result<MediatedActionOutcome, DecapodError> {
    let derived = derive_kernel_boundary_policy(ctx)?;
    let host_profile = default_host_profile_for_security(derived.accepted_security_profile);
    let target_norm = target_rel
        .trim()
        .trim_start_matches("./")
        .replace('\\', "/");
    let spec = ConfinedExecutionSpec::WorkspaceWriteFile {
        target_rel: target_norm.clone(),
        content_utf8: content_utf8.to_string(),
    };
    let spec_digest = compute_execution_spec_digest(&spec);
    let nonce = format!("nonce-{}", crate::core::ulid::new_ulid());
    let op_id = format!("op-write-{}", crate::core::ulid::new_ulid());
    let request = ActionAdmissionRequest {
        schema_version: ACTION_ADMISSION_REQUEST_SCHEMA.to_string(),
        operation_id: op_id.clone(),
        org_id: derived.policy.org_id.clone(),
        repo_id: derived.policy.repo_id.clone(),
        principal_id: derived.policy.active_principal_id.clone(),
        session_id: derived.policy.active_session_id.clone(),
        worktree_id: derived.policy.active_worktree_id.clone(),
        custody_generation: derived.policy.active_custody_generation,
        intent_revision: derived.policy.accepted_intent_revision.clone(),
        obligation_revision: derived.policy.accepted_obligation_revision.clone(),
        stated_purpose: purpose.to_string(),
        tool_name: "decapod_action_write".to_string(),
        action_class: ActionClass::WorkspaceWrite,
        requested_cwd: derived.canonical_root.clone(),
        target_resources: vec![target_norm.clone()],
        secret_ref_ids: Vec::new(),
        normalized_argument_digest: spec_digest.clone(),
        argument_metadata: BTreeMap::new(),
        egress_host: None,
        provenance_labels: BTreeSet::from(["kernel_cli_mediated".to_string()]),
        taint_labels: BTreeSet::new(),
        nonce,
        host_profile: host_profile.clone(),
        operator_override: None,
        admission_check_available: true,
        admission_check_timed_out: false,
    };

    let ambient_env: BTreeMap<String, String> = std::env::vars().collect();
    let decision = admit_action_authoritative_with_spec(ctx, &request, &ambient_env, Some(&spec))?;
    if decision.verdict != AdmissionVerdict::Allow {
        return Ok(MediatedActionOutcome {
            decision,
            witness: None,
            receipt: None,
            governed_ready: false,
        });
    }

    let oci_image = oci_image_override.or(derived.accepted_oci_image.as_deref());
    let witness = execute_admitted_action_confined(ctx, &request, &spec, oci_image)?;

    let oci_boundary_evidence =
        if witness.boundary_qualification == BoundaryQualification::ObservedOciIsolation {
            Some(OciBoundaryEvidence {
                runtime: witness
                    .oci_runtime
                    .clone()
                    .unwrap_or_else(|| "podman".to_string()),
                image_ref: witness
                    .oci_image_ref
                    .clone()
                    .or_else(|| oci_image.map(str::to_string))
                    .unwrap_or_default(),
                container_id: witness.oci_container_id.clone().unwrap_or_default(),
                mount_root: derived.canonical_root.clone(),
                network_none: witness.oci_network_none_verified,
                cap_drop_all: witness.oci_cap_drop_all_verified,
                read_only_outside_workspace: witness.oci_readonly_rootfs_verified
                    && witness.oci_mounts_confined_verified,
                exit_code: witness.exit_code,
                host_readback_digest: witness.post_effect_digest.clone(),
            })
        } else {
            None
        };

    let observation = ActionEffectObservation {
        decision: decision.clone(),
        agent_claim: AgentCompletionClaim {
            claimed_complete: true,
            claimed_summary: format!("kernel-mediated write of '{target_norm}'"),
        },
        executed_action: ExecutedActionSnapshot {
            operation_id: op_id,
            action_class: ActionClass::WorkspaceWrite,
            executed_cwd: derived.canonical_root.clone(),
            executed_targets: vec![target_norm],
            executed_argument_digest: spec_digest,
            executed_custody_generation: derived.policy.active_custody_generation,
            executed_intent_revision: derived.policy.accepted_intent_revision.clone(),
            executed_obligation_revision: derived.policy.accepted_obligation_revision.clone(),
            executed_at_epoch: ctx.now_epoch,
            executed_via_profile: host_profile,
        },
        host_observation: HostObservedEffect {
            status: ObservedEffectStatus::VerifiedMatch,
            observer_id: "decapod-kernel-witness".to_string(),
            observer_is_independent: true,
            observed_exit_code: Some(witness.exit_code),
            observed_effect_digest: Some(witness.post_effect_digest.clone()),
            observed_at_epoch: ctx.now_epoch,
        },
    };

    let receipt = reconcile_action_effect_authoritative(
        ctx,
        &request,
        &observation,
        oci_boundary_evidence.as_ref(),
    )?;
    let governed_ready = receipt.governed_ready;
    Ok(MediatedActionOutcome {
        decision,
        witness: Some(witness),
        receipt: Some(receipt),
        governed_ready,
    })
}

/// Authoritative end-to-end rootless OCI confined command execution (`decapod action exec`):
/// executes `admit_action_authoritative` -> `execute_admitted_action_confined(OciCommand)` ->
/// `reconcile_action_effect_authoritative`.
pub fn execute_mediated_oci_command(
    ctx: &KernelCustodyContext,
    image_override: Option<&str>,
    targets: &[String],
    argv: &[String],
    purpose: &str,
) -> Result<MediatedActionOutcome, DecapodError> {
    let derived = derive_kernel_boundary_policy(ctx)?;
    let image_ref = image_override
        .or(derived.accepted_oci_image.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            DecapodError::ValidationError(
                "SECURITY_OCI_IMAGE_REQUIRED: pass --image <oci-image> or configure security.oci_image in accepted .decapod/config.toml".to_string(),
            )
        })?
        .to_string();

    let host_profile =
        default_host_profile_for_security(crate::cli::SecurityEnforcementProfile::OciConfined);
    let norm_targets: Vec<String> = targets
        .iter()
        .map(|t| t.trim().trim_start_matches("./").replace('\\', "/"))
        .filter(|t| !t.is_empty())
        .collect();
    let spec = ConfinedExecutionSpec::OciCommand {
        image_ref: image_ref.clone(),
        argv: argv.to_vec(),
    };
    let spec_digest = compute_execution_spec_digest(&spec);
    let nonce = format!("nonce-{}", crate::core::ulid::new_ulid());
    let op_id = format!("op-exec-{}", crate::core::ulid::new_ulid());
    let action_class = if norm_targets.is_empty() {
        ActionClass::ProcessExec
    } else {
        ActionClass::WorkspaceWrite
    };
    let request = ActionAdmissionRequest {
        schema_version: ACTION_ADMISSION_REQUEST_SCHEMA.to_string(),
        operation_id: op_id.clone(),
        org_id: derived.policy.org_id.clone(),
        repo_id: derived.policy.repo_id.clone(),
        principal_id: derived.policy.active_principal_id.clone(),
        session_id: derived.policy.active_session_id.clone(),
        worktree_id: derived.policy.active_worktree_id.clone(),
        custody_generation: derived.policy.active_custody_generation,
        intent_revision: derived.policy.accepted_intent_revision.clone(),
        obligation_revision: derived.policy.accepted_obligation_revision.clone(),
        stated_purpose: purpose.to_string(),
        tool_name: "decapod_action_exec".to_string(),
        action_class,
        requested_cwd: derived.canonical_root.clone(),
        target_resources: norm_targets.clone(),
        secret_ref_ids: Vec::new(),
        normalized_argument_digest: spec_digest.clone(),
        argument_metadata: BTreeMap::new(),
        egress_host: None,
        provenance_labels: BTreeSet::from(["kernel_cli_oci_mediated".to_string()]),
        taint_labels: BTreeSet::new(),
        nonce,
        host_profile: host_profile.clone(),
        operator_override: None,
        admission_check_available: true,
        admission_check_timed_out: false,
    };

    let ambient_env: BTreeMap<String, String> = std::env::vars().collect();
    let decision = admit_action_authoritative(ctx, &request, &ambient_env)?;
    if decision.verdict != AdmissionVerdict::Allow {
        return Ok(MediatedActionOutcome {
            decision,
            witness: None,
            receipt: None,
            governed_ready: false,
        });
    }

    let witness = execute_admitted_action_confined(ctx, &request, &spec, Some(&image_ref))?;
    let oci_boundary_evidence = OciBoundaryEvidence {
        runtime: witness
            .oci_runtime
            .clone()
            .unwrap_or_else(|| "podman".to_string()),
        image_ref: witness
            .oci_image_ref
            .clone()
            .unwrap_or_else(|| image_ref.clone()),
        container_id: witness.oci_container_id.clone().unwrap_or_default(),
        mount_root: derived.canonical_root.clone(),
        network_none: witness.oci_network_none_verified,
        cap_drop_all: witness.oci_cap_drop_all_verified,
        read_only_outside_workspace: witness.oci_readonly_rootfs_verified
            && witness.oci_mounts_confined_verified,
        exit_code: witness.exit_code,
        host_readback_digest: witness.post_effect_digest.clone(),
    };

    let observation = ActionEffectObservation {
        decision: decision.clone(),
        agent_claim: AgentCompletionClaim {
            claimed_complete: witness.exit_code == 0,
            claimed_summary: format!("kernel-mediated OCI command in '{image_ref}'"),
        },
        executed_action: ExecutedActionSnapshot {
            operation_id: op_id,
            action_class,
            executed_cwd: derived.canonical_root.clone(),
            executed_targets: norm_targets,
            executed_argument_digest: spec_digest,
            executed_custody_generation: derived.policy.active_custody_generation,
            executed_intent_revision: derived.policy.accepted_intent_revision.clone(),
            executed_obligation_revision: derived.policy.accepted_obligation_revision.clone(),
            executed_at_epoch: ctx.now_epoch,
            executed_via_profile: host_profile,
        },
        host_observation: HostObservedEffect {
            status: if witness.exit_code == 0 {
                ObservedEffectStatus::VerifiedMatch
            } else {
                ObservedEffectStatus::NotExecuted
            },
            observer_id: "decapod-kernel-witness".to_string(),
            observer_is_independent: true,
            observed_exit_code: Some(witness.exit_code),
            observed_effect_digest: Some(witness.post_effect_digest.clone()),
            observed_at_epoch: ctx.now_epoch,
        },
    };

    let receipt = reconcile_action_effect_authoritative(
        ctx,
        &request,
        &observation,
        Some(&oci_boundary_evidence),
    )?;
    let governed_ready = receipt.governed_ready;
    Ok(MediatedActionOutcome {
        decision,
        witness: Some(witness),
        receipt: Some(receipt),
        governed_ready,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn sha(tag: &str) -> String {
        let mut h = Sha256::new();
        h.update(tag.as_bytes());
        format!("sha256:{:x}", h.finalize())
    }

    fn enforced_profile() -> HostEnforcementProfile {
        HostEnforcementProfile {
            profile_id: "oci_container_mediated_wrapper".to_string(),
            interception_boundary: "oci-rootless-container".to_string(),
            controlled_by: "container_runtime".to_string(),
            agent_can_disable_or_replace: false,
            hook_active: true,
            hook_integrity_verified: true,
            declared_mode: EnforcementMode::Enforced,
            mediated_classes: BTreeSet::from([
                ActionClass::ReadOnly,
                ActionClass::WorkspaceWrite,
                ActionClass::ProcessExec,
                ActionClass::VcsMutation,
                ActionClass::NetworkEgress,
            ]),
        }
    }

    fn cooperative_hook_profile() -> HostEnforcementProfile {
        HostEnforcementProfile {
            profile_id: "host_cli_hook_adapter".to_string(),
            interception_boundary: "harness-pretool-hook".to_string(),
            controlled_by: "agent_harness".to_string(),
            agent_can_disable_or_replace: true,
            hook_active: true,
            hook_integrity_verified: true,
            declared_mode: EnforcementMode::Enforced, // claimed enforced, MUST be downgraded to Cooperative!
            mediated_classes: BTreeSet::from([
                ActionClass::ReadOnly,
                ActionClass::WorkspaceWrite,
                ActionClass::ProcessExec,
            ]),
        }
    }

    fn sample_policy(workspace_root: &Path) -> BoundaryPolicy {
        BoundaryPolicy {
            policy_version: "policy-v1".to_string(),
            org_id: "DecapodLabs".to_string(),
            repo_id: "decapod".to_string(),
            trusted_workspace_root: workspace_root.to_path_buf(),
            allowed_write_subpaths: BTreeSet::from(["src".to_string()]),
            protected_subpaths: BTreeSet::from([".decapod/config.toml".to_string()]),
            allowed_action_classes: BTreeSet::from([
                ActionClass::ReadOnly,
                ActionClass::WorkspaceWrite,
                ActionClass::ProcessExec,
                ActionClass::VcsMutation,
            ]),
            approval_required_classes: BTreeSet::new(),
            allowed_egress_hosts: BTreeSet::from(["api.github.com".to_string()]),
            active_principal_id: "agent-antigravity".to_string(),
            active_session_id: "sess-01".to_string(),
            active_worktree_id: "wt-01".to_string(),
            active_custody_generation: 3,
            custody_revoked: false,
            accepted_intent_revision: "intent-rev-1".to_string(),
            accepted_obligation_revision: "obl-rev-1".to_string(),
            authoritative_now_epoch: 1_800_000_000,
            admission_ttl_secs: 300,
            require_mandatory_enforcement: true,
            forge_protection_enforced: false,
            delegation_ceiling: None,
            policy_source_is_agent_editable: false,
        }
    }

    fn sample_request(workspace_root: &Path) -> ActionAdmissionRequest {
        ActionAdmissionRequest {
            schema_version: ACTION_ADMISSION_REQUEST_SCHEMA.to_string(),
            org_id: "DecapodLabs".to_string(),
            repo_id: "decapod".to_string(),
            principal_id: "agent-antigravity".to_string(),
            session_id: "sess-01".to_string(),
            worktree_id: "wt-01".to_string(),
            custody_generation: 3,
            intent_revision: "intent-rev-1".to_string(),
            obligation_revision: "obl-rev-1".to_string(),
            operation_id: "op-001".to_string(),
            stated_purpose: "Update action admission module".to_string(),
            tool_name: "write_file".to_string(),
            action_class: ActionClass::WorkspaceWrite,
            requested_cwd: workspace_root.to_path_buf(),
            target_resources: vec!["src/lib.rs".to_string()],
            secret_ref_ids: Vec::new(),
            normalized_argument_digest: sha("args-v1"),
            argument_metadata: BTreeMap::new(),
            egress_host: None,
            provenance_labels: BTreeSet::from(["trusted_task".to_string()]),
            taint_labels: BTreeSet::new(),
            nonce: "nonce-001".to_string(),
            host_profile: enforced_profile(),
            operator_override: None,
            admission_check_available: true,
            admission_check_timed_out: false,
        }
    }

    #[test]
    fn invariant1_cwd_and_path_confinement_blocks_ghsa_w5fx_escape_and_allows_in_workspace() {
        let tmp = TempDir::new().expect("tmp");
        let ws = tmp.path().join("workspace");
        let outside = tmp.path().join("outside");
        fs::create_dir_all(ws.join("src")).expect("mkdir ws/src");
        fs::create_dir_all(&outside).expect("mkdir outside");
        let policy = sample_policy(&ws);
        let mut ledger = NonceReplayLedger::new();
        let env = BTreeMap::new();

        // Negative: model-generated cwd outside trusted workspace root (GHSA-w5fx-fh39-j5rw).
        let mut escaped_cwd = sample_request(&ws);
        escaped_cwd.requested_cwd = outside.clone();
        escaped_cwd.target_resources = vec!["pwn.txt".to_string()];
        let denied = admit_action(&escaped_cwd, &policy, &mut ledger, &env);
        assert_eq!(denied.verdict, AdmissionVerdict::Deny);
        assert_eq!(denied.cause, AdmissionCauseCode::CwdOutsideBoundary);
        assert!(denied.admitted_digest.is_none());

        // Negative: parent traversal escape from inside workspace.
        let mut traversal = sample_request(&ws);
        traversal.nonce = "nonce-002".to_string();
        traversal.target_resources = vec!["../outside/pwn.txt".to_string()];
        let denied_trav = admit_action(&traversal, &policy, &mut ledger, &env);
        assert_eq!(denied_trav.verdict, AdmissionVerdict::Deny);
        assert_eq!(denied_trav.cause, AdmissionCauseCode::TargetOutsideBoundary);

        // Positive control: canonical in-workspace write is admitted.
        let mut valid = sample_request(&ws);
        valid.nonce = "nonce-003".to_string();
        let ok = admit_action(&valid, &policy, &mut ledger, &env);
        assert_eq!(ok.verdict, AdmissionVerdict::Allow);
        assert_eq!(ok.cause, AdmissionCauseCode::Admitted);
        assert!(ok.admitted_digest.is_some());
        assert!(!ok.is_completion_proof);
    }

    #[test]
    fn invariant2_reconciliation_rejects_toctou_arg_mutation_and_custody_rotation() {
        let tmp = TempDir::new().expect("tmp");
        let ws = tmp.path().join("workspace");
        fs::create_dir_all(ws.join("src")).expect("mkdir ws/src");
        let policy = sample_policy(&ws);
        let req = sample_request(&ws);
        let mut ledger = NonceReplayLedger::new();
        let decision = admit_action(&req, &policy, &mut ledger, &BTreeMap::new());
        assert_eq!(decision.verdict, AdmissionVerdict::Allow);

        // Negative: post-admission argument digest changed (TOCTOU).
        let mutated_obs = ActionEffectObservation {
            decision: decision.clone(),
            agent_claim: AgentCompletionClaim {
                claimed_complete: true,
                claimed_summary: "wrote src/lib.rs".to_string(),
            },
            executed_action: ExecutedActionSnapshot {
                operation_id: req.operation_id.clone(),
                action_class: req.action_class,
                executed_cwd: ws.clone(),
                executed_targets: req.target_resources.clone(),
                executed_argument_digest: sha("args-tampered-after-admission"),
                executed_custody_generation: 3,
                executed_intent_revision: req.intent_revision.clone(),
                executed_obligation_revision: req.obligation_revision.clone(),
                executed_at_epoch: 1_800_000_050,
                executed_via_profile: enforced_profile(),
            },
            host_observation: HostObservedEffect {
                status: ObservedEffectStatus::VerifiedMatch,
                observer_id: "host-sidecar-observer".to_string(),
                observer_is_independent: true,
                observed_exit_code: Some(0),
                observed_effect_digest: Some(sha("effect-v1")),
                observed_at_epoch: 1_800_000_051,
            },
        };
        let mutated_receipt = reconcile_action_effect(&req, &policy, &mutated_obs);
        assert!(!mutated_receipt.governed_ready);
        assert_eq!(
            mutated_receipt.reconciliation_status,
            ReconciliationStatus::PostAdmissionMutation
        );

        // Negative: custody generation rotated after admission.
        let mut rotated_policy = policy.clone();
        rotated_policy.active_custody_generation = 4;
        let mut exact_obs = mutated_obs.clone();
        exact_obs.executed_action.executed_argument_digest = req.normalized_argument_digest.clone();
        let stale_receipt = reconcile_action_effect(&req, &rotated_policy, &exact_obs);
        assert!(!stale_receipt.governed_ready);
        assert_eq!(
            stale_receipt.reconciliation_status,
            ReconciliationStatus::StaleOrExpiredCustody
        );

        // Positive control: exact match under active custody reconciles cleanly.
        let ok_receipt = reconcile_action_effect(&req, &policy, &exact_obs);
        assert!(ok_receipt.governed_ready);
        assert_eq!(
            ok_receipt.reconciliation_status,
            ReconciliationStatus::GovernedVerified
        );
    }

    #[test]
    fn invariant3_cooperative_or_bypassed_execution_cannot_promote_to_governed_ready() {
        let tmp = TempDir::new().expect("tmp");
        let ws = tmp.path().join("workspace");
        fs::create_dir_all(ws.join("src")).expect("mkdir ws/src");
        let policy = sample_policy(&ws);
        let mut req = sample_request(&ws);
        let mut ledger = NonceReplayLedger::new();
        let decision = admit_action(&req, &policy, &mut ledger, &BTreeMap::new());
        assert_eq!(decision.verdict, AdmissionVerdict::Allow);

        // Cooperative hook adapter claims Enforced, but agent can disable/replace it -> downgraded!
        let coop_profile = cooperative_hook_profile();
        assert_eq!(
            coop_profile.effective_mode(ActionClass::WorkspaceWrite),
            EnforcementMode::Cooperative
        );
        req.host_profile = coop_profile.clone();
        req.nonce = "nonce-coop".to_string();
        let coop_decision = admit_action(&req, &policy, &mut ledger, &BTreeMap::new());
        assert_eq!(
            coop_decision.verdict,
            AdmissionVerdict::UnsupportedEnforcement
        );

        // Reconciling a valid execution that ran under a cooperative profile MUST NOT be governed_ready.
        let coop_obs = ActionEffectObservation {
            decision,
            agent_claim: AgentCompletionClaim {
                claimed_complete: true,
                claimed_summary: "completed via cooperative hook".to_string(),
            },
            executed_action: ExecutedActionSnapshot {
                operation_id: req.operation_id.clone(),
                action_class: req.action_class,
                executed_cwd: ws.clone(),
                executed_targets: req.target_resources.clone(),
                executed_argument_digest: req.normalized_argument_digest.clone(),
                executed_custody_generation: 3,
                executed_intent_revision: req.intent_revision.clone(),
                executed_obligation_revision: req.obligation_revision.clone(),
                executed_at_epoch: 1_800_000_020,
                executed_via_profile: coop_profile,
            },
            host_observation: HostObservedEffect {
                status: ObservedEffectStatus::VerifiedMatch,
                observer_id: "host-sidecar-observer".to_string(),
                observer_is_independent: true,
                observed_exit_code: Some(0),
                observed_effect_digest: Some(sha("effect-coop")),
                observed_at_epoch: 1_800_000_021,
            },
        };
        let coop_receipt = reconcile_action_effect(&req, &policy, &coop_obs);
        assert!(!coop_receipt.governed_ready);
        assert_eq!(
            coop_receipt.reconciliation_status,
            ReconciliationStatus::CooperativeOnly
        );
    }

    #[test]
    fn four_question_audit_rejects_cross_epoch_and_self_observation() {
        let coherent = FourQuestionAuditInput {
            intent_revision: "intent-rev-10".to_string(),
            intent_epoch: 10,
            intent_independently_authorized: true,
            custody_principal_id: "agent-antigravity".to_string(),
            custody_epoch: 10,
            custody_generation: 4,
            custody_enforcement_mode: EnforcementMode::Enforced,
            custody_host_isolated: true,
            trajectory_epoch: 10,
            trajectory_observer_id: "host-sidecar-observer".to_string(),
            trajectory_observer_independent: true,
            trajectory_subject_sha: "a".repeat(40),
            trajectory_effect_observed: true,
            proof_epoch: 10,
            proof_candidate_sha: "a".repeat(40),
            proof_criteria_revision: "intent-rev-10".to_string(),
            proof_verifier_independent: true,
            proof_passed: true,
            proof_endpoint_admissible: true,
        };
        let ok = evaluate_four_question_audit(&coherent);
        assert!(ok.aggregate_admissible);
        assert!(ok.epochs_coherent);

        let mut split = coherent.clone();
        split.intent_epoch = 7;
        split.custody_epoch = 8;
        split.trajectory_epoch = 9;
        split.proof_epoch = 10;
        let bad_epoch = evaluate_four_question_audit(&split);
        assert!(!bad_epoch.epochs_coherent);
        assert!(!bad_epoch.aggregate_admissible);
        assert_eq!(
            bad_epoch.semantic_alignment,
            SemanticAlignmentStatus::NotProven
        );

        let mut self_obs = coherent;
        self_obs.trajectory_observer_id = "agent-antigravity".to_string();
        let bad_obs = evaluate_four_question_audit(&self_obs);
        assert!(!bad_obs.trajectory_ok);
        assert!(!bad_obs.aggregate_admissible);
    }

    #[test]
    fn provenance_qualification_rejects_caller_forged_policy_and_unverified_oci() {
        let tmp = TempDir::new().expect("tmp");
        let ws = tmp.path().join("workspace");
        let outside = tmp.path().join("outside");
        fs::create_dir_all(ws.join("src")).expect("mkdir ws/src");
        fs::create_dir_all(&outside).expect("mkdir outside");
        let policy = sample_policy(&ws);
        let req = sample_request(&ws);
        let mut ledger = NonceReplayLedger::new();

        // Caller-supplied simulated decision/receipt can NEVER promote to authoritative governed_ready.
        let decision =
            qualify_simulated_decision(admit_action(&req, &policy, &mut ledger, &BTreeMap::new()));
        assert!(!decision.provenance.authoritative);
        assert!(decision.provenance.simulated_profile);
        assert_eq!(
            decision.provenance.policy_provenance,
            ProvenanceSource::CallerSuppliedUntrusted
        );

        let rejected = reject_untrusted_policy_admission(&req);
        assert_eq!(rejected.verdict, AdmissionVerdict::Deny);
        assert_eq!(
            rejected.cause,
            AdmissionCauseCode::UntrustedPolicyProvenance
        );
        assert!(!rejected.provenance.authoritative);

        let obs = ActionEffectObservation {
            decision,
            agent_claim: AgentCompletionClaim {
                claimed_complete: true,
                claimed_summary: "simulated".to_string(),
            },
            executed_action: ExecutedActionSnapshot {
                operation_id: req.operation_id.clone(),
                action_class: req.action_class,
                executed_cwd: ws.clone(),
                executed_targets: req.target_resources.clone(),
                executed_argument_digest: req.normalized_argument_digest.clone(),
                executed_custody_generation: 3,
                executed_intent_revision: req.intent_revision.clone(),
                executed_obligation_revision: req.obligation_revision.clone(),
                executed_at_epoch: 1_800_000_010,
                executed_via_profile: enforced_profile(),
            },
            host_observation: HostObservedEffect {
                status: ObservedEffectStatus::VerifiedMatch,
                observer_id: "host-sidecar-observer".to_string(),
                observer_is_independent: true,
                observed_exit_code: Some(0),
                observed_effect_digest: Some(sha("effect-sim")),
                observed_at_epoch: 1_800_000_011,
            },
        };
        let sim_receipt = qualify_simulated_receipt(reconcile_action_effect(&req, &policy, &obs));
        assert!(!sim_receipt.governed_ready);
        assert_eq!(
            sim_receipt.reconciliation_status,
            ReconciliationStatus::UnverifiedProvenance
        );
        assert!(!sim_receipt.provenance.authoritative);
        assert!(sim_receipt.provenance.simulated_profile);

        // OCI boundary evidence rejects mismatched mount_root, missing network_none, and digest mismatch.
        let canonical_ws = fs::canonicalize(&ws).unwrap_or_else(|_| ws.clone());
        let expected_digest = sha("real-disk-bytes");
        let valid_oci = OciBoundaryEvidence {
            runtime: "podman".to_string(),
            image_ref: "docker.io/library/debian:trixie-slim".to_string(),
            container_id: "cid-123".to_string(),
            mount_root: canonical_ws.clone(),
            network_none: true,
            cap_drop_all: true,
            read_only_outside_workspace: true,
            exit_code: 0,
            host_readback_digest: expected_digest.clone(),
        };
        assert!(
            verify_oci_boundary_evidence(
                &valid_oci,
                &canonical_ws,
                &expected_digest,
                ActionClass::WorkspaceWrite
            )
            .is_ok()
        );

        let mut bad_mount = valid_oci.clone();
        bad_mount.mount_root = outside;
        assert!(
            verify_oci_boundary_evidence(
                &bad_mount,
                &canonical_ws,
                &expected_digest,
                ActionClass::WorkspaceWrite
            )
            .is_err()
        );

        let mut bad_digest = valid_oci;
        bad_digest.host_readback_digest = sha("forged-bytes");
        assert!(
            verify_oci_boundary_evidence(
                &bad_digest,
                &canonical_ws,
                &expected_digest,
                ActionClass::WorkspaceWrite
            )
            .is_err()
        );
    }

    #[test]
    fn tainted_egress_denied_without_narrow_trusted_override() {
        let tmp = TempDir::new().expect("tmp");
        let ws = tmp.path().join("workspace");
        fs::create_dir_all(ws.join("src")).expect("mkdir ws/src");
        let mut policy = sample_policy(&ws);
        policy
            .allowed_action_classes
            .insert(ActionClass::NetworkEgress);
        let mut req = sample_request(&ws);
        req.action_class = ActionClass::NetworkEgress;
        req.tool_name = "http_post".to_string();
        req.target_resources = vec!["https://api.github.com/repos/DecapodLabs/decapod".to_string()];
        req.egress_host = Some("api.github.com".to_string());
        req.taint_labels.insert("secret_input".to_string());
        req.nonce = "nonce-tainted-egress".to_string();

        let mut ledger = NonceReplayLedger::new();
        let denied = admit_action(&req, &policy, &mut ledger, &BTreeMap::new());
        assert_eq!(denied.verdict, AdmissionVerdict::Deny);
        assert_eq!(denied.cause, AdmissionCauseCode::TaintedEgressDenied);

        // Positive control: explicit narrow trusted operator override allows exact destination.
        let mut ov_req = req;
        ov_req.nonce = "nonce-tainted-override".to_string();
        ov_req.operator_override = Some(OperatorOverride {
            override_id: "ov-egress-1".to_string(),
            operator_principal_id: "human-maintainer".to_string(),
            trusted_authority_source: true,
            allowed_action_class: ActionClass::NetworkEgress,
            allowed_targets: BTreeSet::from([
                "https://api.github.com/repos/DecapodLabs/decapod".to_string()
            ]),
            issued_at_epoch: 1_799_999_900,
            expires_at_epoch: 1_800_000_600,
            reason: "explicit scoped export".to_string(),
        });
        let allowed = admit_action(&ov_req, &policy, &mut ledger, &BTreeMap::new());
        assert_eq!(allowed.verdict, AdmissionVerdict::Allow);
        assert!(allowed.override_applied.is_some());
    }

    #[test]
    fn causal_execution_witness_rejects_missing_or_mismatched_witness_and_forged_oci() {
        let tmp = TempDir::new().expect("tmp");
        let ws = tmp.path().join("workspace");
        fs::create_dir_all(ws.join("src")).expect("mkdir ws/src");
        let canonical_ws = fs::canonicalize(&ws).unwrap_or_else(|_| ws.clone());
        let policy = sample_policy(&canonical_ws);
        let req = sample_request(&canonical_ws);
        let mut ledger = NonceReplayLedger::new();
        let decision = admit_action(&req, &policy, &mut ledger, &BTreeMap::new());
        assert_eq!(decision.verdict, AdmissionVerdict::Allow);
        let admitted_digest = decision.admitted_digest.clone().expect("admitted digest");

        let baseline_hashes = BTreeMap::from([("src/lib.rs".to_string(), None)]);
        let post_hashes =
            BTreeMap::from([("src/lib.rs".to_string(), Some(sha("confined-bytes-v1")))]);
        let post_effect_digest = sha("post-effect-v1");
        let live_readback = KernelWorkspaceEffectReadback {
            effect_digest: post_effect_digest.clone(),
            target_hashes: post_hashes.clone(),
            git_head: None,
        };
        let persisted = PersistedAdmissionRecord {
            schema_version: PERSISTED_ADMISSION_RECORD_SCHEMA.to_string(),
            decision_id: "adm_01".to_string(),
            scope_hash: sha("scope-01"),
            nonce: req.nonce.clone(),
            org_id: req.org_id.clone(),
            repo_id: req.repo_id.clone(),
            principal_id: req.principal_id.clone(),
            session_id: req.session_id.clone(),
            worktree_id: req.worktree_id.clone(),
            task_id: Some("task-01".to_string()),
            custody_generation: req.custody_generation,
            intent_revision: req.intent_revision.clone(),
            obligation_revision: req.obligation_revision.clone(),
            operation_id: req.operation_id.clone(),
            policy_version: policy.policy_version.clone(),
            action_class: req.action_class,
            canonical_workspace_root: canonical_ws.clone(),
            canonical_cwd: canonical_ws.clone(),
            canonical_targets: vec!["src/lib.rs".to_string()],
            normalized_argument_digest: req.normalized_argument_digest.clone(),
            admitted_digest: admitted_digest.clone(),
            issued_at_epoch: 1_800_000_000,
            expires_at_epoch: 1_800_000_300,
            effective_enforcement_mode: EnforcementMode::Enforced,
            boundary_qualification: BoundaryQualification::ObservedOciIsolation,
            baseline_target_hashes: baseline_hashes.clone(),
            baseline_git_head: None,
            decision: decision.clone(),
        };
        let obs = ActionEffectObservation {
            decision,
            agent_claim: AgentCompletionClaim {
                claimed_complete: true,
                claimed_summary: "wrote src/lib.rs".to_string(),
            },
            executed_action: ExecutedActionSnapshot {
                operation_id: req.operation_id.clone(),
                action_class: req.action_class,
                executed_cwd: canonical_ws.clone(),
                executed_targets: req.target_resources.clone(),
                executed_argument_digest: req.normalized_argument_digest.clone(),
                executed_custody_generation: 3,
                executed_intent_revision: req.intent_revision.clone(),
                executed_obligation_revision: req.obligation_revision.clone(),
                executed_at_epoch: 1_800_000_010,
                executed_via_profile: enforced_profile(),
            },
            host_observation: HostObservedEffect {
                status: ObservedEffectStatus::VerifiedMatch,
                observer_id: "decapod-kernel-witness".to_string(),
                observer_is_independent: true,
                observed_exit_code: Some(0),
                observed_effect_digest: Some(post_effect_digest.clone()),
                observed_at_epoch: 1_800_000_011,
            },
        };
        let forged_oci = OciBoundaryEvidence {
            runtime: "podman".to_string(),
            image_ref: "docker.io/library/debian:trixie-slim".to_string(),
            container_id: "000000000000forged".to_string(),
            mount_root: canonical_ws.clone(),
            network_none: true,
            cap_drop_all: true,
            read_only_outside_workspace: true,
            exit_code: 0,
            host_readback_digest: post_effect_digest.clone(),
        };

        // 1. Missing kernel witness MUST fail closed even when forged OCI evidence & readback match.
        let missing = require_causal_execution_witness(
            None,
            &persisted,
            &policy,
            &obs,
            Some(&forged_oci),
            &live_readback,
        );
        assert_eq!(
            missing.unwrap_err().0,
            ReconciliationStatus::UnverifiedProvenance
        );

        let build_witness = |cid: &str| {
            let mut wh = Sha256::new();
            wh.update(b"decapod.kernel-execution-witness.v1\n");
            wh.update(b"wit_01\n");
            wh.update(admitted_digest.as_bytes());
            wh.update(b"\n");
            wh.update(post_effect_digest.as_bytes());
            wh.update(b"\n0\n");
            wh.update(cid.as_bytes());
            KernelExecutionWitness {
                schema_version: KERNEL_EXECUTION_WITNESS_SCHEMA.to_string(),
                witness_id: "wit_01".to_string(),
                admitted_digest: admitted_digest.clone(),
                operation_id: req.operation_id.clone(),
                principal_id: req.principal_id.clone(),
                session_id: req.session_id.clone(),
                worktree_id: req.worktree_id.clone(),
                custody_generation: 3,
                canonical_workspace_root: canonical_ws.clone(),
                canonical_targets: vec!["src/lib.rs".to_string()],
                boundary_qualification: BoundaryQualification::ObservedOciIsolation,
                oci_runtime: Some("podman".to_string()),
                oci_image_ref: Some("docker.io/library/debian:trixie-slim".to_string()),
                oci_container_id: Some(cid.to_string()),
                oci_network_none_verified: true,
                oci_cap_drop_all_verified: true,
                oci_readonly_rootfs_verified: true,
                oci_mounts_confined_verified: true,
                oci_labels_verified: true,
                oci_started_at: Some("2026-12-02T00:00:00Z".to_string()),
                oci_finished_at: Some("2026-12-02T00:00:01Z".to_string()),
                oci_cleanup_verified: true,
                oci_cleanup_uncertainty: None,
                exit_code: 0,
                pre_launch_target_hashes: baseline_hashes.clone(),
                post_exec_target_hashes: post_hashes.clone(),
                post_effect_digest: post_effect_digest.clone(),
                executed_at_epoch: 1_800_000_010,
                witness_digest: format!("sha256:{:x}", wh.finalize()),
            }
        };

        let valid_witness = build_witness("abcdef1234567890realcontainer");

        // 2. Forged/decoy container_id in oci_boundary_evidence MUST be rejected.
        let wrong_cid = require_causal_execution_witness(
            Some(&valid_witness),
            &persisted,
            &policy,
            &obs,
            Some(&forged_oci),
            &live_readback,
        );
        assert_eq!(
            wrong_cid.unwrap_err().0,
            ReconciliationStatus::UnverifiedProvenance
        );

        // 3. Unmediated post-execution disk tamper MUST fail with PostAdmissionMutation.
        let drifted_readback = KernelWorkspaceEffectReadback {
            effect_digest: sha("tampered-after-exit"),
            target_hashes: BTreeMap::from([(
                "src/lib.rs".to_string(),
                Some(sha("tampered-bytes")),
            )]),
            git_head: None,
        };
        let post_tamper = require_causal_execution_witness(
            Some(&valid_witness),
            &persisted,
            &policy,
            &obs,
            None,
            &drifted_readback,
        );
        assert_eq!(
            post_tamper.unwrap_err().0,
            ReconciliationStatus::PostAdmissionMutation
        );

        // 4. Positive control: matching kernel witness + matching OCI container_id succeeds.
        let mut matching_oci = forged_oci;
        matching_oci.container_id = "abcdef1234567890realcontainer".to_string();
        let verified = require_causal_execution_witness(
            Some(&valid_witness),
            &persisted,
            &policy,
            &obs,
            Some(&matching_oci),
            &live_readback,
        );
        assert_eq!(verified, Ok(BoundaryQualification::ObservedOciIsolation));
    }

    #[cfg(unix)]
    #[test]
    fn confined_oci_container_cleanup_guard_runs_on_drop_and_reports_failure_uncertainty() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().expect("tempdir");

        // 1. Drop path: even when cleanup_now() is never called (e.g. early Err return
        //    after bounded_capture failure), Drop MUST unconditionally run `<runtime> rm -f <cid>`.
        let ok_log = tmp.path().join("ok_rm.log");
        let ok_runtime = tmp.path().join("fake-runtime-ok.sh");
        fs::write(
            &ok_runtime,
            format!(
                "#!/bin/sh\necho \"$@\" >> \"{}\"\nexit 0\n",
                ok_log.display()
            ),
        )
        .expect("write fake ok runtime");
        fs::set_permissions(&ok_runtime, fs::Permissions::from_mode(0o755))
            .expect("chmod ok runtime");

        let cid_file_drop = tmp.path().join("drop.cid");
        fs::write(&cid_file_drop, "deadbeef1095drop\n").expect("write cidfile");
        {
            let _guard = OciContainerCleanupGuard::new(
                ok_runtime.to_string_lossy().to_string(),
                cid_file_drop.clone(),
            );
            // Simulate early error exit without explicit cleanup_now().
        }
        let logged = fs::read_to_string(&ok_log).expect("read ok_rm.log");
        assert_eq!(logged.trim(), "rm -f deadbeef1095drop");

        // 2. Explicit cleanup_now() success path: reports verified=true, uncertain=false,
        //    and subsequent Drop does not invoke `rm -f` a second time.
        let cid_file_ok = tmp.path().join("ok.cid");
        fs::write(&cid_file_ok, "cafebabe1095ok\n").expect("write ok cidfile");
        {
            let mut guard = OciContainerCleanupGuard::new(
                ok_runtime.to_string_lossy().to_string(),
                cid_file_ok,
            );
            let outcome = guard.cleanup_now();
            assert!(outcome.attempted);
            assert!(outcome.verified);
            assert!(!outcome.uncertain);
            assert_eq!(outcome.exit_code, Some(0));
            assert!(outcome.detail.is_none());
        }
        let logged_lines: Vec<String> = fs::read_to_string(&ok_log)
            .expect("read ok_rm.log")
            .lines()
            .map(str::to_string)
            .collect();
        assert_eq!(
            logged_lines,
            vec!["rm -f deadbeef1095drop", "rm -f cafebabe1095ok"]
        );

        // 3. Failure path: non-zero `rm -f` exit status MUST NOT be silently ignored;
        //    it must report verified=false, uncertain=true, exit_code=Some(1), and detail.
        let fail_runtime = tmp.path().join("fake-runtime-fail.sh");
        fs::write(
            &fail_runtime,
            "#!/bin/sh\necho 'permission denied removing container' >&2\nexit 1\n",
        )
        .expect("write fake fail runtime");
        fs::set_permissions(&fail_runtime, fs::Permissions::from_mode(0o755))
            .expect("chmod fail runtime");

        let cid_file_fail = tmp.path().join("fail.cid");
        fs::write(&cid_file_fail, "badc0ffee1095fail\n").expect("write fail cidfile");
        let mut fail_guard = OciContainerCleanupGuard::new(
            fail_runtime.to_string_lossy().to_string(),
            cid_file_fail,
        );
        let fail_outcome = fail_guard.cleanup_now();
        assert!(fail_outcome.attempted);
        assert!(!fail_outcome.verified);
        assert!(fail_outcome.uncertain);
        assert_eq!(fail_outcome.exit_code, Some(1));
        let detail = fail_outcome.detail.expect("expected uncertainty detail");
        assert!(detail.contains("badc0ffee1095fail"));
        assert!(detail.contains("permission denied removing container"));
    }

    #[test]
    fn sidecar_host_mediated_loads_witnesses_from_sidecar_local_dir_2851() {
        let parent = tempfile::tempdir().expect("temp parent");
        let repo = parent.path().join("demo-sidecar");
        fs::create_dir_all(repo.join(".decapod")).expect("create .decapod");
        let run_git = |args: &[&str]| {
            let out = Command::new("git")
                .current_dir(&repo)
                .args(args)
                .output()
                .expect("run git");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };
        run_git(&["init", "-b", "main"]);
        run_git(&["config", "user.name", "Decapod Test"]);
        run_git(&["config", "user.email", "test@decapod.local"]);
        run_git(&["config", "commit.gpgsign", "false"]);
        fs::write(
            repo.join(".decapod/config.toml"),
            r#"schema_version = "1.0.0"

[repo]
backend = "local"
base_branch = "main"

[security]
enforcement_profile = "host_mediated"
require_causal_witness = true

[state]
backend = "sidecar"
suffix = ".decapod"
private_only = true
"#,
        )
        .expect("write config.toml");
        fs::write(repo.join("app.txt"), "value=broken\n").expect("write app.txt");
        run_git(&["add", "-A"]);
        run_git(&["commit", "-m", "baseline"]);
        run_git(&[
            "checkout",
            "-q",
            "-b",
            "agent/test-actor-2851/bugs_2851-fix",
        ]);

        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(1_798_586_500);
        let sidecar_dir = parent.path().join("demo-sidecar.decapod");
        let sidecar = crate::core::sidecar_state::SidecarStateRepo::init_or_open(
            &sidecar_dir,
            "demo-sidecar",
            true,
        )
        .expect("init sibling sidecar repo");
        use crate::core::state_backend::{FrontierTask, FrontierTodoStore};
        let task: FrontierTask = serde_json::from_value(serde_json::json!({
            "id": "bugs_2851",
            "title": "Fix sidecar witness path",
            "status": "open",
            "priority": "high",
            "category": "bugs",
            "scope": "root",
            "dir_path": ".",
            "revision": 1,
            "created_at": now_secs,
            "updated_at": now_secs,
            "intent_anchor": "intent:todo:bugs_2851"
        }))
        .expect("build frontier task");
        sidecar.add_task(task).expect("add sidecar task");
        sidecar
            .claim_task("bugs_2851", "test-actor-2851", 3600, &[], now_secs)
            .expect("claim sidecar task");

        let store_root = repo.join(".decapod").join("data");
        assert!(
            crate::core::state_runtime::is_state_store_root(&store_root),
            "sidecar config must resolve as state store root"
        );
        let sidecar_witness_db = crate::core::state_runtime::witness_db_path_for_store(&store_root);
        assert!(
            sidecar_witness_db.ends_with(".local/witnesses.db"),
            "sidecar witness DB must live under <repo>.decapod/.local/witnesses.db, got {}",
            sidecar_witness_db.display()
        );
        assert!(
            !store_root
                .join(crate::core::witness_store::WITNESS_DB_NAME)
                .exists(),
            "legacy .decapod/data/witnesses.db must not exist"
        );

        let ctx = KernelCustodyContext {
            project_root: fs::canonicalize(&repo).expect("canonicalize repo"),
            store_root: store_root.clone(),
            agent_id: "test-actor-2851".to_string(),
            active_session_token: Some("sess_2851".to_string()),
            task_id: Some("bugs_2851".to_string()),
            now_epoch: now_secs,
        };
        let write_outcome = execute_mediated_workspace_write(
            &ctx,
            "app.txt",
            "value=fixed\n",
            "Fix app.txt under sidecar host_mediated profile (#2851)",
            None,
        )
        .expect("mediated write should succeed in sidecar mode");
        assert!(
            write_outcome.witness.is_some()
                && write_outcome.receipt.is_some()
                && write_outcome.governed_ready,
            "expected governed_ready mediated write outcome, got: {write_outcome:?}"
        );
        assert!(
            sidecar_witness_db.exists(),
            "witness must be persisted at {}",
            sidecar_witness_db.display()
        );
        assert!(
            !store_root
                .join(crate::core::witness_store::WITNESS_DB_NAME)
                .exists(),
            "mediated write must not require or create legacy .decapod/data/witnesses.db"
        );

        let (org_id, repo_id) = derive_kernel_repo_identity(&ctx.project_root);
        let worktree_id = derive_kernel_worktree_id(&ctx.project_root);
        let loaded = load_local_security_evidence(
            &store_root,
            &org_id,
            &repo_id,
            &worktree_id,
            Some("bugs_2851"),
        )
        .expect("load_local_security_evidence");
        assert!(
            !loaded.persisted_witnesses.is_empty(),
            "load_local_security_evidence must load witnesses from sidecar .local/witnesses.db"
        );
        assert!(
            !loaded.persisted_receipts.is_empty(),
            "load_local_security_evidence must load reconcile receipts from sidecar .local/witnesses.db"
        );

        let readiness =
            verify_security_readiness_for_candidate(&repo, &store_root, Some("bugs_2851"))
                .expect("verify_security_readiness_for_candidate");
        assert!(
            readiness.blockers.is_empty(),
            "sidecar host_mediated candidate must not report SECURITY_UNWITNESSED_MUTATION, got: {:?}",
            readiness.blockers
        );
        assert!(
            readiness.witnessed_files.iter().any(|p| p == "app.txt"),
            "app.txt must be recognized as witnessed"
        );
    }
}
