//! Tri-mode delivery policy (`decapod.delivery.policy.v1`), signed idempotent
//! lifecycle hooks (`decapod.delivery-hook.v1`), provider-neutral BYO-tooling
//! executor contract (`decapod.delivery.executor.v1`), and hash-chained
//! delivery receipts (`decapod.delivery.receipt.v1`) (`DecapodLabs/decapod#2457`).
//!
//! Hard invariants:
//! - **Fail-closed default (`observe_only`)**: unless an explicit policy rule
//!   matches `(repo_id, branch/tag, environment)` AND kill-switch is inactive,
//!   delivery defaults to `observe_only` and refuses all execution verbs with
//!   `DELIVERY_EXECUTION_DISABLED`.
//! - **Zero self-certification**: `operator_governed_execute` and
//!   `autonomous_hook_delivery` strictly require an unexpired, exact-SHA
//!   `decapod validate` proof (`publication_ready=true`) bound to exact
//!   `(repo_id, commit_sha, hash_alg, branch, tag)` plus verified
//!   `ActionAdmissionDecision` binding for execution verbs.
//! - **Instant kill-switch**: activating the kill-switch immediately collapses
//!   autonomous (and configured) execution back to `observe_only` with
//!   `DELIVERY_EXECUTION_DISABLED`.
//! - **Provider-neutral 5-verb BYO executor (`observe | plan | execute | abort_or_rollback | readback`)**:
//!   scrubs ambient credentials (zero ambient secret leakage), and fails
//!   ambiguous readback transport outcomes closed to `unknown_outcome`.
//! - **Non-authorizing hash-chained receipts**: every `decapod.delivery.receipt.v1`
//!   record is SHA-256 chained and strictly enforces `grants_readiness: false`.

use crate::core::confinement_assurance::DEFAULT_SECRET_ENV_KEYS;
use crate::core::error::DecapodError;
use crate::core::federation_group::{GitHashAlg, validate_canonical_repo_id, validate_sha256_hex};
use crate::core::trace::redact_string;
use clap::{Args, Subcommand};
use ring::hmac;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DELIVERY_POLICY_SCHEMA: &str = "decapod.delivery.policy.v1";
pub const DELIVERY_HOOK_SCHEMA: &str = "decapod.delivery-hook.v1";
pub const DELIVERY_EXECUTOR_SCHEMA: &str = "decapod.delivery.executor.v1";
pub const DELIVERY_RECEIPT_SCHEMA: &str = "decapod.delivery.receipt.v1";

pub const DELIVERY_EXECUTION_DISABLED_CODE: &str = "DELIVERY_EXECUTION_DISABLED";

const EXTRA_DELIVERY_SECRET_SUBSTRINGS: &[&str] = &[
    "SECRET",
    "TOKEN",
    "API_KEY",
    "PRIVATE_KEY",
    "PASSWORD",
    "CREDENTIAL",
    "COOKIE",
    "KUBECONFIG",
    "DATABASE_URL",
    "AUTH_HEADER",
];

/// Explicit tri-mode delivery posture per `(repo, branch/tag pattern, environment)`.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryMode {
    /// Strictly read-only observation & dry-run preview; execution fails closed.
    #[default]
    ObserveOnly,
    /// Authorized human operators execute/promote/rollback via `action.admit -> execute_confined -> readback -> reconcile`.
    OperatorGovernedExecute,
    /// Policy-admitted lifecycle hooks emit signed idempotent envelopes strictly after deterministic proof verification.
    AutonomousHookDelivery,
}

impl DeliveryMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ObserveOnly => "observe_only",
            Self::OperatorGovernedExecute => "operator_governed_execute",
            Self::AutonomousHookDelivery => "autonomous_hook_delivery",
        }
    }
}

/// Standardized 5-verb BYO-tooling executor capability interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryVerb {
    Observe,
    Plan,
    Execute,
    AbortOrRollback,
    Readback,
}

impl DeliveryVerb {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Observe => "observe",
            Self::Plan => "plan",
            Self::Execute => "execute",
            Self::AbortOrRollback => "abort_or_rollback",
            Self::Readback => "readback",
        }
    }

    pub const fn is_mutating_execution(self) -> bool {
        matches!(self, Self::Execute | Self::AbortOrRollback)
    }
}

/// Admitted lifecycle hooks for `autonomous_hook_delivery`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryLifecycleHook {
    OnVerifiedMerge,
    OnReleaseTag,
    OnStageSloGreen,
    OnCanaryRegressionRollback,
    OnDriftDetected,
}

impl DeliveryLifecycleHook {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OnVerifiedMerge => "on_verified_merge",
            Self::OnReleaseTag => "on_release_tag",
            Self::OnStageSloGreen => "on_stage_slo_green",
            Self::OnCanaryRegressionRollback => "on_canary_regression_rollback",
            Self::OnDriftDetected => "on_drift_detected",
        }
    }
}

/// Provider-neutral BYO executor adapter transports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutorTransport {
    WasmComponent,
    ScrubbedStdioJsonRpc,
    SignedWebhookAdapter,
}

/// Provider-neutral BYO delivery tooling kinds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolingProviderKind {
    ArgoCd,
    ArgoRollouts,
    Terraform,
    OpenTofu,
    CloudFormation,
    Pulumi,
    Spinnaker,
    Jenkins,
    Buildkite,
    GitHubActions,
    GitLabCi,
    Flux,
    Helm,
    CodeDeploy,
    Custom(String),
}

/// Exact repository commit/ref anchor bound to every delivery decision, hook, execution, and receipt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryRepoAnchor {
    pub repo_id: String,
    pub commit_sha: String,
    #[serde(default)]
    pub hash_alg: GitHashAlg,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
}

impl DeliveryRepoAnchor {
    pub fn validate(&self) -> Result<(), DecapodError> {
        validate_canonical_repo_id(&self.repo_id)?;
        self.hash_alg.validate_sha(&self.commit_sha)?;
        if self.branch.is_none() && self.tag.is_none() {
            return Err(DecapodError::ValidationError(
                "DELIVERY_ANCHOR_REF_REQUIRED: at least one of branch or tag must be bound"
                    .to_string(),
            ));
        }
        Ok(())
    }
}

/// Single policy rule scoping delivery mode per `(repo_id, ref_pattern, environment)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryPolicyRule {
    pub rule_id: String,
    pub repo_id: String,
    /// Exact branch/tag or prefix glob (e.g. `main`, `release/*`, `v*`).
    pub ref_pattern: String,
    pub environment: String,
    #[serde(default)]
    pub mode: DeliveryMode,
    /// Authorized operator roles for `operator_governed_execute`.
    #[serde(default)]
    pub allowed_operator_roles: BTreeSet<String>,
    /// Require AAL2 / JIT step-up verification for operator execution.
    #[serde(default)]
    pub require_step_up_auth: bool,
    /// Explicitly admitted lifecycle hooks for `autonomous_hook_delivery`.
    #[serde(default)]
    pub allowed_hooks: BTreeSet<DeliveryLifecycleHook>,
    /// Instant kill-switch forcing this rule back to `observe_only`.
    #[serde(default)]
    pub kill_switch_active: bool,
}

/// Canonical `decapod.delivery.policy.v1` configuration document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryPolicyV1 {
    #[serde(default = "default_delivery_policy_schema")]
    pub schema: String,
    /// Global emergency kill-switch overriding all rules to `observe_only`.
    #[serde(default)]
    pub global_kill_switch: bool,
    /// Default posture when no rule matches (always fails closed to `ObserveOnly`).
    #[serde(default)]
    pub default_mode: DeliveryMode,
    #[serde(default)]
    pub rules: Vec<DeliveryPolicyRule>,
}

fn default_delivery_policy_schema() -> String {
    DELIVERY_POLICY_SCHEMA.to_string()
}

impl Default for DeliveryPolicyV1 {
    fn default() -> Self {
        Self {
            schema: DELIVERY_POLICY_SCHEMA.to_string(),
            global_kill_switch: false,
            default_mode: DeliveryMode::ObserveOnly,
            rules: Vec::new(),
        }
    }
}

impl DeliveryPolicyV1 {
    pub fn is_default(&self) -> bool {
        !self.global_kill_switch
            && self.default_mode == DeliveryMode::ObserveOnly
            && self.rules.is_empty()
    }

    pub fn validate(&self) -> Result<(), DecapodError> {
        if self.schema != DELIVERY_POLICY_SCHEMA {
            return Err(DecapodError::ValidationError(format!(
                "DELIVERY_POLICY_SCHEMA_MISMATCH: expected '{DELIVERY_POLICY_SCHEMA}', got '{}'",
                self.schema
            )));
        }
        // Hard fail-closed invariant: default fallback when unmatched MUST be ObserveOnly.
        if self.default_mode != DeliveryMode::ObserveOnly {
            return Err(DecapodError::ValidationError(
                "DELIVERY_POLICY_DEFAULT_MUST_BE_OBSERVE_ONLY: default_mode must remain observe_only"
                    .to_string(),
            ));
        }
        let mut ids = BTreeSet::new();
        for rule in &self.rules {
            if rule.rule_id.trim().is_empty() || !ids.insert(rule.rule_id.clone()) {
                return Err(DecapodError::ValidationError(format!(
                    "DELIVERY_POLICY_INVALID_RULE_ID: duplicate or empty rule_id '{}'",
                    rule.rule_id
                )));
            }
            validate_canonical_repo_id(&rule.repo_id)?;
            if rule.ref_pattern.trim().is_empty() || rule.environment.trim().is_empty() {
                return Err(DecapodError::ValidationError(format!(
                    "DELIVERY_POLICY_INVALID_RULE: rule '{}' requires non-empty ref_pattern and environment",
                    rule.rule_id
                )));
            }
        }
        Ok(())
    }

    /// Resolve effective policy rule and mode for `(anchor, environment)`, honoring kill-switch.
    pub fn resolve_effective_mode(
        &self,
        anchor: &DeliveryRepoAnchor,
        environment: &str,
    ) -> Result<ResolvedDeliveryPosture, DecapodError> {
        self.validate()?;
        anchor.validate()?;
        if self.global_kill_switch {
            return Ok(ResolvedDeliveryPosture {
                matched_rule_id: None,
                configured_mode: DeliveryMode::ObserveOnly,
                effective_mode: DeliveryMode::ObserveOnly,
                kill_switch_engaged: true,
                allowed_operator_roles: BTreeSet::new(),
                require_step_up_auth: true,
                allowed_hooks: BTreeSet::new(),
            });
        }
        for rule in &self.rules {
            if rule.repo_id == anchor.repo_id
                && rule.environment == environment
                && ref_matches(&rule.ref_pattern, anchor)
            {
                let effective = if rule.kill_switch_active {
                    DeliveryMode::ObserveOnly
                } else {
                    rule.mode
                };
                return Ok(ResolvedDeliveryPosture {
                    matched_rule_id: Some(rule.rule_id.clone()),
                    configured_mode: rule.mode,
                    effective_mode: effective,
                    kill_switch_engaged: rule.kill_switch_active,
                    allowed_operator_roles: rule.allowed_operator_roles.clone(),
                    require_step_up_auth: rule.require_step_up_auth,
                    allowed_hooks: if rule.kill_switch_active {
                        BTreeSet::new()
                    } else {
                        rule.allowed_hooks.clone()
                    },
                });
            }
        }
        // No rule matched -> fail closed to ObserveOnly.
        Ok(ResolvedDeliveryPosture {
            matched_rule_id: None,
            configured_mode: DeliveryMode::ObserveOnly,
            effective_mode: DeliveryMode::ObserveOnly,
            kill_switch_engaged: false,
            allowed_operator_roles: BTreeSet::new(),
            require_step_up_auth: true,
            allowed_hooks: BTreeSet::new(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedDeliveryPosture {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_rule_id: Option<String>,
    pub configured_mode: DeliveryMode,
    pub effective_mode: DeliveryMode,
    pub kill_switch_engaged: bool,
    pub allowed_operator_roles: BTreeSet<String>,
    pub require_step_up_auth: bool,
    pub allowed_hooks: BTreeSet<DeliveryLifecycleHook>,
}

/// Verified `decapod validate` proof reference bound to exact commit + expiry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidateProofRef {
    pub proof_sha256: String,
    pub anchor: DeliveryRepoAnchor,
    pub publication_ready: bool,
    pub validated_at_unix: u64,
    pub expires_at_unix: u64,
    /// Must be `false`: candidate/agent self-certification is strictly rejected.
    #[serde(default)]
    pub self_certified: bool,
}

impl ValidateProofRef {
    pub fn verify_against(
        &self,
        expected_anchor: &DeliveryRepoAnchor,
        now_unix: u64,
    ) -> Result<(), DecapodError> {
        validate_sha256_hex("validate_proof.proof_sha256", &self.proof_sha256)?;
        self.anchor.validate()?;
        if self.self_certified {
            return Err(DecapodError::ValidationError(
                "DELIVERY_SELF_CERTIFICATION_FORBIDDEN: candidate/actor self-certified proofs are rejected"
                    .to_string(),
            ));
        }
        if !self.publication_ready {
            return Err(DecapodError::ValidationError(
                "DELIVERY_VALIDATE_PROOF_NOT_READY: decapod validate proof must have publication_ready=true"
                    .to_string(),
            ));
        }
        if self.expires_at_unix <= now_unix {
            return Err(DecapodError::ValidationError(format!(
                "DELIVERY_VALIDATE_PROOF_EXPIRED: proof expired at {} (now={now_unix})",
                self.expires_at_unix
            )));
        }
        if self.anchor != *expected_anchor {
            return Err(DecapodError::ValidationError(format!(
                "DELIVERY_VALIDATE_PROOF_SHA_MISMATCH: proof bound to ({}, {}, {:?}, {:?}) does not match target ({}, {}, {:?}, {:?})",
                self.anchor.repo_id,
                self.anchor.commit_sha,
                self.anchor.branch,
                self.anchor.tag,
                expected_anchor.repo_id,
                expected_anchor.commit_sha,
                expected_anchor.branch,
                expected_anchor.tag
            )));
        }
        Ok(())
    }
}

/// Verified `action.admit` decision reference required for every `execute` / `abort_or_rollback`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionAdmissionRef {
    pub decision_id: String,
    pub admitted_digest: String,
    pub nonce: String,
    pub anchor: DeliveryRepoAnchor,
    pub environment: String,
    pub verb: DeliveryVerb,
    pub expires_at_unix: u64,
}

impl ActionAdmissionRef {
    pub fn verify_for_execution(
        &self,
        expected_anchor: &DeliveryRepoAnchor,
        expected_environment: &str,
        expected_verb: DeliveryVerb,
        now_unix: u64,
    ) -> Result<(), DecapodError> {
        if self.decision_id.trim().is_empty() || self.nonce.trim().is_empty() {
            return Err(DecapodError::ValidationError(
                "DELIVERY_ADMISSION_INVALID: decision_id and nonce must be non-empty".to_string(),
            ));
        }
        validate_sha256_hex("admission.admitted_digest", &self.admitted_digest)?;
        if self.expires_at_unix <= now_unix {
            return Err(DecapodError::ValidationError(format!(
                "DELIVERY_ADMISSION_EXPIRED: action.admit decision '{}' expired at {} (now={now_unix})",
                self.decision_id, self.expires_at_unix
            )));
        }
        if self.anchor != *expected_anchor
            || self.environment != expected_environment
            || self.verb != expected_verb
        {
            return Err(DecapodError::ValidationError(format!(
                "DELIVERY_ADMISSION_BINDING_MISMATCH: admission '{}' does not match exact (anchor, environment='{}', verb='{}')",
                self.decision_id,
                expected_environment,
                expected_verb.as_str()
            )));
        }
        Ok(())
    }
}

/// Human operator RBAC/ABAC/ReBAC + optional AAL2/JIT step-up authorization record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperatorAuthorization {
    pub principal_id: String,
    pub roles: BTreeSet<String>,
    #[serde(default)]
    pub step_up_verified: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_up_expires_at_unix: Option<u64>,
}

impl OperatorAuthorization {
    pub fn verify_against(
        &self,
        posture: &ResolvedDeliveryPosture,
        now_unix: u64,
    ) -> Result<(), DecapodError> {
        if self.principal_id.trim().is_empty() {
            return Err(DecapodError::ValidationError(
                "DELIVERY_OPERATOR_UNAUTHENTICATED: operator principal_id is required".to_string(),
            ));
        }
        let role_ok = self
            .roles
            .iter()
            .any(|r| posture.allowed_operator_roles.contains(r));
        if !role_ok {
            return Err(DecapodError::ValidationError(format!(
                "DELIVERY_OPERATOR_ROLE_DENIED: principal '{}' holds none of the required operator roles",
                self.principal_id
            )));
        }
        if posture.require_step_up_auth {
            let step_up_valid = self.step_up_verified
                && self
                    .step_up_expires_at_unix
                    .is_some_and(|exp| exp > now_unix);
            if !step_up_valid {
                return Err(DecapodError::ValidationError(format!(
                    "DELIVERY_OPERATOR_STEP_UP_REQUIRED: principal '{}' requires unexpired AAL2/JIT step-up authentication",
                    self.principal_id
                )));
            }
        }
        Ok(())
    }
}

// --- Signed Idempotent `decapod.delivery-hook.v1` Envelopes ---

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryHookEnvelopeV1 {
    pub schema: String,
    pub idempotency_key: String,
    pub trigger: DeliveryLifecycleHook,
    pub anchor: DeliveryRepoAnchor,
    pub environment: String,
    pub validate_proof_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admission_digest: Option<String>,
    pub provider_kind: ToolingProviderKind,
    pub payload_sha256: String,
    pub signature_alg: String,
    pub signature_hex: String,
    pub emitted_at_unix: u64,
}

impl DeliveryHookEnvelopeV1 {
    pub fn canonical_signing_payload(&self) -> Result<Vec<u8>, DecapodError> {
        let payload = serde_json::json!({
            "schema": self.schema,
            "idempotency_key": self.idempotency_key,
            "trigger": self.trigger,
            "anchor": self.anchor,
            "environment": self.environment,
            "validate_proof_sha256": self.validate_proof_sha256,
            "admission_digest": self.admission_digest,
            "provider_kind": self.provider_kind,
            "emitted_at_unix": self.emitted_at_unix,
        });
        serde_json::to_vec(&payload).map_err(|e| {
            DecapodError::ValidationError(format!("hook envelope serialization failed: {e}"))
        })
    }
}

/// Emit a signed, idempotent `decapod.delivery-hook.v1` envelope strictly after
/// policy mode (`autonomous_hook_delivery`), kill-switch, hook allowlist, and
/// exact-SHA `decapod validate` proof verification.
#[allow(clippy::too_many_arguments)]
pub fn emit_delivery_hook_envelope(
    policy: &DeliveryPolicyV1,
    anchor: &DeliveryRepoAnchor,
    environment: &str,
    trigger: DeliveryLifecycleHook,
    provider_kind: ToolingProviderKind,
    validate_proof: &ValidateProofRef,
    admission_digest: Option<String>,
    hmac_signing_key: &[u8],
    now_unix: u64,
) -> Result<DeliveryHookEnvelopeV1, DecapodError> {
    if hmac_signing_key.len() < 16 {
        return Err(DecapodError::ValidationError(
            "DELIVERY_HOOK_KEY_WEAK: HMAC signing key must be at least 16 bytes".to_string(),
        ));
    }
    let posture = policy.resolve_effective_mode(anchor, environment)?;
    if posture.effective_mode == DeliveryMode::ObserveOnly {
        return Err(DecapodError::ValidationError(format!(
            "{DELIVERY_EXECUTION_DISABLED_CODE}: delivery is in observe_only mode (kill_switch_engaged={})",
            posture.kill_switch_engaged
        )));
    }
    if posture.effective_mode != DeliveryMode::AutonomousHookDelivery {
        return Err(DecapodError::ValidationError(format!(
            "{DELIVERY_EXECUTION_DISABLED_CODE}: autonomous hook emission requires autonomous_hook_delivery mode, got '{}'",
            posture.effective_mode.as_str()
        )));
    }
    if !posture.allowed_hooks.contains(&trigger) {
        return Err(DecapodError::ValidationError(format!(
            "DELIVERY_HOOK_NOT_ADMITTED: lifecycle hook '{}' is not allowlisted for environment '{environment}'",
            trigger.as_str()
        )));
    }
    validate_proof.verify_against(anchor, now_unix)?;
    if let Some(ref adm) = admission_digest {
        validate_sha256_hex("admission_digest", adm)?;
    }

    let idempotency_input = format!(
        "{}|{}|{}|{:?}|{:?}|{}|{}",
        anchor.repo_id,
        anchor.commit_sha,
        anchor.hash_alg.as_str(),
        anchor.branch,
        anchor.tag,
        environment,
        trigger.as_str()
    );
    let idempotency_key = sha256_hex(idempotency_input.as_bytes());

    let mut env = DeliveryHookEnvelopeV1 {
        schema: DELIVERY_HOOK_SCHEMA.to_string(),
        idempotency_key,
        trigger,
        anchor: anchor.clone(),
        environment: environment.to_string(),
        validate_proof_sha256: validate_proof.proof_sha256.clone(),
        admission_digest,
        provider_kind,
        payload_sha256: String::new(),
        signature_alg: "hmac-sha256".to_string(),
        signature_hex: String::new(),
        emitted_at_unix: now_unix,
    };
    let signing_bytes = env.canonical_signing_payload()?;
    env.payload_sha256 = sha256_hex(&signing_bytes);
    let key = hmac::Key::new(hmac::HMAC_SHA256, hmac_signing_key);
    let tag = hmac::sign(&key, &signing_bytes);
    env.signature_hex = encode_hex(tag.as_ref());
    Ok(env)
}

/// Independently verify a signed `decapod.delivery-hook.v1` envelope.
pub fn verify_delivery_hook_envelope(
    envelope: &DeliveryHookEnvelopeV1,
    hmac_signing_key: &[u8],
) -> Result<bool, DecapodError> {
    if envelope.schema != DELIVERY_HOOK_SCHEMA {
        return Err(DecapodError::ValidationError(format!(
            "DELIVERY_HOOK_SCHEMA_MISMATCH: expected '{DELIVERY_HOOK_SCHEMA}', got '{}'",
            envelope.schema
        )));
    }
    envelope.anchor.validate()?;
    let signing_bytes = envelope.canonical_signing_payload()?;
    let computed_sha = sha256_hex(&signing_bytes);
    if computed_sha != envelope.payload_sha256 {
        return Err(DecapodError::ValidationError(format!(
            "DELIVERY_HOOK_PAYLOAD_MISMATCH: expected '{}', computed '{computed_sha}'",
            envelope.payload_sha256
        )));
    }
    if envelope.signature_alg != "hmac-sha256" {
        return Err(DecapodError::ValidationError(format!(
            "DELIVERY_HOOK_UNSUPPORTED_ALG: unsupported signature_alg '{}'",
            envelope.signature_alg
        )));
    }
    let sig_bytes = decode_hex_vec(&envelope.signature_hex)?;
    let key = hmac::Key::new(hmac::HMAC_SHA256, hmac_signing_key);
    hmac::verify(&key, &signing_bytes, &sig_bytes).map_err(|_| {
        DecapodError::ValidationError(
            "DELIVERY_HOOK_SIGNATURE_INVALID: HMAC-SHA256 signature verification failed"
                .to_string(),
        )
    })?;
    Ok(true)
}

// --- Provider-Neutral BYO-Tooling Executor Contract (`decapod.delivery.executor.v1`) ---

/// Registered BYO delivery tooling executor descriptor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryExecutorDescriptor {
    #[serde(default = "default_executor_schema")]
    pub schema: String,
    pub executor_id: String,
    pub provider_kind: ToolingProviderKind,
    pub transport: ExecutorTransport,
    pub supported_verbs: BTreeSet<DeliveryVerb>,
    /// Explicitly allowlisted non-secret environment variable keys forwarded to the adapter.
    #[serde(default)]
    pub allowed_env_keys: BTreeSet<String>,
    /// Opaque secret-reference handles (NEVER raw secret values).
    #[serde(default)]
    pub secret_ref_handles: BTreeSet<String>,
}

fn default_executor_schema() -> String {
    DELIVERY_EXECUTOR_SCHEMA.to_string()
}

/// Request dispatched to a BYO executor adapter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryExecutionRequest {
    pub anchor: DeliveryRepoAnchor,
    pub environment: String,
    pub verb: DeliveryVerb,
    pub executor: DeliveryExecutorDescriptor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator: Option<OperatorAuthorization>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validate_proof: Option<ValidateProofRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admission: Option<ActionAdmissionRef>,
    #[serde(default)]
    pub parameters: BTreeMap<String, String>,
    #[serde(default)]
    pub inherited_env: BTreeMap<String, String>,
}

/// Admitted and scrubbed dispatch envelope passed to the BYO adapter (zero ambient secrets).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScrubbedExecutorInvocation {
    pub schema: String,
    pub executor_id: String,
    pub provider_kind: ToolingProviderKind,
    pub transport: ExecutorTransport,
    pub verb: DeliveryVerb,
    pub effective_mode: DeliveryMode,
    pub anchor: DeliveryRepoAnchor,
    pub environment: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admission_digest: Option<String>,
    pub scrubbed_env: BTreeMap<String, String>,
    pub stripped_secret_env_keys: Vec<String>,
    pub parameters: BTreeMap<String, String>,
}

/// Scrub inherited environment variables to prevent ambient credential leakage into BYO executors.
pub fn scrub_executor_environment(
    inherited: &BTreeMap<String, String>,
    allowed_non_secret_keys: &BTreeSet<String>,
) -> (BTreeMap<String, String>, Vec<String>) {
    let mut kept = BTreeMap::new();
    let mut stripped = Vec::new();
    for (k, v) in inherited {
        let upper = k.to_ascii_uppercase();
        let is_secret_key = DEFAULT_SECRET_ENV_KEYS
            .iter()
            .any(|sk| sk.eq_ignore_ascii_case(&upper))
            || EXTRA_DELIVERY_SECRET_SUBSTRINGS
                .iter()
                .any(|sub| upper.contains(sub));
        let value_looks_secret = redact_string(v) != *v;
        if is_secret_key || value_looks_secret {
            stripped.push(k.clone());
            continue;
        }
        if allowed_non_secret_keys.contains(k) {
            kept.insert(k.clone(), v.clone());
        } else {
            stripped.push(k.clone());
        }
    }
    stripped.sort();
    stripped.dedup();
    (kept, stripped)
}

/// Admit and prepare a provider-neutral BYO executor invocation under `decapod.delivery.policy.v1`.
///
/// Enforces:
/// - `observe_only` hard refusal (`DELIVERY_EXECUTION_DISABLED`) for mutating verbs
/// - Kill-switch instant fallback to `observe_only`
/// - `operator_governed_execute` RBAC/step-up + exact-SHA `validate` proof + `action.admit`
/// - Zero ambient credential leakage and zero plaintext secret parameters
pub fn admit_executor_dispatch(
    policy: &DeliveryPolicyV1,
    req: &DeliveryExecutionRequest,
    now_unix: u64,
) -> Result<ScrubbedExecutorInvocation, DecapodError> {
    if req.executor.schema != DELIVERY_EXECUTOR_SCHEMA {
        return Err(DecapodError::ValidationError(format!(
            "DELIVERY_EXECUTOR_SCHEMA_MISMATCH: expected '{DELIVERY_EXECUTOR_SCHEMA}', got '{}'",
            req.executor.schema
        )));
    }
    if !req.executor.supported_verbs.contains(&req.verb) {
        return Err(DecapodError::ValidationError(format!(
            "DELIVERY_VERB_UNSUPPORTED: executor '{}' does not support verb '{}'",
            req.executor.executor_id,
            req.verb.as_str()
        )));
    }
    for (k, v) in &req.parameters {
        if redact_string(v) != *v {
            return Err(DecapodError::ValidationError(format!(
                "DELIVERY_PLAINTEXT_SECRET_FORBIDDEN: parameter '{k}' contains raw secret material; pass an opaque secret_ref handle instead"
            )));
        }
    }

    let posture = policy.resolve_effective_mode(&req.anchor, &req.environment)?;

    let admission_digest = if req.verb.is_mutating_execution() {
        match posture.effective_mode {
            DeliveryMode::ObserveOnly => {
                return Err(DecapodError::ValidationError(format!(
                    "{DELIVERY_EXECUTION_DISABLED_CODE}: verb '{}' refused under observe_only posture (kill_switch_engaged={})",
                    req.verb.as_str(),
                    posture.kill_switch_engaged
                )));
            }
            DeliveryMode::OperatorGovernedExecute => {
                let operator = req.operator.as_ref().ok_or_else(|| {
                    DecapodError::ValidationError(
                        "DELIVERY_OPERATOR_REQUIRED: operator_governed_execute requires OperatorAuthorization"
                            .to_string(),
                    )
                })?;
                operator.verify_against(&posture, now_unix)?;
                let proof = req.validate_proof.as_ref().ok_or_else(|| {
                    DecapodError::ValidationError(
                        "DELIVERY_VALIDATE_PROOF_REQUIRED: mutating execution requires unexpired exact-SHA decapod validate proof"
                            .to_string(),
                    )
                })?;
                proof.verify_against(&req.anchor, now_unix)?;
                let adm = req.admission.as_ref().ok_or_else(|| {
                    DecapodError::ValidationError(
                        "DELIVERY_ADMISSION_REQUIRED: mutating execution requires verified ActionAdmissionDecision"
                            .to_string(),
                    )
                })?;
                adm.verify_for_execution(&req.anchor, &req.environment, req.verb, now_unix)?;
                Some(adm.admitted_digest.clone())
            }
            DeliveryMode::AutonomousHookDelivery => {
                // Autonomous execution STILL strictly requires unexpired exact-SHA proof + action admission.
                let proof = req.validate_proof.as_ref().ok_or_else(|| {
                    DecapodError::ValidationError(
                        "DELIVERY_VALIDATE_PROOF_REQUIRED: autonomous execution requires unexpired exact-SHA decapod validate proof"
                            .to_string(),
                    )
                })?;
                proof.verify_against(&req.anchor, now_unix)?;
                let adm = req.admission.as_ref().ok_or_else(|| {
                    DecapodError::ValidationError(
                        "DELIVERY_ADMISSION_REQUIRED: autonomous execution requires verified ActionAdmissionDecision"
                            .to_string(),
                    )
                })?;
                adm.verify_for_execution(&req.anchor, &req.environment, req.verb, now_unix)?;
                Some(adm.admitted_digest.clone())
            }
        }
    } else {
        // Observe, Plan, Readback are non-mutating and allowed in all modes (including ObserveOnly).
        req.admission.as_ref().map(|a| a.admitted_digest.clone())
    };

    let (scrubbed_env, stripped_secret_env_keys) =
        scrub_executor_environment(&req.inherited_env, &req.executor.allowed_env_keys);

    Ok(ScrubbedExecutorInvocation {
        schema: DELIVERY_EXECUTOR_SCHEMA.to_string(),
        executor_id: req.executor.executor_id.clone(),
        provider_kind: req.executor.provider_kind.clone(),
        transport: req.executor.transport,
        verb: req.verb,
        effective_mode: posture.effective_mode,
        anchor: req.anchor.clone(),
        environment: req.environment.clone(),
        admission_digest,
        scrubbed_env,
        stripped_secret_env_keys,
        parameters: req.parameters.clone(),
    })
}

// --- Independent Readback Reconciliation ---

/// Raw observation returned by an executor `readback` adapter call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadbackTransportObservation {
    pub transport_ok: bool,
    pub timed_out: bool,
    pub ambiguous_partial_response: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_commit_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_artifact_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Non-collapsing delivery receipt outcome. Ambiguous transport errors ALWAYS map to `UnknownOutcome`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryReceiptOutcome {
    Observed,
    Planned,
    Dispatched,
    ReconciledSucceeded,
    ReconciledFailed,
    AbortedOrRolledBack,
    Refused,
    UnknownOutcome,
}

/// Reconcile an independent executor readback observation against expected commit & optional artifact digest.
///
/// Hard fail-closed invariant: transport errors, timeouts, partial/ambiguous responses, or
/// missing provider status ALWAYS yield `DeliveryReceiptOutcome::UnknownOutcome` — NEVER `ReconciledSucceeded`.
pub fn reconcile_independent_readback(
    expected_anchor: &DeliveryRepoAnchor,
    expected_artifact_digest: Option<&str>,
    obs: &ReadbackTransportObservation,
) -> (DeliveryReceiptOutcome, String) {
    if !obs.transport_ok || obs.timed_out || obs.ambiguous_partial_response {
        return (
            DeliveryReceiptOutcome::UnknownOutcome,
            format!(
                "readback failed closed to unknown_outcome (transport_ok={}, timed_out={}, ambiguous={})",
                obs.transport_ok, obs.timed_out, obs.ambiguous_partial_response
            ),
        );
    }
    let Some(status) = obs.provider_status.as_deref().map(str::trim) else {
        return (
            DeliveryReceiptOutcome::UnknownOutcome,
            "readback missing provider_status; failing closed to unknown_outcome".to_string(),
        );
    };
    match status {
        "rolled_back" | "aborted" => (
            DeliveryReceiptOutcome::AbortedOrRolledBack,
            obs.detail
                .clone()
                .unwrap_or_else(|| "independent readback confirmed abort/rollback".to_string()),
        ),
        "failed" | "degraded" | "errored" => (
            DeliveryReceiptOutcome::ReconciledFailed,
            obs.detail.clone().unwrap_or_else(|| {
                format!("independent readback reported failure status '{status}'")
            }),
        ),
        "succeeded" | "synced" | "healthy" => {
            if let Some(obs_sha) = &obs.observed_commit_sha
                && obs_sha != &expected_anchor.commit_sha
            {
                return (
                    DeliveryReceiptOutcome::ReconciledFailed,
                    format!(
                        "readback commit mismatch: observed '{obs_sha}' != expected '{}'",
                        expected_anchor.commit_sha
                    ),
                );
            }
            if let Some(exp_dig) = expected_artifact_digest {
                match obs.observed_artifact_digest.as_deref() {
                    Some(act_dig) if act_dig == exp_dig => {}
                    Some(act_dig) => {
                        return (
                            DeliveryReceiptOutcome::ReconciledFailed,
                            format!(
                                "readback artifact digest mismatch: observed '{act_dig}' != expected '{exp_dig}'"
                            ),
                        );
                    }
                    None => {
                        return (
                            DeliveryReceiptOutcome::UnknownOutcome,
                            "readback omitted observed_artifact_digest; failing closed to unknown_outcome"
                                .to_string(),
                        );
                    }
                }
            }
            (
                DeliveryReceiptOutcome::ReconciledSucceeded,
                "independent readback verified expected commit/artifact convergence".to_string(),
            )
        }
        other => (
            DeliveryReceiptOutcome::UnknownOutcome,
            format!("unrecognized readback status '{other}'; failing closed to unknown_outcome"),
        ),
    }
}

// --- Hash-Chained Delivery Receipt Ledger (`decapod.delivery.receipt.v1`) ---

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryReceiptV1 {
    pub schema: String,
    pub receipt_id: String,
    pub sequence: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev_receipt_sha256: Option<String>,
    pub anchor: DeliveryRepoAnchor,
    pub environment: String,
    pub effective_mode: DeliveryMode,
    pub verb: DeliveryVerb,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admission_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hook_idempotency_key: Option<String>,
    pub outcome: DeliveryReceiptOutcome,
    pub detail: String,
    /// Hard non-authorizing invariant: MUST ALWAYS be `false`.
    pub grants_readiness: bool,
    pub recorded_at_unix: u64,
    pub receipt_sha256: String,
}

impl DeliveryReceiptV1 {
    pub fn compute_digest(&self) -> Result<String, DecapodError> {
        let payload = serde_json::json!({
            "schema": self.schema,
            "receipt_id": self.receipt_id,
            "sequence": self.sequence,
            "prev_receipt_sha256": self.prev_receipt_sha256,
            "anchor": self.anchor,
            "environment": self.environment,
            "effective_mode": self.effective_mode,
            "verb": self.verb,
            "admission_digest": self.admission_digest,
            "hook_idempotency_key": self.hook_idempotency_key,
            "outcome": self.outcome,
            "detail": self.detail,
            "grants_readiness": self.grants_readiness,
            "recorded_at_unix": self.recorded_at_unix,
        });
        let bytes = serde_json::to_vec(&payload).map_err(|e| {
            DecapodError::ValidationError(format!("delivery receipt serialization failed: {e}"))
        })?;
        Ok(sha256_hex(&bytes))
    }
}

/// Append a new hash-chained `decapod.delivery.receipt.v1` linked to `prev`.
#[allow(clippy::too_many_arguments)]
pub fn build_delivery_receipt(
    receipt_id: String,
    prev: Option<&DeliveryReceiptV1>,
    anchor: DeliveryRepoAnchor,
    environment: String,
    effective_mode: DeliveryMode,
    verb: DeliveryVerb,
    admission_digest: Option<String>,
    hook_idempotency_key: Option<String>,
    outcome: DeliveryReceiptOutcome,
    detail: String,
    recorded_at_unix: u64,
) -> Result<DeliveryReceiptV1, DecapodError> {
    anchor.validate()?;
    let (sequence, prev_receipt_sha256) = match prev {
        Some(p) => (p.sequence + 1, Some(p.receipt_sha256.clone())),
        None => (1, None),
    };
    let mut receipt = DeliveryReceiptV1 {
        schema: DELIVERY_RECEIPT_SCHEMA.to_string(),
        receipt_id,
        sequence,
        prev_receipt_sha256,
        anchor,
        environment,
        effective_mode,
        verb,
        admission_digest,
        hook_idempotency_key,
        outcome,
        detail: redact_string(&detail),
        grants_readiness: false,
        recorded_at_unix,
        receipt_sha256: String::new(),
    };
    receipt.receipt_sha256 = receipt.compute_digest()?;
    Ok(receipt)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceiptChainVerification {
    pub verified: bool,
    pub chain_len: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_receipt_sha256: Option<String>,
    pub grants_readiness: bool,
}

/// Verify an unbroken hash-chained sequence of `decapod.delivery.receipt.v1` records.
pub fn verify_delivery_receipt_chain(
    chain: &[DeliveryReceiptV1],
) -> Result<ReceiptChainVerification, DecapodError> {
    let mut expected_prev: Option<String> = None;

    for (expected_seq, receipt) in (1_u64..).zip(chain.iter()) {
        if receipt.schema != DELIVERY_RECEIPT_SCHEMA {
            return Err(DecapodError::ValidationError(format!(
                "DELIVERY_RECEIPT_SCHEMA_MISMATCH: expected '{DELIVERY_RECEIPT_SCHEMA}', got '{}'",
                receipt.schema
            )));
        }
        if receipt.grants_readiness {
            return Err(DecapodError::ValidationError(format!(
                "DELIVERY_RECEIPT_READINESS_SPOOFING: receipt '{}' asserts grants_readiness=true; delivery receipts NEVER grant Decapod readiness",
                receipt.receipt_id
            )));
        }
        if receipt.sequence != expected_seq {
            return Err(DecapodError::ValidationError(format!(
                "DELIVERY_RECEIPT_SEQUENCE_GAP: receipt '{}' has sequence {}, expected {expected_seq}",
                receipt.receipt_id, receipt.sequence
            )));
        }
        if receipt.prev_receipt_sha256 != expected_prev {
            return Err(DecapodError::ValidationError(format!(
                "DELIVERY_RECEIPT_CHAIN_BROKEN: receipt '{}' prev_receipt_sha256 does not match prior receipt",
                receipt.receipt_id
            )));
        }
        let computed = receipt.compute_digest()?;
        if computed != receipt.receipt_sha256 {
            return Err(DecapodError::ValidationError(format!(
                "DELIVERY_RECEIPT_DIGEST_MISMATCH: receipt '{}' digest '{}' != computed '{computed}'",
                receipt.receipt_id, receipt.receipt_sha256
            )));
        }
        expected_prev = Some(computed);
    }

    Ok(ReceiptChainVerification {
        verified: true,
        chain_len: chain.len(),
        head_receipt_sha256: expected_prev,
        grants_readiness: false,
    })
}

// --- CLI Surface (`decapod delivery ...`) ---

#[derive(Args, Debug)]
pub struct DeliveryCli {
    #[clap(subcommand)]
    pub command: DeliveryCommand,
}

#[derive(Subcommand, Debug)]
pub enum DeliveryCommand {
    /// Resolve effective tri-mode delivery posture for a repo anchor and environment.
    PolicyEval {
        #[clap(long)]
        policy: PathBuf,
        #[clap(long = "repo-id")]
        repo_id: String,
        #[clap(long = "commit-sha")]
        commit_sha: String,
        #[clap(long)]
        branch: Option<String>,
        #[clap(long)]
        tag: Option<String>,
        #[clap(long)]
        environment: String,
    },
    /// Admit and prepare a scrubbed BYO executor invocation from policy + request JSON files.
    Dispatch {
        #[clap(long)]
        policy: PathBuf,
        #[clap(long)]
        request: PathBuf,
    },
    /// Reconcile an independent executor readback observation JSON against expected commit/digest.
    Readback {
        #[clap(long = "repo-id")]
        repo_id: String,
        #[clap(long = "commit-sha")]
        commit_sha: String,
        #[clap(long)]
        branch: Option<String>,
        #[clap(long)]
        tag: Option<String>,
        #[clap(long = "expected-digest")]
        expected_digest: Option<String>,
        #[clap(long)]
        observation: PathBuf,
    },
    /// Verify a hash-chained JSON array of decapod.delivery.receipt.v1 records.
    VerifyReceipts {
        #[clap(long)]
        receipts: PathBuf,
    },
}

pub fn run_delivery_cli(cli: DeliveryCli, _cwd: &Path) -> Result<(), DecapodError> {
    let now = now_unix_secs();
    match cli.command {
        DeliveryCommand::PolicyEval {
            policy,
            repo_id,
            commit_sha,
            branch,
            tag,
            environment,
        } => {
            let parsed_policy: DeliveryPolicyV1 =
                parse_policy_str(&fs::read_to_string(&policy).map_err(DecapodError::IoError)?)?;
            let hash_alg = GitHashAlg::detect_from_sha(&commit_sha).unwrap_or(GitHashAlg::Sha1);
            let anchor = DeliveryRepoAnchor {
                repo_id,
                commit_sha,
                hash_alg,
                branch,
                tag,
            };
            let posture = parsed_policy.resolve_effective_mode(&anchor, &environment)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&posture).map_err(|e| {
                    DecapodError::ValidationError(format!("serialization failed: {e}"))
                })?
            );
            Ok(())
        }
        DeliveryCommand::Dispatch { policy, request } => {
            let parsed_policy: DeliveryPolicyV1 =
                parse_policy_str(&fs::read_to_string(&policy).map_err(DecapodError::IoError)?)?;
            let req: DeliveryExecutionRequest =
                serde_json::from_str(&fs::read_to_string(&request).map_err(DecapodError::IoError)?)
                    .map_err(|e| {
                        DecapodError::ValidationError(format!("invalid dispatch request: {e}"))
                    })?;
            let invocation = admit_executor_dispatch(&parsed_policy, &req, now)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&invocation).map_err(|e| {
                    DecapodError::ValidationError(format!("serialization failed: {e}"))
                })?
            );
            Ok(())
        }
        DeliveryCommand::Readback {
            repo_id,
            commit_sha,
            branch,
            tag,
            expected_digest,
            observation,
        } => {
            let hash_alg = GitHashAlg::detect_from_sha(&commit_sha).unwrap_or(GitHashAlg::Sha1);
            let anchor = DeliveryRepoAnchor {
                repo_id,
                commit_sha,
                hash_alg,
                branch,
                tag,
            };
            anchor.validate()?;
            let obs: ReadbackTransportObservation = serde_json::from_str(
                &fs::read_to_string(&observation).map_err(DecapodError::IoError)?,
            )
            .map_err(|e| DecapodError::ValidationError(format!("invalid observation JSON: {e}")))?;
            let (outcome, detail) =
                reconcile_independent_readback(&anchor, expected_digest.as_deref(), &obs);
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "outcome": outcome,
                    "detail": detail,
                    "grants_readiness": false,
                }))
                .map_err(|e| DecapodError::ValidationError(format!("serialization failed: {e}")))?
            );
            Ok(())
        }
        DeliveryCommand::VerifyReceipts { receipts } => {
            let chain: Vec<DeliveryReceiptV1> = serde_json::from_str(
                &fs::read_to_string(&receipts).map_err(DecapodError::IoError)?,
            )
            .map_err(|e| DecapodError::ValidationError(format!("invalid receipts JSON: {e}")))?;
            let verified = verify_delivery_receipt_chain(&chain)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&verified).map_err(|e| {
                    DecapodError::ValidationError(format!("serialization failed: {e}"))
                })?
            );
            Ok(())
        }
    }
}

pub fn parse_policy_str(raw: &str) -> Result<DeliveryPolicyV1, DecapodError> {
    let trimmed = raw.trim();
    let policy: DeliveryPolicyV1 = if trimmed.starts_with('{') {
        serde_json::from_str(trimmed).map_err(|e| {
            DecapodError::ValidationError(format!("invalid JSON delivery policy: {e}"))
        })?
    } else {
        toml::from_str(trimmed).map_err(|e| {
            DecapodError::ValidationError(format!("invalid TOML delivery policy: {e}"))
        })?
    };
    policy.validate()?;
    Ok(policy)
}

// --- Internal Helpers ---

fn ref_matches(pattern: &str, anchor: &DeliveryRepoAnchor) -> bool {
    let p = pattern.trim();
    let matches_str = |v: &str| {
        if p == "*" {
            true
        } else if let Some(prefix) = p.strip_suffix('*') {
            v.starts_with(prefix)
        } else {
            v == p
        }
    };
    anchor.branch.as_deref().is_some_and(matches_str)
        || anchor.tag.as_deref().is_some_and(matches_str)
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("{:x}", h.finalize())
}

fn encode_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn decode_hex_vec(raw: &str) -> Result<Vec<u8>, DecapodError> {
    let trimmed = raw.trim();
    if !trimmed.len().is_multiple_of(2) {
        return Err(DecapodError::ValidationError("odd hex length".to_string()));
    }
    let mut out = Vec::with_capacity(trimmed.len() / 2);
    for chunk in trimmed.as_bytes().chunks_exact(2) {
        let hi = match chunk[0] {
            b'0'..=b'9' => chunk[0] - b'0',
            b'a'..=b'f' => chunk[0] - b'a' + 10,
            b'A'..=b'F' => chunk[0] - b'A' + 10,
            _ => {
                return Err(DecapodError::ValidationError(
                    "invalid hex byte".to_string(),
                ));
            }
        };
        let lo = match chunk[1] {
            b'0'..=b'9' => chunk[1] - b'0',
            b'a'..=b'f' => chunk[1] - b'a' + 10,
            b'A'..=b'F' => chunk[1] - b'A' + 10,
            _ => {
                return Err(DecapodError::ValidationError(
                    "invalid hex byte".to_string(),
                ));
            }
        };
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_anchor() -> DeliveryRepoAnchor {
        DeliveryRepoAnchor {
            repo_id: "acme/api".to_string(),
            commit_sha: "1111111111111111111111111111111111111111".to_string(),
            hash_alg: GitHashAlg::Sha1,
            branch: Some("main".to_string()),
            tag: Some("v2.1.0".to_string()),
        }
    }

    fn sample_executor() -> DeliveryExecutorDescriptor {
        DeliveryExecutorDescriptor {
            schema: DELIVERY_EXECUTOR_SCHEMA.to_string(),
            executor_id: "argo-prod".to_string(),
            provider_kind: ToolingProviderKind::ArgoRollouts,
            transport: ExecutorTransport::ScrubbedStdioJsonRpc,
            supported_verbs: [
                DeliveryVerb::Observe,
                DeliveryVerb::Plan,
                DeliveryVerb::Execute,
                DeliveryVerb::AbortOrRollback,
                DeliveryVerb::Readback,
            ]
            .into_iter()
            .collect(),
            allowed_env_keys: ["DEPLOY_REGION"].into_iter().map(String::from).collect(),
            secret_ref_handles: ["secretref:argo/prod-token"]
                .into_iter()
                .map(String::from)
                .collect(),
        }
    }

    #[test]
    fn observe_only_default_fails_closed_with_delivery_execution_disabled() {
        let policy = DeliveryPolicyV1::default();
        let req = DeliveryExecutionRequest {
            anchor: sample_anchor(),
            environment: "production".to_string(),
            verb: DeliveryVerb::Execute,
            executor: sample_executor(),
            operator: None,
            validate_proof: None,
            admission: None,
            parameters: BTreeMap::new(),
            inherited_env: BTreeMap::new(),
        };
        let err = admit_executor_dispatch(&policy, &req, 1_700_000_000).unwrap_err();
        assert!(err.to_string().contains(DELIVERY_EXECUTION_DISABLED_CODE));

        // Plan/Observe remain allowed in ObserveOnly.
        let mut plan_req = req;
        plan_req.verb = DeliveryVerb::Plan;
        let inv = admit_executor_dispatch(&policy, &plan_req, 1_700_000_000).expect("plan ok");
        assert_eq!(inv.effective_mode, DeliveryMode::ObserveOnly);
    }

    #[test]
    fn autonomous_hook_blocks_unverified_sha_and_honors_instant_kill_switch() {
        let now = 1_700_000_000;
        let anchor = sample_anchor();
        let mut policy = DeliveryPolicyV1 {
            schema: DELIVERY_POLICY_SCHEMA.to_string(),
            global_kill_switch: false,
            default_mode: DeliveryMode::ObserveOnly,
            rules: vec![DeliveryPolicyRule {
                rule_id: "prod-auto".to_string(),
                repo_id: "acme/api".to_string(),
                ref_pattern: "main".to_string(),
                environment: "production".to_string(),
                mode: DeliveryMode::AutonomousHookDelivery,
                allowed_operator_roles: BTreeSet::new(),
                require_step_up_auth: false,
                allowed_hooks: [DeliveryLifecycleHook::OnVerifiedMerge]
                    .into_iter()
                    .collect(),
                kill_switch_active: false,
            }],
        };
        let key = b"super-secret-signing-key-32bytes!";
        let proof = ValidateProofRef {
            proof_sha256: "a".repeat(64),
            anchor: anchor.clone(),
            publication_ready: true,
            validated_at_unix: now - 10,
            expires_at_unix: now + 600,
            self_certified: false,
        };
        let hook = emit_delivery_hook_envelope(
            &policy,
            &anchor,
            "production",
            DeliveryLifecycleHook::OnVerifiedMerge,
            ToolingProviderKind::ArgoCd,
            &proof,
            None,
            key,
            now,
        )
        .expect("emit hook");
        assert!(verify_delivery_hook_envelope(&hook, key).expect("verify sig"));

        // Mismatched SHA proof -> blocked.
        let mut bad_proof = proof.clone();
        bad_proof.anchor.commit_sha = "2222222222222222222222222222222222222222".to_string();
        assert!(
            emit_delivery_hook_envelope(
                &policy,
                &anchor,
                "production",
                DeliveryLifecycleHook::OnVerifiedMerge,
                ToolingProviderKind::ArgoCd,
                &bad_proof,
                None,
                key,
                now,
            )
            .unwrap_err()
            .to_string()
            .contains("DELIVERY_VALIDATE_PROOF_SHA_MISMATCH")
        );

        // Instant kill-switch -> falls back to observe_only with DELIVERY_EXECUTION_DISABLED.
        policy.rules[0].kill_switch_active = true;
        assert!(
            emit_delivery_hook_envelope(
                &policy,
                &anchor,
                "production",
                DeliveryLifecycleHook::OnVerifiedMerge,
                ToolingProviderKind::ArgoCd,
                &proof,
                None,
                key,
                now,
            )
            .unwrap_err()
            .to_string()
            .contains(DELIVERY_EXECUTION_DISABLED_CODE)
        );
    }

    #[test]
    fn readback_fails_closed_to_unknown_outcome_and_receipts_reject_readiness_spoofing() {
        let anchor = sample_anchor();
        let ambiguous = ReadbackTransportObservation {
            transport_ok: false,
            timed_out: true,
            ambiguous_partial_response: true,
            observed_commit_sha: Some(anchor.commit_sha.clone()),
            observed_artifact_digest: None,
            provider_status: Some("succeeded".to_string()),
            detail: None,
        };
        let (outcome, _) = reconcile_independent_readback(&anchor, None, &ambiguous);
        assert_eq!(outcome, DeliveryReceiptOutcome::UnknownOutcome);

        let r1 = build_delivery_receipt(
            "rcpt-1".to_string(),
            None,
            anchor.clone(),
            "production".to_string(),
            DeliveryMode::OperatorGovernedExecute,
            DeliveryVerb::Execute,
            Some("b".repeat(64)),
            None,
            DeliveryReceiptOutcome::Dispatched,
            "dispatched".to_string(),
            1_700_000_000,
        )
        .expect("r1");
        let r2 = build_delivery_receipt(
            "rcpt-2".to_string(),
            Some(&r1),
            anchor,
            "production".to_string(),
            DeliveryMode::OperatorGovernedExecute,
            DeliveryVerb::Readback,
            Some("b".repeat(64)),
            None,
            DeliveryReceiptOutcome::UnknownOutcome,
            "transport timeout".to_string(),
            1_700_000_005,
        )
        .expect("r2");
        assert!(
            verify_delivery_receipt_chain(&[r1.clone(), r2.clone()])
                .expect("chain ok")
                .verified
        );

        let mut spoofed = r2;
        spoofed.grants_readiness = true;
        assert!(
            verify_delivery_receipt_chain(&[r1, spoofed])
                .unwrap_err()
                .to_string()
                .contains("DELIVERY_RECEIPT_READINESS_SPOOFING")
        );
    }
}
