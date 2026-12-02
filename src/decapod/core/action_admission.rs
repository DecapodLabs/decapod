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

use crate::core::trace::redact_string;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

pub const ACTION_ADMISSION_REQUEST_SCHEMA: &str = "decapod.action-admission-request.v1";
pub const ACTION_ADMISSION_DECISION_SCHEMA: &str = "decapod.action-admission-decision.v1";
pub const ACTION_EFFECT_RECEIPT_SCHEMA: &str = "decapod.action-effect-receipt.v1";
pub const HOST_ENFORCEMENT_MATRIX_SCHEMA: &str = "decapod.host-enforcement-matrix.v1";
pub const FOUR_QUESTION_AUDIT_SCHEMA: &str = "decapod.four-question-audit.v1";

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
            Self::Unknown => "unknown",
        }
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
}

/// Parent delegation bounds that a delegated child task can only narrow, never widen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DelegationCeiling {
    pub parent_task_id: String,
    pub parent_custody_generation: u64,
    pub allowed_action_classes: BTreeSet<ActionClass>,
    pub allowed_write_subpaths: BTreeSet<String>,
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
    if let Some(ceiling) = &policy.delegation_ceiling {
        if !ceiling.parent_custody_active
            || ceiling.parent_custody_generation != policy.active_custody_generation
        {
            return deny(
                AdmissionVerdict::Deny,
                AdmissionCauseCode::DelegationWideningDenied,
                "parent delegation custody is inactive or generation-mismatched".to_string(),
                "Re-establish active parent custody before delegating child actions.",
            );
        }
        if !ceiling
            .allowed_action_classes
            .contains(&request.action_class)
        {
            return deny(
                AdmissionVerdict::Deny,
                AdmissionCauseCode::DelegationWideningDenied,
                format!(
                    "delegated child requested '{}' outside parent delegation ceiling",
                    request.action_class.as_str()
                ),
                "Narrow the child action to an action class explicitly delegated by the parent.",
            );
        }
        if !ceiling.allowed_write_subpaths.is_empty()
            && request.action_class == ActionClass::WorkspaceWrite
        {
            let within_ceiling = canonical_targets.iter().all(|rel| {
                ceiling
                    .allowed_write_subpaths
                    .iter()
                    .any(|prefix| rel == prefix || rel.starts_with(&format!("{prefix}/")))
            });
            if !within_ceiling {
                return deny(
                    AdmissionVerdict::Deny,
                    AdmissionCauseCode::DelegationWideningDenied,
                    "delegated child target path widens beyond parent allowed_write_subpaths"
                        .to_string(),
                    "Keep delegated writes strictly inside the parent's delegated subpath ceiling.",
                );
            }
        }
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

    if policy.require_mandatory_enforcement
        && request.action_class.is_governed_mutation_or_egress()
        && effective_mode != EnforcementMode::Enforced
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
        }
    };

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
    let independent_observer = obs.host_observation.observer_is_independent
        && !obs.host_observation.observer_id.trim().is_empty()
        && obs.host_observation.observer_id != request.principal_id;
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
            interception_boundary: "OCI rootless container mount namespace + host-owned wrapper"
                .to_string(),
            controlled_by: "container_runtime".to_string(),
            agent_can_disable_or_replace: false,
            action_class: ActionClass::WorkspaceWrite,
            mode: EnforcementMode::Enforced,
            effect_observation: "Independent host worktree diff & SHA-256 digest readback"
                .to_string(),
            residual_boundary_note:
                "Confines writes to mounted isolated worktree; assumes host OCI runtime integrity."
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
    ];

    HostEnforcementMatrix {
        schema_version: HOST_ENFORCEMENT_MATRIX_SCHEMA.to_string(),
        entries,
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
}
