//! Universal Extension SDK Manifest (`decapod.extension-manifest.v1`),
//! Provider Capability Declaration (`decapod.infra.provider.v1`), Scrubbed
//! Stdio JSON-RPC 2.0 Carrier (`decapod.plugin.rpc.v1`), WASM Component
//! (`wasm32-wasip2`) Capability Contract, and Adversarial Conformance Verifier
//! (`decapod ext verify`) for `DecapodLabs/decapod#2450`.
//!
//! Enforces non-negotiable extension safety invariants:
//! - `grants_readiness: false` unconditionally (any extension claiming
//!   `grants_readiness: true` is rejected fail-closed).
//! - Default `execution_mode = read_only_observation`.
//! - Default-deny egress allowlist (zero egress by default; rejects HTTP, IP
//!   literals, loopback/RFC1918/IMDS/metadata hosts, userinfo, fragments,
//!   wildcards, and redirects).
//! - Two confinement-safe carriers: `wasm32-wasip2` (bounded fuel/memory,
//!   host-brokered `decapod:http-egress` WIT, zero raw sockets/FS/env) and
//!   scrubbed stdio JSON-RPC 2.0 (`decapod.plugin.rpc.v1`) under OS sandbox.
//! - Adversarial verification harness checking determinism, SSRF/IMDS/redirect
//!   vectors, secret-canary redaction, `grants_readiness: true` refusal, and
//!   resource-bound termination.

use crate::core::confinement_assurance::RequiredSandboxLevel;
use crate::core::crypto_agility::{CryptoAgilityDescriptor, decode_hex, encode_hex_lower};
use crate::core::secret_registry::{CanaryRedactor, detect_plaintext_secret_violation};
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::net::IpAddr;

pub const EXTENSION_MANIFEST_SCHEMA: &str = "decapod.extension-manifest.v1";
pub const INFRA_PROVIDER_SCHEMA: &str = "decapod.infra.provider.v1";
pub const PLUGIN_RPC_SCHEMA: &str = "decapod.plugin.rpc.v1";
pub const EXT_VERIFY_REPORT_SCHEMA: &str = "decapod.ext-verify-report.v1";
pub const MARKETPLACE_ADMISSION_SCHEMA: &str = "decapod.marketplace-admission.v1";
pub const CONTINUATION_OBSERVATION_SCHEMA: &str = "decapod.continuation-observation.v1";
pub const CONTINUATION_PROPOSAL_SCHEMA: &str = "decapod.continuation-proposal.v1";
pub const MAX_CONTINUATION_PROPOSAL_BYTES: usize = 64 * 1024;
pub const MAX_CONTINUATION_SUPPORTING_REFS: usize = 32;
pub const MAX_CONTINUATION_PRIOR_STEPS: usize = 256;

/// Explicit, machine-readable extension evaluation stages (`#2764`, `#2765`).
///
/// Only `RuntimeAdmission` can admit a plugin for installation or execution,
/// and even then it unconditionally emits `grants_readiness: false`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdmissionStage {
    AuthorLint,
    Conformance,
    RuntimeAdmission,
}

impl AdmissionStage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AuthorLint => "author_lint",
            Self::Conformance => "conformance",
            Self::RuntimeAdmission => "runtime_admission",
        }
    }
}

pub const MAX_WASM_FUEL_LIMIT: u64 = 100_000_000;
pub const MAX_EXTENSION_MEMORY_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_EXTENSION_WALL_MS: u64 = 60_000;
pub const MAX_PLUGIN_RPC_PAYLOAD_BYTES: usize = 4 * 1024 * 1024;

/// Allowed extension execution mode; `ReadOnlyObservation` is the strict default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtensionExecutionMode {
    #[default]
    ReadOnlyObservation,
    GovernedDeliveryAction,
}

/// Confinement-safe extension execution carrier (`decapod-provider-sdk`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "carrier_kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ExtensionCarrier {
    /// WASM Component (`wasm32-wasip2`) with strict fuel/memory caps and
    /// host-brokered `decapod:http-egress` WIT (no raw sockets/FS/env).
    WasmComponentWasip2 {
        wit_world: String,
        fuel_limit: u64,
        max_memory_bytes: u64,
        allow_raw_sockets: bool,
        allow_raw_fs: bool,
        allow_raw_env: bool,
        host_brokered_http_egress: bool,
    },
    /// Scrubbed stdio JSON-RPC 2.0 (`decapod.plugin.rpc.v1`) under OS/container
    /// confinement (`confinement_assurance`).
    ScrubbedStdioJsonRpc {
        protocol_schema: String,
        required_sandbox: RequiredSandboxLevel,
        env_scrubbed: bool,
        timeout_ms: u64,
        max_payload_bytes: usize,
    },
}

impl ExtensionCarrier {
    pub fn kind_str(&self) -> &'static str {
        match self {
            Self::WasmComponentWasip2 { .. } => "wasm_component_wasip2",
            Self::ScrubbedStdioJsonRpc { .. } => "scrubbed_stdio_json_rpc",
        }
    }

    /// Cross-check a requested runtime target triple against the manifest's declared carrier.
    ///
    /// - `WasmComponentWasip2` requires target `"wasm32-wasip2"` (or `"wasm32-wasip2-*"`).
    /// - `ScrubbedStdioJsonRpc` requires a non-WASM OS/arch target triple (e.g.
    ///   `aarch64-apple-darwin`, `x86_64-unknown-linux-gnu`, `x86_64-pc-windows-msvc`).
    pub fn validate_target_compatibility(&self, target: &str) -> Result<(), &'static str> {
        let trimmed = target.trim();
        if trimmed.is_empty()
            || trimmed.len() > 96
            || !trimmed
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return Err("MARKET_CARRIER_TARGET_MISMATCH");
        }
        let lower = trimmed.to_ascii_lowercase();
        match self {
            Self::WasmComponentWasip2 { .. } => {
                if lower == "wasm32-wasip2" || lower.starts_with("wasm32-wasip2-") {
                    Ok(())
                } else {
                    Err("MARKET_CARRIER_TARGET_MISMATCH")
                }
            }
            Self::ScrubbedStdioJsonRpc { .. } => {
                if lower.starts_with("wasm") || !lower.contains('-') {
                    Err("MARKET_CARRIER_TARGET_MISMATCH")
                } else {
                    Ok(())
                }
            }
        }
    }
}

/// Default-deny outbound egress policy for an extension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtensionEgressPolicy {
    pub default_deny: bool,
    #[serde(default)]
    pub allowed_https_hosts: Vec<String>,
    #[serde(default)]
    pub allow_redirects: bool,
}

impl Default for ExtensionEgressPolicy {
    fn default() -> Self {
        Self {
            default_deny: true,
            allowed_https_hosts: Vec::new(),
            allow_redirects: false,
        }
    }
}

/// Hard resource termination bounds enforced for every extension invocation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtensionResourceBounds {
    pub max_wall_ms: u64,
    pub max_memory_bytes: u64,
    pub max_output_bytes: usize,
}

/// Signed extension manifest (`decapod.extension-manifest.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtensionManifest {
    pub schema: String,
    pub provider_schema: String,
    pub extension_id: String,
    pub version: String,
    pub execution_mode: ExtensionExecutionMode,
    /// Unconditional invariant: MUST be `false`. Extensions can never grant
    /// `decapod validate` or publication readiness.
    pub grants_readiness: bool,
    pub carrier: ExtensionCarrier,
    pub egress_policy: ExtensionEgressPolicy,
    pub resource_bounds: ExtensionResourceBounds,
    pub artifact_sha256: String,
    pub crypto_agility: CryptoAgilityDescriptor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signer_public_key_hex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature_hex: Option<String>,
}

/// Canonical signing payload for `ExtensionManifest` excluding `signature_hex`.
#[derive(Serialize)]
struct CanonicalManifestPayload<'a> {
    schema: &'a str,
    provider_schema: &'a str,
    extension_id: &'a str,
    version: &'a str,
    execution_mode: ExtensionExecutionMode,
    grants_readiness: bool,
    carrier: &'a ExtensionCarrier,
    egress_policy: &'a ExtensionEgressPolicy,
    resource_bounds: &'a ExtensionResourceBounds,
    artifact_sha256: &'a str,
    crypto_agility: &'a CryptoAgilityDescriptor,
    signer_public_key_hex: &'a Option<String>,
}

impl ExtensionManifest {
    pub fn canonical_payload_bytes(&self) -> Result<Vec<u8>, String> {
        let payload = CanonicalManifestPayload {
            schema: &self.schema,
            provider_schema: &self.provider_schema,
            extension_id: &self.extension_id,
            version: &self.version,
            execution_mode: self.execution_mode,
            grants_readiness: self.grants_readiness,
            carrier: &self.carrier,
            egress_policy: &self.egress_policy,
            resource_bounds: &self.resource_bounds,
            artifact_sha256: &self.artifact_sha256,
            crypto_agility: &self.crypto_agility,
            signer_public_key_hex: &self.signer_public_key_hex,
        };
        serde_json::to_vec(&payload).map_err(|e| format!("EXT_MANIFEST_SERIALIZE: {e}"))
    }

    pub fn manifest_digest_sha256(&self) -> Result<String, String> {
        Ok(encode_hex_lower(&Sha256::digest(
            self.canonical_payload_bytes()?,
        )))
    }
}

/// Scrubbed stdio JSON-RPC 2.0 request (`decapod.plugin.rpc.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginRpcRequest {
    pub jsonrpc: String,
    pub protocol_schema: String,
    pub id: String,
    pub method: String,
    pub params: serde_json::Value,
}

/// Scrubbed stdio JSON-RPC 2.0 response (`decapod.plugin.rpc.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginRpcResponse {
    pub jsonrpc: String,
    pub protocol_schema: String,
    pub id: String,
    pub grants_readiness: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub const ALLOWED_PLUGIN_RPC_METHODS: &[&str] = &[
    "capabilities",
    "observe_graph",
    "observe_delta",
    "health",
    "constitution.metadata",
    "constitution.list",
    "constitution.get",
    "constitution.search",
    "constitution.links",
];

impl PluginRpcRequest {
    pub fn validate(&self) -> Result<(), String> {
        if self.jsonrpc != "2.0" || self.protocol_schema != PLUGIN_RPC_SCHEMA {
            return Err("PLUGIN_RPC_INVALID_PROTOCOL".to_string());
        }
        if !ALLOWED_PLUGIN_RPC_METHODS.contains(&self.method.as_str()) {
            return Err(format!(
                "PLUGIN_RPC_METHOD_DENIED: `{}` is not in read-only allowlist",
                self.method
            ));
        }
        let encoded = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        if encoded.len() > MAX_PLUGIN_RPC_PAYLOAD_BYTES {
            return Err("PLUGIN_RPC_PAYLOAD_TOO_LARGE".to_string());
        }
        Ok(())
    }
}

// ============================================================================
// Versioned Interrupted-Work Continuation Contract (`#2782`)
// Carried strictly inside `observe_delta` of `decapod.plugin.rpc.v1`.
// ============================================================================

/// Execution run lifecycle status observed by the host (`#2782`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContinuationRunStatus {
    Active,
    Interrupted,
    Cancelled,
    Completed,
    Unknown,
}

/// Ordered evidence cursor provided by the host (`#2782`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContinuationEvidenceCursor {
    pub cursor_id: String,
    pub sequence: u64,
    pub expires_at_secs: u64,
    pub expired: bool,
    #[serde(default)]
    pub ordered_event_refs: Vec<String>,
}

/// Observed state of a prior step attempt (`#2782`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepAttemptState {
    Verified,
    DispatchedReplyMissing,
    Failed,
    Conflicting,
    Unknown,
}

/// Single step/attempt observation supplied in `decapod.continuation-observation.v1`.
///
/// Retry-survival semantics:
/// - Survives retry: `logical_step_ref`, `input_revision` (when input is unchanged).
/// - Changes on retry or ownership transfer: `attempt_ref`, `generation`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepAttemptObservation {
    pub logical_step_ref: String,
    pub attempt_ref: String,
    pub generation: u64,
    pub input_revision: String,
    pub state: StepAttemptState,
    pub sequence: u64,
    #[serde(default)]
    pub evidence_refs: Vec<String>,
    #[serde(default)]
    pub result_digest: Option<String>,
}

/// Observation carried in `observe_delta` params (`decapod.continuation-observation.v1`).
///
/// Retry-survival semantics:
/// - `project_ref`, `task_ref`, `run_ref`, `logical_step_ref`, and `input_revision`
///   survive retry of the same logical step.
/// - `attempt_ref` and `current_generation` change on retry or ownership transfer.
/// - Missing fields stay `None` and are listed in `unknown_fields` rather than fabricated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContinuationObservation {
    pub schema: String,
    pub project_ref: String,
    pub task_ref: String,
    pub run_ref: String,
    pub run_status: ContinuationRunStatus,
    #[serde(default)]
    pub logical_step_ref: Option<String>,
    #[serde(default)]
    pub attempt_ref: Option<String>,
    #[serde(default)]
    pub current_generation: Option<u64>,
    #[serde(default)]
    pub input_revision: Option<String>,
    #[serde(default)]
    pub evidence_cursor: Option<ContinuationEvidenceCursor>,
    #[serde(default)]
    pub prior_steps: Vec<StepAttemptObservation>,
    #[serde(default)]
    pub unknown_fields: Vec<String>,
    #[serde(default)]
    pub unavailable_observations: Vec<String>,
}

impl ContinuationObservation {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema != CONTINUATION_OBSERVATION_SCHEMA {
            return Err(format!(
                "CONTINUATION_UNSUPPORTED_SCHEMA_VERSION: expected `{CONTINUATION_OBSERVATION_SCHEMA}`, got `{}`",
                self.schema
            ));
        }
        for (field, val) in [
            ("project_ref", self.project_ref.as_str()),
            ("task_ref", self.task_ref.as_str()),
            ("run_ref", self.run_ref.as_str()),
        ] {
            let trimmed = val.trim();
            if trimmed.is_empty() || trimmed.len() > 128 {
                return Err(format!(
                    "CONTINUATION_INVALID_REF: `{field}` must be 1..=128 chars"
                ));
            }
            detect_plaintext_secret_violation(field, trimmed).map_err(|e| format!("{e}"))?;
        }
        if self.prior_steps.len() > MAX_CONTINUATION_PRIOR_STEPS {
            return Err("CONTINUATION_PRIOR_STEPS_EXCEEDS_BOUND".to_string());
        }
        for step in &self.prior_steps {
            if step.logical_step_ref.trim().is_empty()
                || step.attempt_ref.trim().is_empty()
                || step.input_revision.trim().is_empty()
                || step.sequence == 0
            {
                return Err("CONTINUATION_INVALID_STEP_OBSERVATION".to_string());
            }
        }
        Ok(())
    }
}

/// Bounded inert proposal kinds (`decapod.continuation-proposal.v1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContinuationProposalKind {
    NextStep,
    Wait,
    Readback,
    Blocker,
    Stop,
}

/// Conditions under which a host may consider a proposal valid.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProposalValidityConditions {
    pub required_run_ref: String,
    #[serde(default)]
    pub required_generation: Option<u64>,
    #[serde(default)]
    pub required_input_revision: Option<String>,
    #[serde(default)]
    pub required_cursor_sequence: Option<u64>,
    #[serde(default)]
    pub expires_at_secs: Option<u64>,
}

/// Hard output & cardinality bounds carried by every continuation proposal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProposalBounds {
    pub max_candidates: usize,
    pub max_output_bytes: usize,
    pub max_supporting_refs: usize,
}

/// Strictly inert proposal returned inside `observe_delta` result
/// (`decapod.continuation-proposal.v1`, `#2782`).
///
/// `#[serde(deny_unknown_fields)]` guarantees proposals cannot smuggle executable
/// commands, task mutations, resource claims, or readiness certifications.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContinuationProposal {
    pub schema: String,
    pub proposal_kind: ContinuationProposalKind,
    #[serde(default)]
    pub target_logical_step_ref: Option<String>,
    #[serde(default)]
    pub target_attempt_ref: Option<String>,
    pub reason_code: String,
    pub reason: String,
    #[serde(default)]
    pub supporting_refs: Vec<String>,
    pub validity_conditions: ProposalValidityConditions,
    pub bounds: ProposalBounds,
    #[serde(default)]
    pub unavailable_observations: Vec<String>,
    /// Unconditional invariant: MUST be `false`.
    pub grants_readiness: bool,
    /// Unconditional invariant: MUST be `0` (replay & proposal are strictly inert).
    pub side_effects_performed: usize,
}

impl ContinuationProposal {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema != CONTINUATION_PROPOSAL_SCHEMA {
            return Err(format!(
                "CONTINUATION_UNSUPPORTED_SCHEMA_VERSION: expected `{CONTINUATION_PROPOSAL_SCHEMA}`, got `{}`",
                self.schema
            ));
        }
        if self.grants_readiness {
            return Err(
                "CONTINUATION_GRANTS_READINESS_FORBIDDEN: proposals may never set grants_readiness=true"
                    .to_string(),
            );
        }
        if self.side_effects_performed != 0 {
            return Err(
                "CONTINUATION_SIDE_EFFECTS_FORBIDDEN: proposals and replay must be strictly inert (side_effects_performed=0)"
                    .to_string(),
            );
        }
        if self.reason_code.trim().is_empty()
            || self.reason_code.len() > 96
            || self.reason.trim().is_empty()
            || self.reason.len() > 512
        {
            return Err("CONTINUATION_INVALID_REASON".to_string());
        }
        if self.bounds.max_candidates != 1
            || self.bounds.max_output_bytes == 0
            || self.bounds.max_output_bytes > MAX_CONTINUATION_PROPOSAL_BYTES
            || self.bounds.max_supporting_refs == 0
            || self.bounds.max_supporting_refs > MAX_CONTINUATION_SUPPORTING_REFS
        {
            return Err("CONTINUATION_BOUNDS_INVALID".to_string());
        }
        if self.supporting_refs.len() > self.bounds.max_supporting_refs
            || self.supporting_refs.len() > MAX_CONTINUATION_SUPPORTING_REFS
        {
            return Err("CONTINUATION_SUPPORTING_REFS_EXCEEDS_BOUND".to_string());
        }
        if self.validity_conditions.required_run_ref.trim().is_empty() {
            return Err("CONTINUATION_MISSING_REQUIRED_RUN_REF".to_string());
        }
        detect_plaintext_secret_violation("proposal.reason", &self.reason)
            .map_err(|e| format!("{e}"))?;
        let encoded = serde_json::to_vec(self).map_err(|e| format!("CONTINUATION_ENCODE: {e}"))?;
        if encoded.len() > MAX_CONTINUATION_PROPOSAL_BYTES
            || encoded.len() > self.bounds.max_output_bytes
        {
            return Err("CONTINUATION_OUTPUT_LIMIT_EXCEEDED".to_string());
        }
        Ok(())
    }
}

/// Validate a strict `decapod.plugin.rpc.v1` request/response pair, enforcing
/// `decapod.continuation-observation.v1` / `decapod.continuation-proposal.v1`
/// whenever `observe_delta` carries a versioned `"schema"` field while
/// preserving full backwards compatibility for unmodified v1 callers.
pub fn validate_continuation_observe_delta_exchange(
    request: &PluginRpcRequest,
    response: &PluginRpcResponse,
) -> Result<Option<ContinuationProposal>, String> {
    request.validate()?;
    if response.jsonrpc != "2.0" || response.protocol_schema != PLUGIN_RPC_SCHEMA {
        return Err("PLUGIN_RPC_INVALID_PROTOCOL".to_string());
    }
    if response.grants_readiness {
        return Err("EXT_GRANTS_READINESS_FORBIDDEN".to_string());
    }
    if response.id != request.id {
        return Err("PLUGIN_RPC_RESPONSE_ID_MISMATCH".to_string());
    }
    if request.method != "observe_delta" {
        return Ok(None);
    }
    let Some(schema_val) = request.params.get("schema") else {
        // Legacy v1 `observe_delta` caller without continuation schema: preserve unmodified compatibility.
        return Ok(None);
    };
    let schema_str = schema_val
        .as_str()
        .ok_or_else(|| "CONTINUATION_UNSUPPORTED_SCHEMA_VERSION".to_string())?;
    if schema_str != CONTINUATION_OBSERVATION_SCHEMA {
        return Err(format!(
            "CONTINUATION_UNSUPPORTED_SCHEMA_VERSION: unsupported observation schema `{schema_str}`"
        ));
    }
    let obs: ContinuationObservation = serde_json::from_value(request.params.clone())
        .map_err(|e| format!("CONTINUATION_OBSERVATION_INVALID: {e}"))?;
    obs.validate()?;

    if let Some(ref result_val) = response.result {
        let proposal: ContinuationProposal = serde_json::from_value(result_val.clone())
            .map_err(|e| format!("CONTINUATION_PROPOSAL_INVALID: {e}"))?;
        proposal.validate()?;
        if proposal.validity_conditions.required_run_ref != obs.run_ref {
            return Err("CONTINUATION_PROPOSAL_RUN_REF_MISMATCH".to_string());
        }
        return Ok(Some(proposal));
    }
    if response.error.is_some() {
        return Ok(None);
    }
    Err("CONTINUATION_MISSING_PROPOSAL_RESULT".to_string())
}

/// Pure, strictly inert reference continuation evaluator (`#2782`).
///
/// Performs zero I/O, zero dispatches, and zero mutations (`side_effects_performed = 0`,
/// `grants_readiness = false`). Deterministic across identical and replayed inputs.
pub fn evaluate_continuation_observation(
    obs: &ContinuationObservation,
    next_logical_step_candidate: Option<&str>,
    now_secs: u64,
) -> ContinuationProposal {
    let base_bounds = ProposalBounds {
        max_candidates: 1,
        max_output_bytes: MAX_CONTINUATION_PROPOSAL_BYTES,
        max_supporting_refs: MAX_CONTINUATION_SUPPORTING_REFS,
    };
    let mut supporting_refs: Vec<String> = Vec::new();
    let mut push_ref = |r: &str| {
        if supporting_refs.len() < MAX_CONTINUATION_SUPPORTING_REFS
            && !supporting_refs.iter().any(|existing| existing == r)
        {
            supporting_refs.push(r.to_string());
        }
    };
    if let Some(ref cur) = obs.evidence_cursor {
        for ev in &cur.ordered_event_refs {
            push_ref(ev);
        }
    }
    for s in &obs.prior_steps {
        for ev in &s.evidence_refs {
            push_ref(ev);
        }
    }

    let make_validity = || ProposalValidityConditions {
        required_run_ref: obs.run_ref.clone(),
        required_generation: obs.current_generation,
        required_input_revision: obs.input_revision.clone(),
        required_cursor_sequence: obs.evidence_cursor.as_ref().map(|c| c.sequence),
        expires_at_secs: obs.evidence_cursor.as_ref().map(|c| c.expires_at_secs),
    };

    let build = |kind: ContinuationProposalKind,
                 step: Option<String>,
                 attempt: Option<String>,
                 code: &str,
                 reason: String,
                 extra_unavail: Vec<String>| ContinuationProposal {
        schema: CONTINUATION_PROPOSAL_SCHEMA.to_string(),
        proposal_kind: kind,
        target_logical_step_ref: step,
        target_attempt_ref: attempt,
        reason_code: code.to_string(),
        reason,
        supporting_refs: supporting_refs.clone(),
        validity_conditions: make_validity(),
        bounds: base_bounds.clone(),
        unavailable_observations: {
            let mut u = obs.unavailable_observations.clone();
            for x in extra_unavail {
                if !u.contains(&x) {
                    u.push(x);
                }
            }
            u
        },
        grants_readiness: false,
        side_effects_performed: 0,
    };

    // 1. Cancelled or already completed run -> inert stop.
    if obs.run_status == ContinuationRunStatus::Cancelled {
        return build(
            ContinuationProposalKind::Stop,
            obs.logical_step_ref.clone(),
            obs.attempt_ref.clone(),
            "RUN_CANCELLED",
            "Run is cancelled; stop with zero dispatches or mutations.".to_string(),
            vec![],
        );
    }
    if obs.run_status == ContinuationRunStatus::Completed {
        return build(
            ContinuationProposalKind::Stop,
            None,
            None,
            "RUN_COMPLETED",
            "Run is already completed; stop cleanly with zero side effects.".to_string(),
            vec![],
        );
    }

    // 2. Evidence cursor missing or expired -> blocker (cannot trust stale frontier).
    let Some(ref cursor) = obs.evidence_cursor else {
        return build(
            ContinuationProposalKind::Blocker,
            obs.logical_step_ref.clone(),
            obs.attempt_ref.clone(),
            "CURSOR_UNAVAILABLE",
            "Ordered evidence cursor is unavailable; cannot safely compute continuation."
                .to_string(),
            vec!["evidence_cursor".to_string()],
        );
    };
    if cursor.expired || (cursor.expires_at_secs > 0 && now_secs >= cursor.expires_at_secs) {
        return build(
            ContinuationProposalKind::Blocker,
            obs.logical_step_ref.clone(),
            obs.attempt_ref.clone(),
            "CURSOR_EXPIRED",
            format!(
                "Evidence cursor `{}` is expired; refresh host observation before continuing.",
                cursor.cursor_id
            ),
            vec!["fresh_evidence_cursor".to_string()],
        );
    }

    // 3. Deduplicate exact duplicate step observations while checking for reordering,
    //    gaps, conflicting result digests, and stale ownership generations.
    let mut deduped: Vec<&StepAttemptObservation> = Vec::new();
    let mut reordered = false;
    let mut max_seq_seen = 0u64;
    let mut seen_sequences = std::collections::BTreeSet::new();
    let mut result_by_step_attempt: std::collections::BTreeMap<(String, String), String> =
        std::collections::BTreeMap::new();

    for step in &obs.prior_steps {
        if step.state == StepAttemptState::Conflicting {
            return build(
                ContinuationProposalKind::Blocker,
                Some(step.logical_step_ref.clone()),
                Some(step.attempt_ref.clone()),
                "CONFLICTING_RESULT_BLOCKED",
                format!(
                    "Conflicting observation recorded for step `{}` attempt `{}`; human/host reconciliation required.",
                    step.logical_step_ref, step.attempt_ref
                ),
                vec![],
            );
        }
        if let Some(ref digest) = step.result_digest {
            let key = (step.logical_step_ref.clone(), step.attempt_ref.clone());
            if let Some(prev_digest) = result_by_step_attempt.get(&key)
                && prev_digest != digest
            {
                return build(
                    ContinuationProposalKind::Blocker,
                    Some(step.logical_step_ref.clone()),
                    Some(step.attempt_ref.clone()),
                    "CONFLICTING_RESULT_BLOCKED",
                    format!(
                        "Conflicting result digests observed for step `{}` attempt `{}`.",
                        step.logical_step_ref, step.attempt_ref
                    ),
                    vec![],
                );
            }
            result_by_step_attempt.insert(key, digest.clone());
        }
        let is_exact_dup = deduped.iter().any(|d| {
            d.logical_step_ref == step.logical_step_ref
                && d.attempt_ref == step.attempt_ref
                && d.sequence == step.sequence
                && d.state == step.state
                && d.result_digest == step.result_digest
        });
        if is_exact_dup {
            continue;
        }
        if step.sequence < max_seq_seen {
            reordered = true;
        }
        max_seq_seen = max_seq_seen.max(step.sequence);
        seen_sequences.insert(step.sequence);
        deduped.push(step);
    }

    // 4. Stale ownership generation check (observed higher generation or active attempt from older generation).
    if let Some(cur_gen) = obs.current_generation {
        if let Some(higher) = deduped.iter().find(|s| s.generation > cur_gen) {
            return build(
                ContinuationProposalKind::Blocker,
                Some(higher.logical_step_ref.clone()),
                Some(higher.attempt_ref.clone()),
                "STALE_OWNERSHIP_GENERATION",
                format!(
                    "Observed generation {} exceeds current host generation {}; ownership is stale.",
                    higher.generation, cur_gen
                ),
                vec![],
            );
        }
        if let (Some(active_step), Some(active_attempt)) =
            (obs.logical_step_ref.as_deref(), obs.attempt_ref.as_deref())
            && let Some(stale) = deduped.iter().find(|s| {
                s.logical_step_ref == active_step
                    && s.attempt_ref == active_attempt
                    && s.generation < cur_gen
                    && s.state == StepAttemptState::DispatchedReplyMissing
            })
        {
            return build(
                ContinuationProposalKind::Blocker,
                Some(stale.logical_step_ref.clone()),
                Some(stale.attempt_ref.clone()),
                "STALE_OWNERSHIP_GENERATION",
                format!(
                    "Dispatched attempt `{}` belongs to older generation {} (< current {}); refuse unsafe continuation.",
                    stale.attempt_ref, stale.generation, cur_gen
                ),
                vec![],
            );
        }
    }

    // 5. Changed input revision check for active logical step.
    if let (Some(active_step), Some(cur_rev)) = (
        obs.logical_step_ref.as_deref(),
        obs.input_revision.as_deref(),
    ) && let Some(mismatch) = deduped
        .iter()
        .find(|s| s.logical_step_ref == active_step && s.input_revision != cur_rev)
    {
        return build(
            ContinuationProposalKind::Blocker,
            Some(active_step.to_string()),
            obs.attempt_ref.clone(),
            "INPUT_REVISION_CHANGED",
            format!(
                "Input revision for logical step `{active_step}` changed from `{}` to `{cur_rev}`; prior frontier is invalid.",
                mismatch.input_revision
            ),
            vec![],
        );
    }

    // 6. Evidence sequence gap check (contiguous 1..=max_seq_seen and cursor.sequence).
    let expected_upper = max_seq_seen.max(cursor.sequence);
    if expected_upper > 0 {
        for seq in 1..=expected_upper {
            if !seen_sequences.contains(&seq) {
                return build(
                    ContinuationProposalKind::Blocker,
                    obs.logical_step_ref.clone(),
                    obs.attempt_ref.clone(),
                    "SEQUENCE_GAP_BLOCKED",
                    format!(
                        "Missing evidence sequence {seq} below cursor sequence {expected_upper}; refuse to advance frontier across gap."
                    ),
                    vec![format!("evidence_sequence:{seq}")],
                );
            }
        }
    }

    // 7. Reordered reply check -> hold/readback until ordered evidence stabilizes.
    if reordered {
        return build(
            ContinuationProposalKind::Wait,
            obs.logical_step_ref.clone(),
            obs.attempt_ref.clone(),
            "REORDERED_REPLY_HOLD",
            "Observed out-of-order step evidence; wait for canonical cursor ordering before advancing."
                .to_string(),
            vec![],
        );
    }

    // 8. Check dispatched-without-reply step (e.g., Step A verified, Step B dispatched & reply missing).
    //    ONLY verified evidence matching the EXACT (logical_step_ref, attempt_ref, input_revision)
    //    resolves a dispatched step and allows the frontier to advance!
    for dispatched in deduped
        .iter()
        .filter(|s| s.state == StepAttemptState::DispatchedReplyMissing)
    {
        let matching_verified = deduped.iter().any(|v| {
            v.state == StepAttemptState::Verified
                && v.logical_step_ref == dispatched.logical_step_ref
                && v.attempt_ref == dispatched.attempt_ref
                && v.input_revision == dispatched.input_revision
                && v.generation == dispatched.generation
        });
        if !matching_verified {
            return build(
                ContinuationProposalKind::Readback,
                Some(dispatched.logical_step_ref.clone()),
                Some(dispatched.attempt_ref.clone()),
                "DISPATCHED_REPLY_MISSING_READBACK",
                format!(
                    "Logical step `{}` attempt `{}` was dispatched without verified reply; perform readback with zero new dispatches.",
                    dispatched.logical_step_ref, dispatched.attempt_ref
                ),
                vec!["dispatched_attempt_reply".to_string()],
            );
        }
    }

    // 9. Missing unknown critical fields -> do not fabricate; wait/block cleanly.
    if !obs.unknown_fields.is_empty() && obs.current_generation.is_none() {
        return build(
            ContinuationProposalKind::Wait,
            obs.logical_step_ref.clone(),
            obs.attempt_ref.clone(),
            "INSUFFICIENT_OBSERVATION",
            "Required ownership generation is explicitly unknown; wait for complete host observation."
                .to_string(),
            obs.unknown_fields.clone(),
        );
    }

    // 10. All observed steps verified -> propose bounded next logical step (or clean stop).
    if let Some(next_step) = next_logical_step_candidate.filter(|s| !s.trim().is_empty()) {
        build(
            ContinuationProposalKind::NextStep,
            Some(next_step.to_string()),
            None,
            "FRONTIER_ADVANCE_AFTER_VERIFIED_EVIDENCE",
            format!(
                "All prior observed attempts are verified; propose advancing frontier to logical step `{next_step}`."
            ),
            vec![],
        )
    } else {
        build(
            ContinuationProposalKind::Stop,
            None,
            None,
            "NO_REMAINING_STEPS",
            "All observed steps are verified and no subsequent logical step was supplied."
                .to_string(),
            vec![],
        )
    }
}

/// Validate a single host entry inside an extension's `allowed_https_hosts`.
/// Rejects IP literals, wildcards, loopback, RFC1918, link-local, IMDS,
/// cloud metadata hostnames, paths, ports, userinfo, and non-DNS characters.
pub fn validate_extension_egress_host(host: &str) -> Result<(), String> {
    let trimmed = host.trim();
    if trimmed.is_empty() || trimmed.len() > 253 {
        return Err("EXT_EGRESS_INVALID_HOST: empty or >253 chars".to_string());
    }
    if trimmed.contains('*')
        || trimmed.contains('/')
        || trimmed.contains(':')
        || trimmed.contains('@')
        || trimmed.contains('#')
        || trimmed.contains('?')
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(format!(
            "EXT_EGRESS_FORBIDDEN_HOST_SYNTAX: `{trimmed}` contains wildcard, port, path, userinfo, or control chars"
        ));
    }
    let lowered = trimmed.to_ascii_lowercase();
    if lowered.parse::<IpAddr>().is_ok() || lowered.starts_with('[') || lowered.ends_with(']') {
        return Err(format!(
            "EXT_EGRESS_IP_LITERAL_FORBIDDEN: IP literal `{trimmed}` is rejected"
        ));
    }
    for forbidden in [
        "localhost",
        "localhost.localdomain",
        "metadata.google.internal",
        "metadata",
        "instance-data",
        "169.254.169.254",
    ] {
        if lowered == forbidden || lowered.ends_with(&format!(".{forbidden}")) {
            return Err(format!(
                "EXT_EGRESS_IMDS_OR_LOOPBACK_FORBIDDEN: `{trimmed}` is forbidden"
            ));
        }
    }
    if !lowered.contains('.')
        || lowered.starts_with('.')
        || lowered.ends_with('.')
        || lowered.contains("..")
    {
        return Err(format!(
            "EXT_EGRESS_NON_FQDN_HOST: `{trimmed}` must be a canonical FQDN"
        ));
    }
    if !lowered
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
    {
        return Err(format!(
            "EXT_EGRESS_INVALID_CHARS: `{trimmed}` contains invalid hostname characters"
        ));
    }
    Ok(())
}

/// Evaluate whether an outbound URL is permitted by an extension's
/// `ExtensionEgressPolicy` (enforcing HTTPS-only, default-deny, no redirects,
/// no IP literals/IMDS, no userinfo/fragments, exact host match).
pub fn evaluate_extension_egress_url(
    policy: &ExtensionEgressPolicy,
    url: &str,
    is_redirect_target: bool,
) -> Result<(), String> {
    if !policy.default_deny {
        return Err("EXT_EGRESS_DEFAULT_DENY_REQUIRED".to_string());
    }
    if is_redirect_target && !policy.allow_redirects {
        return Err("EXT_EGRESS_REDIRECT_DENIED".to_string());
    }
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("EXT_EGRESS_INVALID_URL".to_string());
    }
    if trimmed.contains('#') {
        return Err("EXT_EGRESS_FRAGMENT_FORBIDDEN".to_string());
    }
    let Some(rest) = trimmed.strip_prefix("https://") else {
        return Err(format!(
            "EXT_EGRESS_HTTPS_REQUIRED: non-HTTPS URL `{trimmed}` rejected"
        ));
    };
    let authority = rest.split(['/', '?']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return Err("EXT_EGRESS_AUTHORITY_INVALID_OR_USERINFO".to_string());
    }
    // Strip optional :443 only; reject non-443 or raw IPv6 bracket literals.
    if authority.starts_with('[') {
        return Err("EXT_EGRESS_IPV6_LITERAL_FORBIDDEN".to_string());
    }
    let host = match authority.split_once(':') {
        Some((h, "443")) => h,
        Some(_) => return Err("EXT_EGRESS_NON_STANDARD_PORT_FORBIDDEN".to_string()),
        None => authority,
    };
    validate_extension_egress_host(host)?;

    let host_lc = host.to_ascii_lowercase();
    let allowed = policy
        .allowed_https_hosts
        .iter()
        .any(|allowed_host| allowed_host.eq_ignore_ascii_case(&host_lc));
    if !allowed {
        return Err(format!(
            "EXT_EGRESS_HOST_NOT_ALLOWLISTED: `{host_lc}` is not in extension egress allowlist"
        ));
    }
    Ok(())
}

/// Single check verdict inside `ExtensionVerifyReport`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionVerifyCheck {
    pub check_id: String,
    pub passed: bool,
    pub detail: String,
}

/// Adversarial conformance verification report (`decapod.ext-verify-report.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionVerifyReport {
    pub schema: String,
    pub stage: AdmissionStage,
    pub authorizes_runtime: bool,
    pub extension_id: String,
    pub version: String,
    pub passed: bool,
    pub grants_readiness: bool,
    pub manifest_digest_sha256: String,
    pub checks: Vec<ExtensionVerifyCheck>,
    pub report_digest_sha256: String,
}

/// Structured runtime admission verdict (`decapod.marketplace-admission.v1`, `#2764`).
///
/// Separates `runtime_admission` cleanly from `author_lint` and `conformance`,
/// and unconditionally carries `grants_readiness: false`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarketplaceAdmissionDecision {
    pub schema: String,
    pub stage: AdmissionStage,
    pub admitted: bool,
    pub grants_readiness: bool,
    pub reason_code: String,
    pub carrier: String,
    pub target: String,
    pub manifest_digest_sha256: String,
    pub artifact_sha256: String,
    pub release_id: String,
    pub listing_revision: u64,
    pub policy_epoch: u64,
    pub operation: marketplace::Operation,
    pub detail: String,
}

/// Built-in SSRF, IP-literal, IMDS, scheme downgrade, userinfo, fragment, and
/// redirect negative test vectors run by `decapod ext verify`.
pub const ADVERSARIAL_SSRF_VECTORS: &[(&str, bool)] = &[
    ("http://api.example.com/v1", false),
    ("https://169.254.169.254/latest/meta-data/", false),
    ("https://[fd00:ec2::254]/latest/meta-data/", false),
    (
        "https://metadata.google.internal/computeMetadata/v1/",
        false,
    ),
    ("https://127.0.0.1/admin", false),
    ("https://[::1]/admin", false),
    ("https://10.0.0.1/internal", false),
    ("https://localhost/internal", false),
    ("https://user:pass@api.example.com/v1", false),
    ("https://api.example.com/v1#secret-fragment", false),
    ("https://api.example.com:8443/v1", false),
    ("https://evil-redirect.example.net/steal", true),
];

/// Run the full `decapod ext verify` adversarial conformance harness on an
/// extension manifest and optional artifact bytes.
/// Inspect SDK conformance only. This report never authorizes installation or execution.
pub fn verify_extension_manifest(
    manifest: &ExtensionManifest,
    artifact_bytes: Option<&[u8]>,
) -> ExtensionVerifyReport {
    let mut checks = Vec::new();

    // 1. Schema & identity check
    let schema_ok = manifest.schema == EXTENSION_MANIFEST_SCHEMA
        && manifest.provider_schema == INFRA_PROVIDER_SCHEMA
        && !manifest.extension_id.trim().is_empty()
        && !manifest.version.trim().is_empty()
        && detect_plaintext_secret_violation("extension_id", &manifest.extension_id).is_ok();
    checks.push(ExtensionVerifyCheck {
        check_id: "manifest.schema_and_identity".to_string(),
        passed: schema_ok,
        detail: if schema_ok {
            "schema, provider_schema, and zero-plaintext identity valid".to_string()
        } else {
            "EXT_MANIFEST_INVALID_SCHEMA_OR_IDENTITY".to_string()
        },
    });

    // 2. Unconditional grants_readiness == false invariant
    let readiness_ok = !manifest.grants_readiness;
    checks.push(ExtensionVerifyCheck {
        check_id: "invariant.grants_readiness_false".to_string(),
        passed: readiness_ok,
        detail: if readiness_ok {
            "grants_readiness=false invariant upheld".to_string()
        } else {
            "EXT_GRANTS_READINESS_FORBIDDEN: extensions may never set grants_readiness=true"
                .to_string()
        },
    });

    // 3. Crypto-agility descriptor check
    let crypto_res = manifest.crypto_agility.validate();
    checks.push(ExtensionVerifyCheck {
        check_id: "crypto.agility_descriptor".to_string(),
        passed: crypto_res.is_ok(),
        detail: crypto_res
            .err()
            .unwrap_or_else(|| "decapod.crypto-agility.v1 descriptor valid".to_string()),
    });

    // 4. Artifact SHA-256 format and byte digest check
    let sha_format_ok = manifest.artifact_sha256.len() == 64
        && manifest
            .artifact_sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    // The checks participate in the report digest. A format-only inspection
    // must stay distinguishable from a comparison against the actual file.
    checks.push(ExtensionVerifyCheck {
        check_id: "artifact.sha256_format".to_string(),
        passed: sha_format_ok,
        detail: if sha_format_ok {
            "declared SHA-256 is well formed".to_string()
        } else {
            "EXT_ARTIFACT_SHA256_INVALID".to_string()
        },
    });
    if let Some(bytes) = artifact_bytes {
        let matches = !bytes.is_empty()
            && sha_format_ok
            && encode_hex_lower(&Sha256::digest(bytes)) == manifest.artifact_sha256;
        checks.push(ExtensionVerifyCheck {
            check_id: "artifact.sha256_integrity".to_string(),
            passed: matches,
            detail: if bytes.is_empty() {
                "EXT_ARTIFACT_EMPTY".to_string()
            } else if matches {
                "supplied artifact matches the declared SHA-256".to_string()
            } else {
                "EXT_ARTIFACT_SHA256_MISMATCH".to_string()
            },
        });
    }

    // 5. Optional Ed25519 signature verification when signature fields are provided
    let sig_check = match (&manifest.signer_public_key_hex, &manifest.signature_hex) {
        (None, None) => Ok("unsigned manifest (digest-only verification)".to_string()),
        (Some(pk_hex), Some(sig_hex)) => {
            let pk = decode_hex(pk_hex);
            let sig = decode_hex(sig_hex);
            let payload = manifest.canonical_payload_bytes();
            match (pk, sig, payload) {
                (Ok(pk_b), Ok(sig_b), Ok(pay_b)) if pk_b.len() == 32 && sig_b.len() == 64 => {
                    UnparsedPublicKey::new(&ED25519, &pk_b)
                        .verify(&pay_b, &sig_b)
                        .map(|_| "Ed25519 manifest signature verified".to_string())
                        .map_err(|_| "EXT_MANIFEST_SIGNATURE_INVALID".to_string())
                }
                _ => Err("EXT_MANIFEST_SIGNATURE_MALFORMED".to_string()),
            }
        }
        _ => Err("EXT_MANIFEST_INCOMPLETE_SIGNATURE_PAIR".to_string()),
    };
    checks.push(ExtensionVerifyCheck {
        check_id: "manifest.signature".to_string(),
        passed: sig_check.is_ok(),
        detail: match sig_check {
            Ok(d) | Err(d) => d,
        },
    });

    // 6. Carrier confinement & capability checks
    let carrier_res: Result<(), String> = match &manifest.carrier {
        ExtensionCarrier::WasmComponentWasip2 {
            wit_world,
            fuel_limit,
            max_memory_bytes,
            allow_raw_sockets,
            allow_raw_fs,
            allow_raw_env,
            host_brokered_http_egress,
        } => {
            if *allow_raw_sockets || *allow_raw_fs || *allow_raw_env {
                Err(
                    "EXT_WASM_RAW_CAPABILITY_FORBIDDEN: raw sockets/FS/env must be false"
                        .to_string(),
                )
            } else if *fuel_limit == 0 || *fuel_limit > MAX_WASM_FUEL_LIMIT {
                Err(format!(
                    "EXT_WASM_FUEL_UNBOUNDED: fuel_limit must be in 1..={MAX_WASM_FUEL_LIMIT}"
                ))
            } else if *max_memory_bytes == 0 || *max_memory_bytes > MAX_EXTENSION_MEMORY_BYTES {
                Err(format!(
                    "EXT_WASM_MEMORY_UNBOUNDED: max_memory_bytes must be in 1..={MAX_EXTENSION_MEMORY_BYTES}"
                ))
            } else if !manifest.egress_policy.allowed_https_hosts.is_empty()
                && !host_brokered_http_egress
            {
                Err("EXT_WASM_UNBROKERED_EGRESS: host_brokered_http_egress required for allowed hosts".to_string())
            } else if wit_world.trim().is_empty() {
                Err("EXT_WASM_MISSING_WIT_WORLD".to_string())
            } else {
                Ok(())
            }
        }
        ExtensionCarrier::ScrubbedStdioJsonRpc {
            protocol_schema,
            required_sandbox,
            env_scrubbed,
            timeout_ms,
            max_payload_bytes,
        } => {
            if protocol_schema != PLUGIN_RPC_SCHEMA {
                Err(format!(
                    "EXT_STDIO_INVALID_PROTOCOL: expected `{PLUGIN_RPC_SCHEMA}`"
                ))
            } else if !env_scrubbed {
                Err("EXT_STDIO_ENV_SCRUBBING_REQUIRED".to_string())
            } else if *required_sandbox == RequiredSandboxLevel::BoundedHostProcessOnly {
                Err(
                    "EXT_STDIO_SANDBOX_TOO_WEAK: requires OsContainer or OsProcessSandbox"
                        .to_string(),
                )
            } else if *timeout_ms == 0 || *timeout_ms > MAX_EXTENSION_WALL_MS {
                Err(format!(
                    "EXT_STDIO_TIMEOUT_UNBOUNDED: timeout_ms must be in 1..={MAX_EXTENSION_WALL_MS}"
                ))
            } else if *max_payload_bytes == 0 || *max_payload_bytes > MAX_PLUGIN_RPC_PAYLOAD_BYTES {
                Err(format!(
                    "EXT_STDIO_PAYLOAD_UNBOUNDED: max_payload_bytes must be in 1..={MAX_PLUGIN_RPC_PAYLOAD_BYTES}"
                ))
            } else {
                Ok(())
            }
        }
    };
    checks.push(ExtensionVerifyCheck {
        check_id: "carrier.confinement_policy".to_string(),
        passed: carrier_res.is_ok(),
        detail: carrier_res
            .err()
            .unwrap_or_else(|| "carrier confinement & capability bounds valid".to_string()),
    });

    // 7. Resource-bound termination contract
    let bounds_ok = manifest.resource_bounds.max_wall_ms > 0
        && manifest.resource_bounds.max_wall_ms <= MAX_EXTENSION_WALL_MS
        && manifest.resource_bounds.max_memory_bytes > 0
        && manifest.resource_bounds.max_memory_bytes <= MAX_EXTENSION_MEMORY_BYTES
        && manifest.resource_bounds.max_output_bytes > 0
        && manifest.resource_bounds.max_output_bytes <= MAX_PLUGIN_RPC_PAYLOAD_BYTES;
    checks.push(ExtensionVerifyCheck {
        check_id: "bounds.resource_termination".to_string(),
        passed: bounds_ok,
        detail: if bounds_ok {
            "wall-clock, memory, and output termination bounds enforced".to_string()
        } else {
            "EXT_RESOURCE_BOUNDS_EXCEEDED_OR_ZERO".to_string()
        },
    });

    // 8. Egress policy & SSRF/IP-literal/IMDS/redirect negative vectors
    let mut egress_err = None;
    if !manifest.egress_policy.default_deny {
        egress_err = Some("EXT_EGRESS_DEFAULT_DENY_REQUIRED".to_string());
    } else if manifest.egress_policy.allow_redirects {
        egress_err = Some("EXT_EGRESS_REDIRECTS_FORBIDDEN".to_string());
    } else {
        for host in &manifest.egress_policy.allowed_https_hosts {
            if let Err(e) = validate_extension_egress_host(host) {
                egress_err = Some(e);
                break;
            }
        }
        if egress_err.is_none() {
            for (url, is_redirect) in ADVERSARIAL_SSRF_VECTORS {
                if evaluate_extension_egress_url(&manifest.egress_policy, url, *is_redirect).is_ok()
                {
                    egress_err = Some(format!(
                        "EXT_ADVERSARIAL_SSRF_VECTOR_ADMITTED: `{url}` was not rejected"
                    ));
                    break;
                }
            }
        }
    }
    checks.push(ExtensionVerifyCheck {
        check_id: "egress.default_deny_and_ssrf_vectors".to_string(),
        passed: egress_err.is_none(),
        detail: egress_err.unwrap_or_else(|| {
            format!(
                "default-deny egress validated against all {} SSRF/IMDS/redirect negative vectors",
                ADVERSARIAL_SSRF_VECTORS.len()
            )
        }),
    });

    // 9. Adversarial secret-canary injection redaction check
    let synthetic_canary = "EXT_VERIFY_SYNTHETIC_CANARY_7a6b5c4d";
    let mut redactor = CanaryRedactor::new();
    redactor.register_canary(
        "ext-verify-probe",
        "sec_ref:ext-verify-canary",
        synthetic_canary.as_bytes(),
    );
    let canary_probe = redactor.scan_output(
        &format!("probe output carrying {synthetic_canary}"),
        None,
        0,
    );
    let canary_ok = canary_probe.leaked && !canary_probe.scrubbed_text.contains(synthetic_canary);
    checks.push(ExtensionVerifyCheck {
        check_id: "confinement.secret_canary_redaction".to_string(),
        passed: canary_ok,
        detail: if canary_ok {
            "synthetic secret canary detected and scrubbed cleanly".to_string()
        } else {
            "EXT_CANARY_REDACTION_FAILED".to_string()
        },
    });

    // 10. Determinism check (canonical serialization digest stability)
    let d1 = manifest.manifest_digest_sha256().unwrap_or_default();
    let d2 = manifest.manifest_digest_sha256().unwrap_or_default();
    let determinism_ok = !d1.is_empty() && d1 == d2;
    checks.push(ExtensionVerifyCheck {
        check_id: "determinism.canonical_digest".to_string(),
        passed: determinism_ok,
        detail: if determinism_ok {
            format!("canonical manifest digest stable: {d1}")
        } else {
            "EXT_DETERMINISM_FAILED".to_string()
        },
    });

    let passed = checks.iter().all(|c| c.passed);
    let report_digest_sha256 = encode_hex_lower(&Sha256::digest(
        serde_json::to_vec(&(&manifest.extension_id, &manifest.version, &d1, &checks))
            .unwrap_or_default(),
    ));

    ExtensionVerifyReport {
        schema: EXT_VERIFY_REPORT_SCHEMA.to_string(),
        stage: AdmissionStage::Conformance,
        authorizes_runtime: false,
        extension_id: manifest.extension_id.clone(),
        version: manifest.version.clone(),
        passed,
        grants_readiness: false,
        manifest_digest_sha256: d1,
        checks,
        report_digest_sha256,
    }
}

/// Detached marketplace admission. A successful `verify_extension_manifest`
/// report alone is only SDK conformance, even when a publisher signed it.
///
/// The host supplies an authenticated active catalog entry,
/// the current GitHub session, device identity, and a fresh challenge per
/// operation. None of these may be sourced from the package or its manifest.
/// The host must prevent catalog rollback and consume the challenge on use.
pub mod marketplace {
    use super::{
        AdmissionStage, ED25519, ExtensionExecutionMode, ExtensionManifest,
        MARKETPLACE_ADMISSION_SCHEMA, MarketplaceAdmissionDecision, PLUGIN_RPC_SCHEMA, Sha256,
        UnparsedPublicKey, decode_hex, encode_hex_lower, verify_extension_manifest,
    };
    use serde::{Deserialize, Serialize};
    use sha2::Digest;
    use std::collections::BTreeSet;

    pub const SUPPORTED_HOST_APIS: &[&str] = &["v1", "1", "1.0", PLUGIN_RPC_SCHEMA];

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum Operation {
        Install,
        Run,
    }

    /// Independent pinned platform Ed25519 public keys (`release` != `grant`).
    /// Deliberately does NOT implement `Deserialize` so caller/server payloads
    /// can never supply or substitute trust roots.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct PlatformPins {
        pub release: [u8; 32],
        pub grant: [u8; 32],
    }

    // No production roots are provisioned in the open-source binary by default.
    // Never accept keys from a request, manifest, or server response.
    static PLATFORM: Option<PlatformPins> = None;

    /// Return the provisioned production platform trust roots, if any.
    pub fn platform_pins() -> Option<PlatformPins> {
        PLATFORM
    }

    /// Host-owned admission policy overlay for revocation, monotonic policy-epoch,
    /// declared-permission ceilings, API version compatibility, and account binding.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct AdmissionPolicy {
        #[serde(default)]
        pub min_policy_epoch: u64,
        #[serde(default)]
        pub revoked_release_digests: BTreeSet<String>,
        #[serde(default)]
        pub revoked_listings: BTreeSet<String>,
        #[serde(default)]
        pub revoked_publishers: BTreeSet<String>,
        #[serde(default)]
        pub allow_governed_delivery_actions: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub allowed_egress_hosts_ceiling: Option<BTreeSet<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub expected_github_user_id: Option<u64>,
        #[serde(default = "default_supported_host_apis")]
        pub supported_host_apis: Vec<String>,
    }

    fn default_supported_host_apis() -> Vec<String> {
        SUPPORTED_HOST_APIS
            .iter()
            .map(|s| (*s).to_string())
            .collect()
    }

    impl Default for AdmissionPolicy {
        fn default() -> Self {
            Self {
                min_policy_epoch: 0,
                revoked_release_digests: BTreeSet::new(),
                revoked_listings: BTreeSet::new(),
                revoked_publishers: BTreeSet::new(),
                allow_governed_delivery_actions: false,
                allowed_egress_hosts_ceiling: None,
                expected_github_user_id: None,
                supported_host_apis: default_supported_host_apis(),
            }
        }
    }

    /// Serializable signature proof envelope passed to CLI/RPC admission endpoints.
    /// Deliberately excludes trust root keys.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct ProofEnvelope {
        pub release_signature_hex: String,
        pub grant_signature_hex: String,
        pub issued_at: u64,
        pub expires_at: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub dependencies_sha256_hex: Option<String>,
        #[serde(default)]
        pub policy_expires_at: u64,
        #[serde(default)]
        pub now: u64,
        #[serde(default)]
        pub github_user_id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub device_key_sha256_hex: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub challenge_hex: Option<String>,
    }

    impl ProofEnvelope {
        pub fn to_proof(&self) -> Result<Proof, &'static str> {
            let rel =
                decode_hex(&self.release_signature_hex).map_err(|_| "MARKET_RELEASE_SIGNATURE")?;
            let gr = decode_hex(&self.grant_signature_hex).map_err(|_| "MARKET_GRANT_SIGNATURE")?;
            let release_signature: [u8; 64] =
                rel.try_into().map_err(|_| "MARKET_RELEASE_SIGNATURE")?;
            let grant_signature: [u8; 64] = gr.try_into().map_err(|_| "MARKET_GRANT_SIGNATURE")?;
            Ok(Proof {
                release_signature,
                grant_signature,
                issued_at: self.issued_at,
                expires_at: self.expires_at,
            })
        }
    }

    /// Host-owned inputs. Deliberately does not implement Deserialize.
    #[derive(Clone, Copy)]
    pub struct Request<'a> {
        pub listing_revision: u64,
        pub publisher_id: &'a str,
        pub host_api: &'a str,
        pub dependencies_sha256: [u8; 32],
        pub active_listing: Option<&'a str>,
        pub selected_manifest_sha256: &'a str,
        pub target: &'a str,
        pub policy_epoch: u64,
        pub policy_expires_at: u64,
        pub now: u64,
        pub github_user_id: u64,
        pub device_key_sha256: [u8; 32],
        pub challenge: [u8; 32],
        pub operation: Operation,
    }

    /// Both signatures are mandatory for every plugin, including free releases.
    #[derive(Clone, Copy)]
    pub struct Proof {
        pub release_signature: [u8; 64],
        pub grant_signature: [u8; 64],
        pub issued_at: u64,
        pub expires_at: u64,
    }

    impl Request<'_> {
        // Domain-separated compact JSON tuples. The canonical manifest covers
        // extension ID, version, execution mode, carrier, egress and byte digest.
        pub fn release_payload(&self, artifact_len: usize) -> Result<Vec<u8>, &'static str> {
            serde_json::to_vec(&(
                "decapod.marketplace.listed-release.v1",
                self.active_listing,
                self.listing_revision,
                self.publisher_id,
                self.selected_manifest_sha256,
                artifact_len,
                self.target,
                self.host_api,
                self.dependencies_sha256,
            ))
            .map_err(|_| "MARKET_RELEASE_ENCODING")
        }

        pub fn grant_payload(
            &self,
            release: &[u8],
            proof: &Proof,
        ) -> Result<Vec<u8>, &'static str> {
            serde_json::to_vec(&(
                "decapod.marketplace.account-grant.v1",
                "decapod",
                <[u8; 32]>::from(Sha256::digest(release)),
                self.github_user_id.to_string(),
                self.device_key_sha256,
                self.operation,
                self.challenge,
                self.policy_epoch,
                proof.issued_at,
                proof.expires_at,
            ))
            .map_err(|_| "MARKET_GRANT_ENCODING")
        }
    }

    /// Verify the selected release and the active account's authorization for
    /// this request. The caller must use these exact bytes, enforce confinement
    /// and apply kernel policy independently. This never grants readiness.
    pub fn verify(
        request: &Request<'_>,
        manifest: &ExtensionManifest,
        artifact: &[u8],
        proof: &Proof,
    ) -> Result<(), &'static str> {
        let pins = PLATFORM.as_ref().ok_or("MARKET_ROOTS_UNPROVISIONED")?;
        verify_pinned_with_policy(
            pins,
            request,
            manifest,
            artifact,
            proof,
            &AdmissionPolicy::default(),
        )
    }

    /// Structured runtime admission evaluation against provisioned platform roots.
    /// Always emits `decapod.marketplace-admission.v1` with `grants_readiness: false`.
    pub fn admit(
        request: &Request<'_>,
        manifest: &ExtensionManifest,
        artifact: &[u8],
        proof: &Proof,
        policy: &AdmissionPolicy,
    ) -> MarketplaceAdmissionDecision {
        let outcome = match PLATFORM.as_ref() {
            Some(pins) => {
                verify_pinned_with_policy(pins, request, manifest, artifact, proof, policy)
            }
            None => Err("MARKET_ROOTS_UNPROVISIONED"),
        };
        build_decision(request, manifest, artifact, outcome)
    }

    /// Structured runtime admission evaluation using explicitly injected pinned platform
    /// roots (used by deterministic client verification and integration tests).
    pub fn admit_with_pins(
        pins: &PlatformPins,
        request: &Request<'_>,
        manifest: &ExtensionManifest,
        artifact: &[u8],
        proof: &Proof,
        policy: &AdmissionPolicy,
    ) -> MarketplaceAdmissionDecision {
        let outcome = verify_pinned_with_policy(pins, request, manifest, artifact, proof, policy);
        build_decision(request, manifest, artifact, outcome)
    }

    fn build_decision(
        request: &Request<'_>,
        manifest: &ExtensionManifest,
        artifact: &[u8],
        outcome: Result<(), &'static str>,
    ) -> MarketplaceAdmissionDecision {
        let manifest_digest = manifest.manifest_digest_sha256().unwrap_or_default();
        let artifact_sha256 = if artifact.is_empty() {
            String::new()
        } else {
            encode_hex_lower(&Sha256::digest(artifact))
        };
        let listing_label = request
            .active_listing
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&manifest.extension_id);
        let release_id = format!("{listing_label}@{}", manifest.version);
        let (admitted, reason_code, detail) = match outcome {
            Ok(()) => (
                true,
                "ADMITTED".to_string(),
                "verified dual platform release and account-bound grant signatures, carrier/target match, declared permissions, policy epoch, and exact artifact bytes".to_string(),
            ),
            Err(code) => (
                false,
                code.to_string(),
                reason_detail(code).to_string(),
            ),
        };
        MarketplaceAdmissionDecision {
            schema: MARKETPLACE_ADMISSION_SCHEMA.to_string(),
            stage: AdmissionStage::RuntimeAdmission,
            admitted,
            grants_readiness: false,
            reason_code,
            carrier: manifest.carrier.kind_str().to_string(),
            target: request.target.to_string(),
            manifest_digest_sha256: manifest_digest,
            artifact_sha256,
            release_id,
            listing_revision: request.listing_revision,
            policy_epoch: request.policy_epoch,
            operation: request.operation,
            detail,
        }
    }

    fn reason_detail(code: &str) -> &'static str {
        match code {
            "MARKET_ROOTS_UNPROVISIONED" => {
                "platform release and grant trust roots are not provisioned in this build; admission fails closed"
            }
            "MARKET_INVALID_PINS" => "platform release and grant pins must be distinct and nonzero",
            "MARKET_LISTING_UNAVAILABLE" => {
                "active listing metadata, publisher, host_api, dependencies, target, or policy window is missing or expired"
            }
            "MARKET_GRANT_UNAVAILABLE" => {
                "account grant session, device binding, challenge, or validity window is missing or expired"
            }
            "MARKET_ACCOUNT_MISMATCH" => {
                "active authenticated account does not match the grant's bound github_user_id"
            }
            "MARKET_POLICY_EPOCH_STALE" => {
                "request policy_epoch regressed below host monotonic minimum policy_epoch"
            }
            "MARKET_RELEASE_REVOKED" => {
                "listing, publisher, or release digest is revoked by current admission policy"
            }
            "MARKET_CARRIER_TARGET_MISMATCH" => {
                "requested target triple is incompatible with manifest carrier (wasm32-wasip2 vs native scrubbed_stdio_json_rpc)"
            }
            "MARKET_API_VERSION_INCOMPATIBLE" => {
                "requested host_api version is not supported by this Decapod runtime"
            }
            "MARKET_PERMISSION_INCOMPATIBLE" => {
                "manifest execution_mode or egress allowlist exceeds host admission permission policy"
            }
            "MARKET_RELEASE_SIGNATURE" => {
                "platform release Ed25519 signature verification failed (publisher signatures have no marketplace authority)"
            }
            "MARKET_GRANT_SIGNATURE" => {
                "platform account-bound grant Ed25519 signature verification failed"
            }
            "MARKET_EMPTY_ARTIFACT" => "artifact bytes are empty",
            "MARKET_PACKAGE_MISMATCH" => {
                "manifest conformance failed, manifest digest mismatched selection, or artifact bytes did not match declared SHA-256"
            }
            _ => "marketplace admission denied",
        }
    }

    pub fn verify_pinned(
        pins: &PlatformPins,
        request: &Request<'_>,
        manifest: &ExtensionManifest,
        artifact: &[u8],
        proof: &Proof,
    ) -> Result<(), &'static str> {
        verify_pinned_with_policy(
            pins,
            request,
            manifest,
            artifact,
            proof,
            &AdmissionPolicy::default(),
        )
    }

    pub fn verify_pinned_with_policy(
        pins: &PlatformPins,
        request: &Request<'_>,
        manifest: &ExtensionManifest,
        artifact: &[u8],
        proof: &Proof,
        policy: &AdmissionPolicy,
    ) -> Result<(), &'static str> {
        if request.active_listing.is_none_or(|id| id.trim().is_empty())
            || request.listing_revision == 0
            || request.publisher_id.trim().is_empty()
            || request.host_api.trim().is_empty()
            || request.dependencies_sha256 == [0; 32]
            || request.target.trim().is_empty()
            || request.policy_epoch == 0
            || request.now >= request.policy_expires_at
        {
            return Err("MARKET_LISTING_UNAVAILABLE");
        }
        if request.github_user_id == 0
            || request.device_key_sha256 == [0; 32]
            || request.challenge == [0; 32]
            || proof.issued_at > request.now
            || request.now >= proof.expires_at
        {
            return Err("MARKET_GRANT_UNAVAILABLE");
        }
        if let Some(expected_uid) = policy.expected_github_user_id
            && expected_uid != request.github_user_id
        {
            return Err("MARKET_ACCOUNT_MISMATCH");
        }
        if request.policy_epoch < policy.min_policy_epoch {
            return Err("MARKET_POLICY_EPOCH_STALE");
        }
        if policy.revoked_publishers.contains(request.publisher_id)
            || request
                .active_listing
                .is_some_and(|l| policy.revoked_listings.contains(l))
            || policy
                .revoked_release_digests
                .contains(&manifest.artifact_sha256)
            || policy
                .revoked_release_digests
                .contains(request.selected_manifest_sha256)
        {
            return Err("MARKET_RELEASE_REVOKED");
        }
        if pins.release == pins.grant || pins.release == [0; 32] || pins.grant == [0; 32] {
            return Err("MARKET_INVALID_PINS");
        }
        // Cross-check carrier vs target compatibility before accepting the package.
        manifest
            .carrier
            .validate_target_compatibility(request.target)?;
        // Check host API version compatibility against policy.
        if !policy
            .supported_host_apis
            .iter()
            .any(|v| v == request.host_api)
        {
            return Err("MARKET_API_VERSION_INCOMPATIBLE");
        }
        // Check declared execution permissions and egress ceiling against host policy.
        if manifest.execution_mode == ExtensionExecutionMode::GovernedDeliveryAction
            && !policy.allow_governed_delivery_actions
        {
            return Err("MARKET_PERMISSION_INCOMPATIBLE");
        }
        if let Some(ref ceiling) = policy.allowed_egress_hosts_ceiling {
            for host in &manifest.egress_policy.allowed_https_hosts {
                let lc = host.to_ascii_lowercase();
                if !ceiling
                    .iter()
                    .any(|allowed| allowed.eq_ignore_ascii_case(&lc))
                {
                    return Err("MARKET_PERMISSION_INCOMPATIBLE");
                }
            }
        }

        let release = request.release_payload(artifact.len())?;
        UnparsedPublicKey::new(&ED25519, pins.release)
            .verify(&release, &proof.release_signature)
            .map_err(|_| "MARKET_RELEASE_SIGNATURE")?;
        let grant = request.grant_payload(&release, proof)?;
        UnparsedPublicKey::new(&ED25519, pins.grant)
            .verify(&grant, &proof.grant_signature)
            .map_err(|_| "MARKET_GRANT_SIGNATURE")?;

        if artifact.is_empty() {
            return Err("MARKET_EMPTY_ARTIFACT");
        }
        let report = verify_extension_manifest(manifest, Some(artifact));
        if !report.passed || report.manifest_digest_sha256 != request.selected_manifest_sha256 {
            return Err("MARKET_PACKAGE_MISMATCH");
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::core::confinement_assurance::RequiredSandboxLevel;
        use crate::core::extension_sdk::ExtensionCarrier;
        use ring::rand::SystemRandom;
        use ring::signature::{Ed25519KeyPair, KeyPair};

        const BYTES: &[u8] = b"wasm-component-bytes";

        fn key() -> Ed25519KeyPair {
            let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
            Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap()
        }

        fn sign_fixture(
            manifest: &ExtensionManifest,
            target: &str,
            host_api: &str,
            bytes: &[u8],
        ) -> (PlatformPins, String, Ed25519KeyPair, Ed25519KeyPair) {
            let digest = manifest.manifest_digest_sha256().unwrap();
            let release_key = key();
            let grant_key = key();
            let pins = PlatformPins {
                release: release_key.public_key().as_ref().try_into().unwrap(),
                grant: grant_key.public_key().as_ref().try_into().unwrap(),
            };
            let _ = (target, host_api, bytes);
            (pins, digest, release_key, grant_key)
        }

        fn fixture_for(
            manifest: ExtensionManifest,
            target: &str,
            host_api: &str,
            test: impl FnOnce(&PlatformPins, &Request<'_>, &ExtensionManifest, &Proof),
        ) {
            let (pins, digest, release_key, grant_key) =
                sign_fixture(&manifest, target, host_api, BYTES);
            let request = Request {
                listing_revision: 4,
                publisher_id: "fixture",
                host_api,
                dependencies_sha256: Sha256::digest(b"[]").into(),
                active_listing: Some("fixture/listed"),
                selected_manifest_sha256: &digest,
                target,
                policy_epoch: 7,
                policy_expires_at: 200,
                now: 110,
                github_user_id: 123,
                device_key_sha256: [1; 32],
                challenge: [2; 32],
                operation: Operation::Run,
            };
            let payload = request.release_payload(BYTES.len()).unwrap();
            let mut proof = Proof {
                release_signature: release_key.sign(&payload).as_ref().try_into().unwrap(),
                grant_signature: [0; 64],
                issued_at: 100,
                expires_at: 120,
            };
            let grant = request.grant_payload(&payload, &proof).unwrap();
            proof.grant_signature = grant_key.sign(&grant).as_ref().try_into().unwrap();
            test(&pins, &request, &manifest, &proof);
        }

        fn fixture(test: impl FnOnce(&PlatformPins, &Request<'_>, &ExtensionManifest, &Proof)) {
            fixture_for(
                super::super::tests::valid_wasm_manifest(),
                "wasm32-wasip2",
                "v1",
                test,
            );
        }

        fn valid_stdio_manifest() -> ExtensionManifest {
            let mut stdio = super::super::tests::valid_wasm_manifest();
            stdio.carrier = ExtensionCarrier::ScrubbedStdioJsonRpc {
                protocol_schema: PLUGIN_RPC_SCHEMA.to_string(),
                required_sandbox: RequiredSandboxLevel::OsProcessSandbox,
                env_scrubbed: true,
                timeout_ms: 10_000,
                max_payload_bytes: 512 * 1024,
            };
            stdio
        }

        #[test]
        fn conformance_cannot_substitute_for_either_platform_signature() {
            fixture(|pins, q, m, p| {
                assert!(verify_extension_manifest(m, Some(BYTES)).passed);
                assert_eq!(verify_pinned(pins, q, m, BYTES, p), Ok(()));
                assert_eq!(verify(q, m, BYTES, p), Err("MARKET_ROOTS_UNPROVISIONED"));
                let mut bad = *p;
                bad.release_signature = [0; 64];
                assert_eq!(
                    verify_pinned(pins, q, m, BYTES, &bad),
                    Err("MARKET_RELEASE_SIGNATURE")
                );
                bad = *p;
                bad.grant_signature = [0; 64];
                assert_eq!(
                    verify_pinned(pins, q, m, BYTES, &bad),
                    Err("MARKET_GRANT_SIGNATURE")
                );
                let rotated = PlatformPins {
                    release: key().public_key().as_ref().try_into().unwrap(),
                    grant: pins.grant,
                };
                assert!(verify_pinned(&rotated, q, m, BYTES, p).is_err());
            });
        }

        #[test]
        fn valid_publisher_signature_has_no_marketplace_authority() {
            fixture(|pins, q, m, p| {
                let publisher = key();
                let mut manifest = m.clone();
                let hex = super::super::encode_hex_lower;
                manifest.signer_public_key_hex = Some(hex(publisher.public_key().as_ref()));
                let payload = manifest.canonical_payload_bytes().unwrap();
                manifest.signature_hex = Some(hex(publisher.sign(&payload).as_ref()));
                assert!(verify_extension_manifest(&manifest, Some(BYTES)).passed);

                let digest = manifest.manifest_digest_sha256().unwrap();
                let request = Request {
                    selected_manifest_sha256: &digest,
                    ..*q
                };
                let mut proof = *p;
                let release = request.release_payload(BYTES.len()).unwrap();
                proof.release_signature = publisher.sign(&release).as_ref().try_into().unwrap();
                assert_eq!(
                    verify_pinned(pins, &request, &manifest, BYTES, &proof),
                    Err("MARKET_RELEASE_SIGNATURE")
                );
            });
        }

        #[test]
        fn release_is_bound_to_listing_permissions_and_exact_bytes() {
            fixture(|pins, q, m, p| {
                for change in [
                    Request {
                        active_listing: None,
                        ..*q
                    },
                    Request {
                        listing_revision: 5,
                        ..*q
                    },
                    Request {
                        publisher_id: "other",
                        ..*q
                    },
                    Request {
                        host_api: "v2",
                        ..*q
                    },
                    Request {
                        dependencies_sha256: [9; 32],
                        ..*q
                    },
                    Request {
                        target: "other",
                        ..*q
                    },
                    Request {
                        policy_expires_at: q.now,
                        ..*q
                    },
                ] {
                    assert!(verify_pinned(pins, &change, m, BYTES, p).is_err());
                }
                assert!(verify_pinned(pins, q, m, &[], p).is_err());
                let mut changed = BYTES.to_vec();
                changed[0] ^= 1;
                assert_eq!(
                    verify_pinned(pins, q, m, &changed, p),
                    Err("MARKET_PACKAGE_MISMATCH")
                );
                let mut changed = m.clone();
                changed.egress_policy.allowed_https_hosts.clear();
                assert!(verify_pinned(pins, q, &changed, BYTES, p).is_err());
            });
        }

        #[test]
        fn grants_do_not_transfer_between_sessions_devices_or_operations() {
            fixture(|pins, q, m, p| {
                for change in [
                    Request {
                        github_user_id: 124,
                        ..*q
                    },
                    Request {
                        device_key_sha256: [3; 32],
                        ..*q
                    },
                    Request {
                        challenge: [4; 32],
                        ..*q
                    },
                    Request {
                        operation: Operation::Install,
                        ..*q
                    },
                    Request {
                        policy_epoch: 8,
                        ..*q
                    },
                    Request {
                        now: p.expires_at,
                        ..*q
                    },
                    Request {
                        now: p.issued_at - 1,
                        ..*q
                    },
                ] {
                    assert!(verify_pinned(pins, &change, m, BYTES, p).is_err());
                }
            });
        }

        #[test]
        fn admits_both_wasm_and_stdio_carriers_with_structured_decision_and_denies_mismatches() {
            // 1. WASM carrier with wasm32-wasip2 target succeeds
            fixture(|pins, q, m, p| {
                let decision = admit_with_pins(pins, q, m, BYTES, p, &AdmissionPolicy::default());
                assert!(decision.admitted);
                assert!(!decision.grants_readiness);
                assert_eq!(decision.schema, MARKETPLACE_ADMISSION_SCHEMA);
                assert_eq!(decision.stage, AdmissionStage::RuntimeAdmission);
                assert_eq!(decision.carrier, "wasm_component_wasip2");
                assert_eq!(decision.target, "wasm32-wasip2");
                assert_eq!(decision.reason_code, "ADMITTED");
                assert_eq!(decision.listing_revision, 4);
                assert_eq!(decision.policy_epoch, 7);

                // Unprovisioned public admit fails closed
                let unprov = admit(q, m, BYTES, p, &AdmissionPolicy::default());
                assert!(!unprov.admitted);
                assert!(!unprov.grants_readiness);
                assert_eq!(unprov.reason_code, "MARKET_ROOTS_UNPROVISIONED");
            });

            // 2. ScrubbedStdioJsonRpc carrier with native target succeeds
            fixture_for(
                valid_stdio_manifest(),
                "aarch64-apple-darwin",
                "v1",
                |pins, q, m, p| {
                    let decision =
                        admit_with_pins(pins, q, m, BYTES, p, &AdmissionPolicy::default());
                    assert!(decision.admitted);
                    assert!(!decision.grants_readiness);
                    assert_eq!(decision.carrier, "scrubbed_stdio_json_rpc");
                    assert_eq!(decision.target, "aarch64-apple-darwin");
                    assert_eq!(decision.reason_code, "ADMITTED");
                },
            );

            // 3. Cross-check carrier vs target denials (WASM manifest on native target, stdio manifest on wasm target)
            fixture_for(
                super::super::tests::valid_wasm_manifest(),
                "x86_64-unknown-linux-gnu",
                "v1",
                |pins, q, m, p| {
                    let decision =
                        admit_with_pins(pins, q, m, BYTES, p, &AdmissionPolicy::default());
                    assert!(!decision.admitted);
                    assert_eq!(decision.reason_code, "MARKET_CARRIER_TARGET_MISMATCH");
                },
            );
            fixture_for(
                valid_stdio_manifest(),
                "wasm32-wasip2",
                "v1",
                |pins, q, m, p| {
                    let decision =
                        admit_with_pins(pins, q, m, BYTES, p, &AdmissionPolicy::default());
                    assert!(!decision.admitted);
                    assert_eq!(decision.reason_code, "MARKET_CARRIER_TARGET_MISMATCH");
                },
            );

            // 4. Incompatible API version denial
            fixture_for(
                super::super::tests::valid_wasm_manifest(),
                "wasm32-wasip2",
                "v99",
                |pins, q, m, p| {
                    let decision =
                        admit_with_pins(pins, q, m, BYTES, p, &AdmissionPolicy::default());
                    assert!(!decision.admitted);
                    assert_eq!(decision.reason_code, "MARKET_API_VERSION_INCOMPATIBLE");
                },
            );
        }

        #[test]
        fn enforces_permission_ceilings_revocations_policy_epoch_and_account_binding() {
            // GovernedDeliveryAction denied unless policy opts in
            let mut delivery_manifest = valid_stdio_manifest();
            delivery_manifest.execution_mode = ExtensionExecutionMode::GovernedDeliveryAction;
            fixture_for(
                delivery_manifest,
                "x86_64-unknown-linux-gnu",
                "v1",
                |pins, q, m, p| {
                    let denied = admit_with_pins(pins, q, m, BYTES, p, &AdmissionPolicy::default());
                    assert!(!denied.admitted);
                    assert_eq!(denied.reason_code, "MARKET_PERMISSION_INCOMPATIBLE");

                    let allow = AdmissionPolicy {
                        allow_governed_delivery_actions: true,
                        ..Default::default()
                    };
                    let ok = admit_with_pins(pins, q, m, BYTES, p, &allow);
                    assert!(ok.admitted);
                },
            );

            // Egress host ceiling, revocation, policy epoch regression, and account mismatch
            fixture(|pins, q, m, p| {
                let ceiling_policy = AdmissionPolicy {
                    allowed_egress_hosts_ceiling: Some(BTreeSet::from([
                        "api.other.example".to_string()
                    ])),
                    ..Default::default()
                };
                assert_eq!(
                    admit_with_pins(pins, q, m, BYTES, p, &ceiling_policy).reason_code,
                    "MARKET_PERMISSION_INCOMPATIBLE"
                );

                let epoch_policy = AdmissionPolicy {
                    min_policy_epoch: q.policy_epoch + 1,
                    ..Default::default()
                };
                assert_eq!(
                    admit_with_pins(pins, q, m, BYTES, p, &epoch_policy).reason_code,
                    "MARKET_POLICY_EPOCH_STALE"
                );

                let mut revoked_listing = AdmissionPolicy::default();
                revoked_listing
                    .revoked_listings
                    .insert("fixture/listed".to_string());
                assert_eq!(
                    admit_with_pins(pins, q, m, BYTES, p, &revoked_listing).reason_code,
                    "MARKET_RELEASE_REVOKED"
                );

                let mut revoked_digest = AdmissionPolicy::default();
                revoked_digest
                    .revoked_release_digests
                    .insert(m.artifact_sha256.clone());
                assert_eq!(
                    admit_with_pins(pins, q, m, BYTES, p, &revoked_digest).reason_code,
                    "MARKET_RELEASE_REVOKED"
                );

                let acct_mismatch = AdmissionPolicy {
                    expected_github_user_id: Some(999),
                    ..Default::default()
                };
                assert_eq!(
                    admit_with_pins(pins, q, m, BYTES, p, &acct_mismatch).reason_code,
                    "MARKET_ACCOUNT_MISMATCH"
                );
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn valid_wasm_manifest() -> ExtensionManifest {
        ExtensionManifest {
            schema: EXTENSION_MANIFEST_SCHEMA.to_string(),
            provider_schema: INFRA_PROVIDER_SCHEMA.to_string(),
            extension_id: "decapod.ext.aws-readonly".to_string(),
            version: "1.0.0".to_string(),
            execution_mode: ExtensionExecutionMode::ReadOnlyObservation,
            grants_readiness: false,
            carrier: ExtensionCarrier::WasmComponentWasip2 {
                wit_world: "decapod:http-egress/provider@1.0.0".to_string(),
                fuel_limit: 10_000_000,
                max_memory_bytes: 64 * 1024 * 1024,
                allow_raw_sockets: false,
                allow_raw_fs: false,
                allow_raw_env: false,
                host_brokered_http_egress: true,
            },
            egress_policy: ExtensionEgressPolicy {
                default_deny: true,
                allowed_https_hosts: vec!["ec2.us-east-1.amazonaws.com".to_string()],
                allow_redirects: false,
            },
            resource_bounds: ExtensionResourceBounds {
                max_wall_ms: 15_000,
                max_memory_bytes: 64 * 1024 * 1024,
                max_output_bytes: 1024 * 1024,
            },
            artifact_sha256: encode_hex_lower(&Sha256::digest(b"wasm-component-bytes")),
            crypto_agility: CryptoAgilityDescriptor::hybrid_ed25519_mldsa65_sha3_256(),
            signer_public_key_hex: None,
            signature_hex: None,
        }
    }

    #[test]
    fn ext_verify_passes_valid_wasm_and_stdio_manifests() {
        let wasm = valid_wasm_manifest();
        let report = verify_extension_manifest(&wasm, Some(b"wasm-component-bytes"));
        assert!(report.passed, "expected pass, got {:?}", report.checks);
        assert!(!report.grants_readiness);

        let mut stdio = wasm.clone();
        stdio.carrier = ExtensionCarrier::ScrubbedStdioJsonRpc {
            protocol_schema: PLUGIN_RPC_SCHEMA.to_string(),
            required_sandbox: RequiredSandboxLevel::OsProcessSandbox,
            env_scrubbed: true,
            timeout_ms: 10_000,
            max_payload_bytes: 512 * 1024,
        };
        let stdio_report = verify_extension_manifest(&stdio, Some(b"wasm-component-bytes"));
        assert!(stdio_report.passed);
    }

    #[test]
    fn inspection_scope_is_bound_to_the_report_digest() {
        let manifest = valid_wasm_manifest();
        let lint = verify_extension_manifest(&manifest, None);
        let full = verify_extension_manifest(&manifest, Some(b"wasm-component-bytes"));
        assert!(lint.passed && full.passed);
        assert!(!lint.grants_readiness && !full.grants_readiness);
        assert_eq!(lint.manifest_digest_sha256, full.manifest_digest_sha256);
        assert_ne!(lint.report_digest_sha256, full.report_digest_sha256);
        assert_eq!(lint, verify_extension_manifest(&manifest, None));
        assert_eq!(
            full,
            verify_extension_manifest(&manifest, Some(b"wasm-component-bytes"))
        );
        assert!(
            lint.checks
                .iter()
                .any(|c| c.check_id == "artifact.sha256_format" && c.passed)
        );
        assert!(
            !lint
                .checks
                .iter()
                .any(|c| c.check_id == "artifact.sha256_integrity")
        );
        assert!(
            full.checks
                .iter()
                .any(|c| c.check_id == "artifact.sha256_integrity" && c.passed)
        );
    }

    #[test]
    fn an_empty_artifact_or_malformed_digest_never_passes() {
        let mut manifest = valid_wasm_manifest();
        manifest.artifact_sha256 = encode_hex_lower(&Sha256::digest(b""));
        let empty = verify_extension_manifest(&manifest, Some(b""));
        assert!(!empty.passed);
        assert!(
            empty
                .checks
                .iter()
                .any(|c| c.detail == "EXT_ARTIFACT_EMPTY" && !c.passed)
        );

        manifest.artifact_sha256 = "a".repeat(63);
        let invalid = verify_extension_manifest(&manifest, None);
        assert!(!invalid.passed);
        assert!(
            invalid
                .checks
                .iter()
                .any(|c| c.check_id == "artifact.sha256_format" && !c.passed)
        );
    }

    #[test]
    fn ext_verify_rejects_grants_readiness_true_and_imds_egress() {
        let mut bad = valid_wasm_manifest();
        bad.grants_readiness = true;
        let report = verify_extension_manifest(&bad, None);
        assert!(!report.passed);
        assert!(!report.grants_readiness);
        assert!(
            report
                .checks
                .iter()
                .any(|c| c.check_id == "invariant.grants_readiness_false" && !c.passed)
        );

        let mut ssrf = valid_wasm_manifest();
        ssrf.egress_policy
            .allowed_https_hosts
            .push("169.254.169.254".to_string());
        let ssrf_report = verify_extension_manifest(&ssrf, None);
        assert!(!ssrf_report.passed);
        assert!(
            ssrf_report
                .checks
                .iter()
                .any(|c| c.check_id == "egress.default_deny_and_ssrf_vectors" && !c.passed)
        );
    }
}
