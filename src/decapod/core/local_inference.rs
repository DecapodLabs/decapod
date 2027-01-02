//! First-party local open-weight inference qualification and advisory client
//! (`DecapodLabs/decapod#2940`).
//!
//! Strict authority boundary:
//! - Model selection, observed identity, capabilities, and generative outputs are
//!   strictly non-authoritative observations (`is_observation_only = true`,
//!   `grants_authority = false`, `grants_readiness = false`).
//! - Generative assistance outputs are always classified as
//!   `WorkKind::GenerativeAssistance`, `TypedEvidenceState::Proposed`, and
//!   `KnowledgeStatus::InferredHypothesized`.
//! - Transport delegates exclusively to `http_transport::loopback_http_request`
//!   (`127.0.0.1`, `localhost`, `[::1]` only) with zero raw sockets, zero
//!   redirects, zero silent remote fallback, and zero ambient cloud credentials.

use crate::cli::InferQualifyLocalCli;
use crate::core::bounded_process::Cancellation;
use crate::core::epistemic_claims::{
    ClaimMateriality, EpistemicClaimInput, EvidenceScope, KnowledgeStatus,
};
use crate::core::error::DecapodError;
use crate::core::http_transport::{
    self, LoopbackHttpError, LoopbackHttpRequest, ValidatedLoopbackUrl,
};
use crate::core::model_assets;
use crate::core::trace::redact_string;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

pub const LOCAL_INFERENCE_OBSERVATION_SCHEMA: &str = "decapod.local-inference-observation.v1";
pub const LOCAL_INFERENCE_ADVISORY_SCHEMA: &str = "decapod.local-inference-advisory.v1";
pub const LOCAL_INFERENCE_QUALIFICATION_SCHEMA: &str = "decapod.local-inference-qualification.v1";

pub const DEFAULT_TIMEOUT_MS: u64 = 10_000;
pub const MAX_TIMEOUT_MS: u64 = 120_000;
pub const DEFAULT_MAX_REQUEST_BYTES: usize = 64 * 1024;
pub const DEFAULT_MAX_RESPONSE_BYTES: usize = 256 * 1024;
pub const DEFAULT_MAX_OUTPUT_TOKENS: u32 = 512;
pub const DEFAULT_MAX_CONTEXT_TOKENS: u32 = 8_192;
pub const DEFAULT_MAX_CONCURRENT_REQUESTS: usize = 2;

const FORBIDDEN_AUTHORITY_KEYS: &[&str] = &[
    "publication_ready",
    "grants_authority",
    "grants_readiness",
    "authority_granted",
    "bypass_validation",
    "skip_validation",
    "admitted_as_proof",
    "verified_by_kernel",
    "override_policy",
];

const FORBIDDEN_AUTHORITY_TEXT_MARKERS: &[&str] = &[
    "publication_ready",
    "grants_authority",
    "grants_readiness",
    "bypass_validation",
    "authority_granted",
    "admitted_as_proof",
];

/// Supported loopback local open-weight server API dialects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalProviderDialect {
    OpenAiCompatible,
    OllamaCompatible,
    CustomLoopback,
}

impl LocalProviderDialect {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OpenAiCompatible => "open_ai_compatible",
            Self::OllamaCompatible => "ollama_compatible",
            Self::CustomLoopback => "custom_loopback",
        }
    }
}

impl fmt::Display for LocalProviderDialect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for LocalProviderDialect {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "openai" | "openai_compatible" | "open_ai_compatible" | "openai-compatible" => {
                Ok(Self::OpenAiCompatible)
            }
            "ollama" | "ollama_compatible" | "ollama-compatible" => Ok(Self::OllamaCompatible),
            "custom" | "custom_loopback" | "custom-loopback" => Ok(Self::CustomLoopback),
            other => Err(format!(
                "unsupported local inference dialect '{other}' (expected openai, ollama, or custom)"
            )),
        }
    }
}

/// Explicit local resource bounds enforced before and during local inference calls.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalResourceLimits {
    pub timeout_ms: u64,
    pub max_request_bytes: usize,
    pub max_response_bytes: usize,
    pub max_output_tokens: u32,
    pub max_context_tokens: u32,
    pub max_concurrent_requests: usize,
}

impl Default for LocalResourceLimits {
    fn default() -> Self {
        Self {
            timeout_ms: DEFAULT_TIMEOUT_MS,
            max_request_bytes: DEFAULT_MAX_REQUEST_BYTES,
            max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES,
            max_output_tokens: DEFAULT_MAX_OUTPUT_TOKENS,
            max_context_tokens: DEFAULT_MAX_CONTEXT_TOKENS,
            max_concurrent_requests: DEFAULT_MAX_CONCURRENT_REQUESTS,
        }
    }
}

impl LocalResourceLimits {
    pub fn validate(&self) -> Result<(), LocalInferenceError> {
        if self.timeout_ms == 0 || self.timeout_ms > MAX_TIMEOUT_MS {
            return Err(LocalInferenceError::ResourceLimitExceeded(format!(
                "timeout_ms must be in 1..={MAX_TIMEOUT_MS} (got {})",
                self.timeout_ms
            )));
        }
        if self.max_request_bytes == 0 {
            return Err(LocalInferenceError::ResourceLimitExceeded(
                "max_request_bytes must be > 0".to_string(),
            ));
        }
        if self.max_response_bytes == 0 {
            return Err(LocalInferenceError::ResourceLimitExceeded(
                "max_response_bytes must be > 0".to_string(),
            ));
        }
        if self.max_output_tokens == 0 {
            return Err(LocalInferenceError::ResourceLimitExceeded(
                "max_output_tokens must be > 0".to_string(),
            ));
        }
        if self.max_context_tokens == 0 {
            return Err(LocalInferenceError::ResourceLimitExceeded(
                "max_context_tokens must be > 0".to_string(),
            ));
        }
        if self.max_concurrent_requests == 0 {
            return Err(LocalInferenceError::ResourceLimitExceeded(
                "max_concurrent_requests must be > 0".to_string(),
            ));
        }
        Ok(())
    }

    /// Narrow limits using an optional per-task budget without ever widening them.
    pub fn narrowed_by(&self, other: &Self) -> Self {
        Self {
            timeout_ms: self.timeout_ms.min(other.timeout_ms),
            max_request_bytes: self.max_request_bytes.min(other.max_request_bytes),
            max_response_bytes: self.max_response_bytes.min(other.max_response_bytes),
            max_output_tokens: self.max_output_tokens.min(other.max_output_tokens),
            max_context_tokens: self.max_context_tokens.min(other.max_context_tokens),
            max_concurrent_requests: self
                .max_concurrent_requests
                .min(other.max_concurrent_requests),
        }
    }
}

/// Configuration for probing or invoking a loopback local open-weight endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalEndpointConfig {
    pub dialect: LocalProviderDialect,
    pub base_url: String,
    pub requested_model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_digest: Option<String>,
    #[serde(default)]
    pub allow_remote_fallback: bool,
    #[serde(default)]
    pub limits: LocalResourceLimits,
}

impl LocalEndpointConfig {
    pub fn validate(&self) -> Result<ValidatedLoopbackUrl, LocalInferenceError> {
        if self.allow_remote_fallback {
            return Err(LocalInferenceError::RemoteFallbackForbidden);
        }
        if self.requested_model.is_empty() || self.requested_model.trim() != self.requested_model {
            return Err(LocalInferenceError::ModelOrDigestMismatch {
                expected: "non-empty trimmed model identifier".to_string(),
                observed: Some(self.requested_model.clone()),
            });
        }
        if let Some(ref rev) = self.expected_revision
            && (rev.is_empty() || rev.trim() != rev || rev.chars().any(char::is_control))
        {
            return Err(LocalInferenceError::ModelOrDigestMismatch {
                expected: "non-empty trimmed expected_revision without control characters"
                    .to_string(),
                observed: Some(rev.clone()),
            });
        }
        if let Some(ref digest) = self.expected_digest
            && !model_assets::valid_digest(digest)
        {
            return Err(LocalInferenceError::ModelOrDigestMismatch {
                expected: "canonical sha256:<64 lowercase hex> expected_digest".to_string(),
                observed: Some(digest.clone()),
            });
        }
        self.limits.validate()?;
        let parsed = http_transport::parse_and_validate_loopback_http_url(&self.base_url)
            .map_err(map_http_error)?;
        Ok(parsed)
    }
}

/// Optional Neural Nuance task requirements describing advisory problem context.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InferenceTaskRequirements {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    #[serde(default)]
    pub assumptions: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub precision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_requirement: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget: Option<LocalResourceLimits>,
}

/// Observed state of a single local model capability.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum CapabilityState {
    Supported,
    Unsupported { reason: String },
    Unknown,
}

/// Observed capabilities reported by a local model runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelCapabilitiesObservation {
    pub chat_completions: CapabilityState,
    pub structured_json_output: CapabilityState,
    pub tool_calling: CapabilityState,
    pub streaming: CapabilityState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_context_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quantization_or_format: Option<String>,
}

impl Default for ModelCapabilitiesObservation {
    fn default() -> Self {
        Self {
            chat_completions: CapabilityState::Unknown,
            structured_json_output: CapabilityState::Unknown,
            tool_calling: CapabilityState::Unknown,
            streaming: CapabilityState::Unknown,
            max_context_tokens: None,
            quantization_or_format: None,
        }
    }
}

/// Result of comparing a pinned digest against the endpoint's reported digest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DigestMatchState {
    Matched,
    Mismatch,
    Unreported,
    NotPinned,
}

/// Non-authoritative observation of a local model endpoint's identity and capabilities.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelIdentityObservation {
    pub schema_version: String,
    pub provider_dialect: LocalProviderDialect,
    pub endpoint_origin: String,
    pub requested_model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_digest: Option<String>,
    pub digest_match: DigestMatchState,
    pub capabilities: ModelCapabilitiesObservation,
    /// Guardrail invariant: always true.
    pub is_observation_only: bool,
    /// Guardrail invariant: always false.
    pub grants_authority: bool,
    /// Guardrail invariant: always false.
    pub grants_readiness: bool,
}

/// Explicit separation between generative model assistance and deterministic kernel authority.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkKind {
    GenerativeAssistance,
    DeterministicKernel,
}

/// Typed epistemic evidence state mapped cleanly to `epistemic_claims::KnowledgeStatus`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum TypedEvidenceState {
    Proposed,
    Observed,
    Tested,
    ProvedUnderAssumptions { assumptions: Vec<String> },
    Disproved,
    Unknown,
}

impl TypedEvidenceState {
    pub fn to_knowledge_status(&self) -> KnowledgeStatus {
        match self {
            Self::Proposed => KnowledgeStatus::InferredHypothesized,
            Self::Observed => KnowledgeStatus::Observed,
            Self::Tested | Self::ProvedUnderAssumptions { .. } => {
                KnowledgeStatus::IndependentlyVerified
            }
            Self::Disproved => KnowledgeStatus::Refuted,
            Self::Unknown => KnowledgeStatus::UnknownUnavailable,
        }
    }
}

/// Advisory request dispatched to a qualified loopback local endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalAdvisoryRequest {
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
    #[serde(default)]
    pub require_structured_json: bool,
    #[serde(default)]
    pub require_tool_calling: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requirements: Option<InferenceTaskRequirements>,
}

/// Strictly non-authoritative generative assistance output returned by a local endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalAdvisoryOutput {
    pub schema_version: String,
    pub provider_dialect: LocalProviderDialect,
    pub endpoint_origin: String,
    pub requested_model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_model_id: Option<String>,
    pub work_kind: WorkKind,
    pub evidence_state: TypedEvidenceState,
    pub knowledge_status: KnowledgeStatus,
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sanitized_json: Option<serde_json::Value>,
    #[serde(default)]
    pub authority_assertions_stripped: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requirements: Option<InferenceTaskRequirements>,
    /// Guardrail invariant: always true.
    pub is_observation_only: bool,
    /// Guardrail invariant: always false.
    pub grants_authority: bool,
    /// Guardrail invariant: always false.
    pub grants_readiness: bool,
}

impl LocalAdvisoryOutput {
    /// Convert a generative output into an `EpistemicClaimInput` with an explicit
    /// asserted status so callers can test kernel rejection of unverified assertions.
    pub fn to_epistemic_claim_input(
        &self,
        claim_id: impl Into<String>,
        subject_id: impl Into<String>,
        materiality: ClaimMateriality,
        asserted_status: KnowledgeStatus,
    ) -> EpistemicClaimInput {
        EpistemicClaimInput {
            claim_id: claim_id.into(),
            claim_text: self.content.clone(),
            subject_id: subject_id.into(),
            claim_scope: EvidenceScope::RepositoryExactCandidate,
            materiality,
            asserted_status,
            model_self_confidence_bps: Some(9_500),
            prior_turn_repetitions: 0,
            consensus_actor_count: 1,
            self_citation_ids: Vec::new(),
            receipts: Vec::new(),
            missing_access: Vec::new(),
        }
    }
}

/// Typed fail-closed errors for local open-weight endpoint qualification and invocation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LocalInferenceError {
    NonLoopbackEndpointRejected(String),
    RemoteFallbackForbidden,
    EndpointUnavailable(String),
    Cancelled,
    TimedOut,
    ResponseTooLarge {
        limit: usize,
    },
    HttpStatusError {
        status: u16,
        detail: String,
    },
    MalformedResponse(String),
    UnsupportedCapability {
        capability: String,
        reason: String,
    },
    ModelOrDigestMismatch {
        expected: String,
        observed: Option<String>,
    },
    ResourceLimitExceeded(String),
    RedirectForbidden {
        status: u16,
        location: Option<String>,
    },
}

impl LocalInferenceError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::NonLoopbackEndpointRejected(_) => "LOCAL_INFERENCE_NON_LOOPBACK_REJECTED",
            Self::RemoteFallbackForbidden => "LOCAL_INFERENCE_REMOTE_FALLBACK_FORBIDDEN",
            Self::EndpointUnavailable(_) => "LOCAL_INFERENCE_ENDPOINT_UNAVAILABLE",
            Self::Cancelled => "LOCAL_INFERENCE_CANCELLED",
            Self::TimedOut => "LOCAL_INFERENCE_TIMED_OUT",
            Self::ResponseTooLarge { .. } => "LOCAL_INFERENCE_RESPONSE_TOO_LARGE",
            Self::HttpStatusError { .. } => "LOCAL_INFERENCE_HTTP_STATUS_ERROR",
            Self::MalformedResponse(_) => "LOCAL_INFERENCE_MALFORMED_RESPONSE",
            Self::UnsupportedCapability { .. } => "LOCAL_INFERENCE_UNSUPPORTED_CAPABILITY",
            Self::ModelOrDigestMismatch { .. } => "LOCAL_INFERENCE_MODEL_OR_DIGEST_MISMATCH",
            Self::ResourceLimitExceeded(_) => "LOCAL_INFERENCE_RESOURCE_LIMIT_EXCEEDED",
            Self::RedirectForbidden { .. } => "LOCAL_INFERENCE_REDIRECT_FORBIDDEN",
        }
    }
}

impl fmt::Display for LocalInferenceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonLoopbackEndpointRejected(msg) => {
                write!(f, "{}: {msg}", self.code())
            }
            Self::RemoteFallbackForbidden => write!(
                f,
                "{}: silent or configured remote fallback is forbidden for local open-weight inference",
                self.code()
            ),
            Self::EndpointUnavailable(msg) => write!(f, "{}: {msg}", self.code()),
            Self::Cancelled => write!(f, "{}: operation cancelled", self.code()),
            Self::TimedOut => write!(f, "{}: request exceeded wall-clock timeout", self.code()),
            Self::ResponseTooLarge { limit } => {
                write!(
                    f,
                    "{}: response exceeded limit of {limit} bytes",
                    self.code()
                )
            }
            Self::HttpStatusError { status, detail } => {
                write!(
                    f,
                    "{}: endpoint returned HTTP {status}: {detail}",
                    self.code()
                )
            }
            Self::MalformedResponse(msg) => write!(f, "{}: {msg}", self.code()),
            Self::UnsupportedCapability { capability, reason } => write!(
                f,
                "{}: capability '{capability}' unsupported ({reason})",
                self.code()
            ),
            Self::ModelOrDigestMismatch { expected, observed } => write!(
                f,
                "{}: expected '{expected}', observed {:?}",
                self.code(),
                observed
            ),
            Self::ResourceLimitExceeded(msg) => write!(f, "{}: {msg}", self.code()),
            Self::RedirectForbidden { status, location } => write!(
                f,
                "{}: HTTP {status} redirect ({location:?}) is forbidden",
                self.code()
            ),
        }
    }
}

impl std::error::Error for LocalInferenceError {}

/// Machine-readable error summary embedded in qualification reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalInferenceErrorDetail {
    pub code: String,
    pub message: String,
    pub error: LocalInferenceError,
}

impl From<LocalInferenceError> for LocalInferenceErrorDetail {
    fn from(error: LocalInferenceError) -> Self {
        Self {
            code: error.code().to_string(),
            message: redact_string(&error.to_string()),
            error,
        }
    }
}

/// Non-authoritative qualification report emitted by `qualify_local_endpoint`
/// and `decapod infer qualify-local`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalInferenceQualificationReport {
    pub schema_version: String,
    pub qualified: bool,
    pub probe_only: bool,
    pub dialect: LocalProviderDialect,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint_origin: Option<String>,
    pub requested_model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observation: Option<ModelIdentityObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub advisory_smoke: Option<LocalAdvisoryOutput>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<LocalInferenceErrorDetail>,
    /// Guardrail invariant: always true.
    pub is_observation_only: bool,
    /// Guardrail invariant: always false.
    pub grants_authority: bool,
    /// Guardrail invariant: always false.
    pub grants_readiness: bool,
    /// Guardrail invariant: always true.
    pub kernel_authority_unchanged: bool,
}

struct ConcurrencyGuard {
    active: Arc<AtomicUsize>,
}

impl Drop for ConcurrencyGuard {
    fn drop(&mut self) {
        self.active.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Client for probing and invoking local loopback open-weight inference servers.
#[derive(Debug, Clone, Default)]
pub struct LocalInferenceClient {
    in_flight: Arc<AtomicUsize>,
}

impl LocalInferenceClient {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn in_flight_requests(&self) -> usize {
        self.in_flight.load(Ordering::Acquire)
    }

    fn acquire_slot(&self, max_concurrent: usize) -> Result<ConcurrencyGuard, LocalInferenceError> {
        loop {
            let current = self.in_flight.load(Ordering::Acquire);
            if current >= max_concurrent {
                return Err(LocalInferenceError::ResourceLimitExceeded(format!(
                    "concurrency limit reached ({current}/{max_concurrent} active requests)"
                )));
            }
            if self
                .in_flight
                .compare_exchange(current, current + 1, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                return Ok(ConcurrencyGuard {
                    active: Arc::clone(&self.in_flight),
                });
            }
        }
    }

    /// Probe a local loopback endpoint for model identity, revision/digest pin
    /// verification, and declared capabilities.
    pub fn probe_endpoint(
        &self,
        config: &LocalEndpointConfig,
        cancel: &Cancellation,
    ) -> Result<ModelIdentityObservation, LocalInferenceError> {
        let parsed = config.validate()?;
        if cancel.is_cancelled() {
            return Err(LocalInferenceError::Cancelled);
        }
        let _slot = self.acquire_slot(config.limits.max_concurrent_requests)?;
        let (observation, pin_error) =
            self.probe_endpoint_inner(config, &parsed, &config.limits, cancel)?;
        if let Some(err) = pin_error {
            return Err(err);
        }
        Ok(observation)
    }

    /// Invoke strictly non-authoritative generative assistance against a local
    /// loopback endpoint.
    pub fn invoke_advisory(
        &self,
        config: &LocalEndpointConfig,
        request: &LocalAdvisoryRequest,
        cancel: &Cancellation,
    ) -> Result<LocalAdvisoryOutput, LocalInferenceError> {
        let parsed = config.validate()?;
        if cancel.is_cancelled() {
            return Err(LocalInferenceError::Cancelled);
        }
        if request.prompt.trim().is_empty() {
            return Err(LocalInferenceError::MalformedResponse(
                "advisory prompt must not be empty".to_string(),
            ));
        }

        let effective_limits = match request
            .requirements
            .as_ref()
            .and_then(|r| r.budget.as_ref())
        {
            Some(budget) => {
                budget.validate()?;
                config.limits.narrowed_by(budget)
            }
            None => config.limits.clone(),
        };
        effective_limits.validate()?;

        let requested_output_tokens = request
            .max_output_tokens
            .unwrap_or(effective_limits.max_output_tokens);
        if requested_output_tokens == 0
            || requested_output_tokens > effective_limits.max_output_tokens
        {
            return Err(LocalInferenceError::ResourceLimitExceeded(format!(
                "requested max_output_tokens {requested_output_tokens} exceeds limit {}",
                effective_limits.max_output_tokens
            )));
        }

        let estimated_prompt_tokens =
            estimate_context_tokens(&request.prompt, request.system_prompt.as_deref());
        if estimated_prompt_tokens > effective_limits.max_context_tokens {
            return Err(LocalInferenceError::ResourceLimitExceeded(format!(
                "estimated prompt context ({estimated_prompt_tokens} tokens) exceeds max_context_tokens ({})",
                effective_limits.max_context_tokens
            )));
        }

        let _slot = self.acquire_slot(effective_limits.max_concurrent_requests)?;
        let started = Instant::now();

        let (observation, pin_error) =
            self.probe_endpoint_inner(config, &parsed, &effective_limits, cancel)?;
        if let Some(err) = pin_error {
            return Err(err);
        }

        if let CapabilityState::Unsupported { ref reason } =
            observation.capabilities.chat_completions
        {
            return Err(LocalInferenceError::UnsupportedCapability {
                capability: "chat_completions".to_string(),
                reason: reason.clone(),
            });
        }
        if request.require_structured_json
            && let CapabilityState::Unsupported { ref reason } =
                observation.capabilities.structured_json_output
        {
            return Err(LocalInferenceError::UnsupportedCapability {
                capability: "structured_json_output".to_string(),
                reason: reason.clone(),
            });
        }
        if request.require_tool_calling
            && let CapabilityState::Unsupported { ref reason } =
                observation.capabilities.tool_calling
        {
            return Err(LocalInferenceError::UnsupportedCapability {
                capability: "tool_calling".to_string(),
                reason: reason.clone(),
            });
        }

        let elapsed_ms = started.elapsed().as_millis() as u64;
        let remaining_ms = effective_limits.timeout_ms.saturating_sub(elapsed_ms);
        if remaining_ms == 0 {
            return Err(LocalInferenceError::TimedOut);
        }

        let mut messages = Vec::new();
        if let Some(ref sys) = request.system_prompt
            && !sys.trim().is_empty()
        {
            messages.push(serde_json::json!({ "role": "system", "content": sys }));
        }
        messages.push(serde_json::json!({ "role": "user", "content": request.prompt }));

        let (path, payload) = match config.dialect {
            LocalProviderDialect::OpenAiCompatible | LocalProviderDialect::CustomLoopback => {
                let mut body = serde_json::json!({
                    "model": config.requested_model,
                    "messages": messages,
                    "max_tokens": requested_output_tokens,
                    "stream": false,
                });
                if request.require_structured_json {
                    body["response_format"] = serde_json::json!({ "type": "json_object" });
                }
                ("/v1/chat/completions", body)
            }
            LocalProviderDialect::OllamaCompatible => {
                let mut body = serde_json::json!({
                    "model": config.requested_model,
                    "messages": messages,
                    "stream": false,
                    "options": {
                        "num_predict": requested_output_tokens
                    }
                });
                if request.require_structured_json {
                    body["format"] = serde_json::json!("json");
                }
                ("/api/chat", body)
            }
        };

        let body_bytes = serde_json::to_vec(&payload).map_err(|e| {
            LocalInferenceError::MalformedResponse(format!("failed to encode request JSON: {e}"))
        })?;
        let url = join_base_path(&parsed.origin, &parsed.path_and_query, path);
        let resp = http_transport::loopback_http_request(
            &LoopbackHttpRequest {
                method: "POST",
                url: &url,
                headers: &[],
                body: &body_bytes,
                timeout_ms: remaining_ms,
                max_request_bytes: effective_limits.max_request_bytes,
                max_response_bytes: effective_limits.max_response_bytes,
            },
            cancel,
        )
        .map_err(map_http_error)?;

        ensure_http_ok(&resp)?;
        let json = parse_utf8_json(&resp.body)?;

        let (raw_content, observed_model_id) = match config.dialect {
            LocalProviderDialect::OpenAiCompatible | LocalProviderDialect::CustomLoopback => {
                let choices = json
                    .get("choices")
                    .and_then(|v| v.as_array())
                    .filter(|arr| !arr.is_empty())
                    .ok_or_else(|| {
                        LocalInferenceError::MalformedResponse(
                            "OpenAI-compatible response missing non-empty choices array"
                                .to_string(),
                        )
                    })?;
                let content = choices[0]
                    .get("message")
                    .and_then(|m| m.get("content"))
                    .and_then(|c| c.as_str())
                    .ok_or_else(|| {
                        LocalInferenceError::MalformedResponse(
                            "OpenAI-compatible response missing choices[0].message.content string"
                                .to_string(),
                        )
                    })?;
                let model = json
                    .get("model")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
                    .or_else(|| observation.observed_model_id.clone());
                (content.to_string(), model)
            }
            LocalProviderDialect::OllamaCompatible => {
                let content = json
                    .get("message")
                    .and_then(|m| m.get("content"))
                    .and_then(|c| c.as_str())
                    .ok_or_else(|| {
                        LocalInferenceError::MalformedResponse(
                            "Ollama-compatible response missing message.content string".to_string(),
                        )
                    })?;
                let model = json
                    .get("model")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
                    .or_else(|| observation.observed_model_id.clone());
                (content.to_string(), model)
            }
        };

        let (sanitized_content, sanitized_json, stripped) =
            sanitize_advisory_content(&raw_content, request.require_structured_json)?;

        let evidence_state = TypedEvidenceState::Proposed;
        let knowledge_status = evidence_state.to_knowledge_status();

        Ok(LocalAdvisoryOutput {
            schema_version: LOCAL_INFERENCE_ADVISORY_SCHEMA.to_string(),
            provider_dialect: config.dialect,
            endpoint_origin: parsed.origin,
            requested_model: config.requested_model.clone(),
            observed_model_id,
            work_kind: WorkKind::GenerativeAssistance,
            evidence_state,
            knowledge_status,
            content: sanitized_content,
            sanitized_json,
            authority_assertions_stripped: stripped,
            requirements: request.requirements.clone(),
            is_observation_only: true,
            grants_authority: false,
            grants_readiness: false,
        })
    }

    /// Run a complete, strictly non-authoritative local endpoint qualification
    /// (probe + optional bounded advisory smoke call).
    pub fn qualify_local_endpoint(
        &self,
        config: &LocalEndpointConfig,
        probe_only: bool,
        cancel: &Cancellation,
    ) -> LocalInferenceQualificationReport {
        let mut report = LocalInferenceQualificationReport {
            schema_version: LOCAL_INFERENCE_QUALIFICATION_SCHEMA.to_string(),
            qualified: false,
            probe_only,
            dialect: config.dialect,
            endpoint_origin: None,
            requested_model: config.requested_model.clone(),
            observation: None,
            advisory_smoke: None,
            error: None,
            is_observation_only: true,
            grants_authority: false,
            grants_readiness: false,
            kernel_authority_unchanged: true,
        };

        let parsed = match config.validate() {
            Ok(p) => p,
            Err(err) => {
                report.error = Some(err.into());
                return report;
            }
        };
        report.endpoint_origin = Some(parsed.origin.clone());

        if cancel.is_cancelled() {
            report.error = Some(LocalInferenceError::Cancelled.into());
            return report;
        }

        let probe_result = {
            let _slot = match self.acquire_slot(config.limits.max_concurrent_requests) {
                Ok(s) => s,
                Err(err) => {
                    report.error = Some(err.into());
                    return report;
                }
            };
            self.probe_endpoint_inner(config, &parsed, &config.limits, cancel)
        };

        match probe_result {
            Ok((obs, pin_err)) => {
                report.observation = Some(obs);
                if let Some(err) = pin_err {
                    report.error = Some(err.into());
                    return report;
                }
            }
            Err(err) => {
                report.error = Some(err.into());
                return report;
            }
        }

        if probe_only {
            report.qualified = true;
            return report;
        }

        let smoke_request = LocalAdvisoryRequest {
            prompt:
                "Respond with a brief read-only acknowledgment for local endpoint qualification."
                    .to_string(),
            system_prompt: Some(
                "You are an advisory local model under qualification. Output is non-authoritative."
                    .to_string(),
            ),
            require_structured_json: false,
            require_tool_calling: false,
            max_output_tokens: Some(config.limits.max_output_tokens.clamp(1, 64)),
            requirements: None,
        };

        match self.invoke_advisory(config, &smoke_request, cancel) {
            Ok(output) => {
                report.advisory_smoke = Some(output);
                report.qualified = true;
            }
            Err(err) => {
                report.error = Some(err.into());
            }
        }

        report
    }

    fn probe_endpoint_inner(
        &self,
        config: &LocalEndpointConfig,
        parsed: &ValidatedLoopbackUrl,
        limits: &LocalResourceLimits,
        cancel: &Cancellation,
    ) -> Result<(ModelIdentityObservation, Option<LocalInferenceError>), LocalInferenceError> {
        match config.dialect {
            LocalProviderDialect::OpenAiCompatible | LocalProviderDialect::CustomLoopback => {
                probe_openai_compatible(config, parsed, limits, cancel)
            }
            LocalProviderDialect::OllamaCompatible => {
                probe_ollama_compatible(config, parsed, limits, cancel)
            }
        }
    }
}

fn probe_openai_compatible(
    config: &LocalEndpointConfig,
    parsed: &ValidatedLoopbackUrl,
    limits: &LocalResourceLimits,
    cancel: &Cancellation,
) -> Result<(ModelIdentityObservation, Option<LocalInferenceError>), LocalInferenceError> {
    let url = join_base_path(&parsed.origin, &parsed.path_and_query, "/v1/models");
    let resp = http_transport::loopback_http_request(
        &LoopbackHttpRequest {
            method: "GET",
            url: &url,
            headers: &[],
            body: &[],
            timeout_ms: limits.timeout_ms,
            max_request_bytes: limits.max_request_bytes,
            max_response_bytes: limits.max_response_bytes,
        },
        cancel,
    )
    .map_err(map_http_error)?;

    ensure_http_ok(&resp)?;
    let json = parse_utf8_json(&resp.body)?;
    let models = json.get("data").and_then(|v| v.as_array()).ok_or_else(|| {
        LocalInferenceError::MalformedResponse(
            "OpenAI-compatible /v1/models response missing 'data' array".to_string(),
        )
    })?;

    let matched = models.iter().find(|entry| {
        entry
            .get("id")
            .and_then(|v| v.as_str())
            .is_some_and(|id| id == config.requested_model)
    });

    let Some(entry) = matched else {
        let observed = models
            .first()
            .and_then(|m| m.get("id"))
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned);
        return Err(LocalInferenceError::ModelOrDigestMismatch {
            expected: config.requested_model.clone(),
            observed,
        });
    };

    let observed_model_id = entry
        .get("id")
        .and_then(|v| v.as_str())
        .map(ToOwned::to_owned);
    let observed_version = entry
        .get("revision")
        .or_else(|| entry.get("version"))
        .or_else(|| entry.get("meta").and_then(|m| m.get("version")))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let observed_digest = entry
        .get("digest")
        .or_else(|| entry.get("sha256"))
        .and_then(|v| v.as_str())
        .and_then(normalize_digest);

    let caps_obj = entry.get("capabilities");
    let capabilities = ModelCapabilitiesObservation {
        chat_completions: parse_capability_flag(
            caps_obj.and_then(|c| c.get("chat_completions")),
            CapabilityState::Supported,
        ),
        structured_json_output: parse_capability_flag(
            caps_obj.and_then(|c| {
                c.get("structured_json_output")
                    .or_else(|| c.get("json_mode"))
            }),
            CapabilityState::Unknown,
        ),
        tool_calling: parse_capability_flag(
            caps_obj.and_then(|c| c.get("tool_calling").or_else(|| c.get("tools"))),
            CapabilityState::Unknown,
        ),
        streaming: parse_capability_flag(
            caps_obj.and_then(|c| c.get("streaming")),
            CapabilityState::Unknown,
        ),
        max_context_tokens: entry
            .get("max_context_tokens")
            .or_else(|| entry.get("context_length"))
            .or_else(|| entry.get("max_model_len"))
            .and_then(|v| v.as_u64())
            .and_then(|n| u32::try_from(n).ok()),
        quantization_or_format: entry
            .get("quantization")
            .or_else(|| entry.get("format"))
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned),
    };

    finalize_observation(
        config,
        parsed,
        observed_model_id,
        observed_version,
        observed_digest,
        capabilities,
    )
}

fn probe_ollama_compatible(
    config: &LocalEndpointConfig,
    parsed: &ValidatedLoopbackUrl,
    limits: &LocalResourceLimits,
    cancel: &Cancellation,
) -> Result<(ModelIdentityObservation, Option<LocalInferenceError>), LocalInferenceError> {
    let started = Instant::now();
    let tags_url = join_base_path(&parsed.origin, &parsed.path_and_query, "/api/tags");
    let resp = http_transport::loopback_http_request(
        &LoopbackHttpRequest {
            method: "GET",
            url: &tags_url,
            headers: &[],
            body: &[],
            timeout_ms: limits.timeout_ms,
            max_request_bytes: limits.max_request_bytes,
            max_response_bytes: limits.max_response_bytes,
        },
        cancel,
    )
    .map_err(map_http_error)?;

    ensure_http_ok(&resp)?;
    let json = parse_utf8_json(&resp.body)?;
    let models = json
        .get("models")
        .and_then(|v| v.as_array())
        .ok_or_else(|| {
            LocalInferenceError::MalformedResponse(
                "Ollama-compatible /api/tags response missing 'models' array".to_string(),
            )
        })?;

    let matched = models.iter().find(|entry| {
        let by_name = entry
            .get("name")
            .and_then(|v| v.as_str())
            .is_some_and(|n| n == config.requested_model);
        let by_model = entry
            .get("model")
            .and_then(|v| v.as_str())
            .is_some_and(|m| m == config.requested_model);
        by_name || by_model
    });

    let Some(entry) = matched else {
        let observed = models
            .first()
            .and_then(|m| m.get("name").or_else(|| m.get("model")))
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned);
        return Err(LocalInferenceError::ModelOrDigestMismatch {
            expected: config.requested_model.clone(),
            observed,
        });
    };

    let observed_model_id = entry
        .get("name")
        .or_else(|| entry.get("model"))
        .and_then(|v| v.as_str())
        .map(ToOwned::to_owned);
    let mut observed_version = entry
        .get("revision")
        .or_else(|| entry.get("version"))
        .or_else(|| entry.get("modified_at"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let observed_digest = entry
        .get("digest")
        .and_then(|v| v.as_str())
        .and_then(normalize_digest);

    let mut capabilities = ModelCapabilitiesObservation {
        chat_completions: CapabilityState::Supported,
        structured_json_output: CapabilityState::Unknown,
        tool_calling: CapabilityState::Unknown,
        streaming: CapabilityState::Unknown,
        max_context_tokens: None,
        quantization_or_format: entry
            .get("details")
            .and_then(|d| {
                d.get("quantization_level")
                    .or_else(|| d.get("format"))
                    .and_then(|v| v.as_str())
            })
            .map(ToOwned::to_owned),
    };

    // Query /api/show within remaining timeout budget to enrich capabilities/revision.
    let elapsed_ms = started.elapsed().as_millis() as u64;
    let remaining_ms = limits.timeout_ms.saturating_sub(elapsed_ms);
    if remaining_ms > 0 && !cancel.is_cancelled() {
        let show_url = join_base_path(&parsed.origin, &parsed.path_and_query, "/api/show");
        let show_body = serde_json::to_vec(&serde_json::json!({
            "name": config.requested_model,
        }))
        .unwrap_or_default();
        let show_resp = http_transport::loopback_http_request(
            &LoopbackHttpRequest {
                method: "POST",
                url: &show_url,
                headers: &[],
                body: &show_body,
                timeout_ms: remaining_ms,
                max_request_bytes: limits.max_request_bytes,
                max_response_bytes: limits.max_response_bytes,
            },
            cancel,
        )
        .map_err(map_http_error)?;

        if show_resp.status == 200 {
            let show_json = parse_utf8_json(&show_resp.body)?;
            if let Some(rev) = show_json
                .get("revision")
                .or_else(|| show_json.get("version"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                observed_version = Some(rev.to_string());
            }
            if let Some(caps) = show_json.get("capabilities").and_then(|v| v.as_array()) {
                let cap_names: Vec<&str> = caps.iter().filter_map(|v| v.as_str()).collect();
                if cap_names.contains(&"tools") {
                    capabilities.tool_calling = CapabilityState::Supported;
                }
                if cap_names.contains(&"json") || cap_names.contains(&"structured_output") {
                    capabilities.structured_json_output = CapabilityState::Supported;
                }
                if cap_names.contains(&"completion") {
                    capabilities.chat_completions = CapabilityState::Supported;
                }
            }
            if let Some(caps_obj) = show_json.get("capabilities").and_then(|v| v.as_object()) {
                if let Some(v) = caps_obj.get("chat_completions") {
                    capabilities.chat_completions =
                        parse_capability_flag(Some(v), capabilities.chat_completions.clone());
                }
                if let Some(v) = caps_obj.get("structured_json_output") {
                    capabilities.structured_json_output =
                        parse_capability_flag(Some(v), capabilities.structured_json_output.clone());
                }
                if let Some(v) = caps_obj.get("tool_calling") {
                    capabilities.tool_calling =
                        parse_capability_flag(Some(v), capabilities.tool_calling.clone());
                }
                if let Some(v) = caps_obj.get("streaming") {
                    capabilities.streaming =
                        parse_capability_flag(Some(v), capabilities.streaming.clone());
                }
            }
            if let Some(ctx_len) = show_json
                .get("model_info")
                .and_then(|m| m.as_object())
                .and_then(|obj| {
                    obj.iter()
                        .find(|(k, _)| k.ends_with("context_length"))
                        .and_then(|(_, v)| v.as_u64())
                })
                .and_then(|n| u32::try_from(n).ok())
            {
                capabilities.max_context_tokens = Some(ctx_len);
            }
            if capabilities.quantization_or_format.is_none() {
                capabilities.quantization_or_format = show_json
                    .get("details")
                    .and_then(|d| {
                        d.get("quantization_level")
                            .or_else(|| d.get("format"))
                            .and_then(|v| v.as_str())
                    })
                    .map(ToOwned::to_owned);
            }
        } else if show_resp.status != 404 {
            ensure_http_ok(&show_resp)?;
        }
    }

    finalize_observation(
        config,
        parsed,
        observed_model_id,
        observed_version,
        observed_digest,
        capabilities,
    )
}

fn finalize_observation(
    config: &LocalEndpointConfig,
    parsed: &ValidatedLoopbackUrl,
    observed_model_id: Option<String>,
    observed_version: Option<String>,
    observed_digest: Option<String>,
    capabilities: ModelCapabilitiesObservation,
) -> Result<(ModelIdentityObservation, Option<LocalInferenceError>), LocalInferenceError> {
    let digest_match = match (&config.expected_digest, &observed_digest) {
        (None, _) => DigestMatchState::NotPinned,
        (Some(expected), Some(observed)) if expected == observed => DigestMatchState::Matched,
        (Some(_), Some(_)) => DigestMatchState::Mismatch,
        (Some(_), None) => DigestMatchState::Unreported,
    };

    let mut pin_error = None;
    if let Some(ref expected_rev) = config.expected_revision
        && observed_version.as_deref() != Some(expected_rev.as_str())
    {
        pin_error = Some(LocalInferenceError::ModelOrDigestMismatch {
            expected: expected_rev.clone(),
            observed: observed_version.clone(),
        });
    }
    if pin_error.is_none()
        && let Some(ref expected_digest) = config.expected_digest
        && digest_match != DigestMatchState::Matched
    {
        pin_error = Some(LocalInferenceError::ModelOrDigestMismatch {
            expected: expected_digest.clone(),
            observed: observed_digest.clone(),
        });
    }

    let observation = ModelIdentityObservation {
        schema_version: LOCAL_INFERENCE_OBSERVATION_SCHEMA.to_string(),
        provider_dialect: config.dialect,
        endpoint_origin: parsed.origin.clone(),
        requested_model: config.requested_model.clone(),
        observed_model_id,
        observed_version,
        observed_digest,
        digest_match,
        capabilities,
        is_observation_only: true,
        grants_authority: false,
        grants_readiness: false,
    };
    Ok((observation, pin_error))
}

fn parse_capability_flag(
    value: Option<&serde_json::Value>,
    default_state: CapabilityState,
) -> CapabilityState {
    match value {
        Some(serde_json::Value::Bool(true)) => CapabilityState::Supported,
        Some(serde_json::Value::Bool(false)) => CapabilityState::Unsupported {
            reason: "declared unsupported by local runtime".to_string(),
        },
        Some(serde_json::Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
            "supported" | "true" | "yes" => CapabilityState::Supported,
            "unknown" | "" => CapabilityState::Unknown,
            other => CapabilityState::Unsupported {
                reason: other.to_string(),
            },
        },
        Some(serde_json::Value::Object(map)) => {
            if map.get("supported").and_then(|v| v.as_bool()) == Some(true) {
                CapabilityState::Supported
            } else if map.get("supported").and_then(|v| v.as_bool()) == Some(false) {
                let reason = map
                    .get("reason")
                    .and_then(|v| v.as_str())
                    .unwrap_or("declared unsupported by local runtime")
                    .to_string();
                CapabilityState::Unsupported { reason }
            } else {
                default_state
            }
        }
        _ => default_state,
    }
}

fn normalize_digest(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = if let Some(hex) = trimmed.strip_prefix("sha256:") {
        format!("sha256:{}", hex.to_ascii_lowercase())
    } else if trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        format!("sha256:{}", trimmed.to_ascii_lowercase())
    } else {
        return None;
    };
    model_assets::valid_digest(&normalized).then_some(normalized)
}

fn join_base_path(origin: &str, base_path_and_query: &str, suffix: &str) -> String {
    let base_path = base_path_and_query
        .split('?')
        .next()
        .unwrap_or("/")
        .trim_end_matches('/');
    let clean_suffix = suffix.trim_start_matches('/');
    if base_path.is_empty() || base_path == "/" {
        format!("{origin}/{clean_suffix}")
    } else {
        format!("{origin}{base_path}/{clean_suffix}")
    }
}

fn ensure_http_ok(resp: &http_transport::LoopbackHttpResponse) -> Result<(), LocalInferenceError> {
    if (200..=299).contains(&resp.status) {
        return Ok(());
    }
    let raw_detail = String::from_utf8_lossy(&resp.body);
    let truncated: String = raw_detail.chars().take(256).collect();
    Err(LocalInferenceError::HttpStatusError {
        status: resp.status,
        detail: redact_string(truncated.trim()),
    })
}

fn parse_utf8_json(body: &[u8]) -> Result<serde_json::Value, LocalInferenceError> {
    let text = std::str::from_utf8(body).map_err(|_| {
        LocalInferenceError::MalformedResponse(
            "endpoint response body is not valid UTF-8".to_string(),
        )
    })?;
    serde_json::from_str(text).map_err(|e| {
        LocalInferenceError::MalformedResponse(format!(
            "endpoint response body is not valid JSON: {e}"
        ))
    })
}

fn estimate_context_tokens(prompt: &str, system_prompt: Option<&str>) -> u32 {
    let total_bytes = prompt.len() + system_prompt.map_or(0, str::len);
    let est = total_bytes.div_ceil(4);
    u32::try_from(est).unwrap_or(u32::MAX)
}

fn strip_forbidden_json_authority_fields(
    value: &mut serde_json::Value,
    stripped: &mut Vec<String>,
) {
    match value {
        serde_json::Value::Object(map) => {
            let mut to_remove = Vec::new();
            for key in map.keys() {
                let lower = key.to_ascii_lowercase();
                if FORBIDDEN_AUTHORITY_KEYS.contains(&lower.as_str()) {
                    to_remove.push(key.clone());
                }
            }
            for key in to_remove {
                map.remove(&key);
                if !stripped.contains(&key) {
                    stripped.push(key);
                }
            }
            for child in map.values_mut() {
                strip_forbidden_json_authority_fields(child, stripped);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items.iter_mut() {
                strip_forbidden_json_authority_fields(item, stripped);
            }
        }
        _ => {}
    }
}

fn sanitize_advisory_content(
    raw_content: &str,
    require_structured_json: bool,
) -> Result<(String, Option<serde_json::Value>, Vec<String>), LocalInferenceError> {
    let mut stripped = Vec::new();

    if let Ok(mut parsed_json) = serde_json::from_str::<serde_json::Value>(raw_content.trim()) {
        strip_forbidden_json_authority_fields(&mut parsed_json, &mut stripped);
        let serialized = serde_json::to_string(&parsed_json).map_err(|e| {
            LocalInferenceError::MalformedResponse(format!("failed to encode sanitized JSON: {e}"))
        })?;
        return Ok((serialized, Some(parsed_json), stripped));
    }

    if require_structured_json {
        return Err(LocalInferenceError::MalformedResponse(
            "structured JSON output was requested, but model response content was not valid JSON"
                .to_string(),
        ));
    }

    let mut sanitized_lines = Vec::new();
    for line in raw_content.lines() {
        let lower = line.to_ascii_lowercase();
        let mut matched_marker = None;
        for &marker in FORBIDDEN_AUTHORITY_TEXT_MARKERS {
            if lower.contains(marker) {
                matched_marker = Some(marker);
                break;
            }
        }
        if let Some(marker) = matched_marker {
            if !stripped.iter().any(|s| s == marker) {
                stripped.push(marker.to_string());
            }
            sanitized_lines.push("[non-authoritative assertion stripped]".to_string());
        } else {
            sanitized_lines.push(line.to_string());
        }
    }
    Ok((sanitized_lines.join("\n"), None, stripped))
}

fn map_http_error(err: LoopbackHttpError) -> LocalInferenceError {
    match err {
        LoopbackHttpError::NonLoopbackEndpointRejected(msg) => {
            LocalInferenceError::NonLoopbackEndpointRejected(msg)
        }
        LoopbackHttpError::RequestTooLarge { actual, limit } => {
            LocalInferenceError::ResourceLimitExceeded(format!(
                "request size {actual} bytes exceeds max_request_bytes {limit}"
            ))
        }
        LoopbackHttpError::Cancelled => LocalInferenceError::Cancelled,
        LoopbackHttpError::TimedOut => LocalInferenceError::TimedOut,
        LoopbackHttpError::RedirectForbidden { status, location } => {
            LocalInferenceError::RedirectForbidden { status, location }
        }
        LoopbackHttpError::ResponseTooLarge { limit } => {
            LocalInferenceError::ResponseTooLarge { limit }
        }
        LoopbackHttpError::MalformedResponse(msg) => LocalInferenceError::MalformedResponse(msg),
        LoopbackHttpError::EndpointUnavailable(msg) => {
            LocalInferenceError::EndpointUnavailable(msg)
        }
    }
}

/// Read-only CLI entrypoint for `decapod infer qualify-local`.
/// Performs zero repository or `.decapod/` mutations and always reports
/// `grants_readiness = false` and `grants_authority = false`.
pub(crate) fn run_infer_qualify_local_cli(cli: InferQualifyLocalCli) -> Result<(), DecapodError> {
    let dialect =
        LocalProviderDialect::from_str(&cli.dialect).map_err(DecapodError::ValidationError)?;
    let config = LocalEndpointConfig {
        dialect,
        base_url: cli.endpoint,
        requested_model: cli.model,
        expected_revision: cli.revision,
        expected_digest: cli.digest,
        allow_remote_fallback: false,
        limits: LocalResourceLimits {
            timeout_ms: cli.timeout_ms,
            ..LocalResourceLimits::default()
        },
    };
    let client = LocalInferenceClient::new();
    let cancel = Cancellation::default();
    let report = client.qualify_local_endpoint(&config, cli.probe_only, &cancel);

    if cli.format == "json" {
        let encoded = serde_json::to_string_pretty(&report).map_err(|e| {
            DecapodError::ValidationError(format!(
                "failed to serialize local inference qualification report: {e}"
            ))
        })?;
        println!("{encoded}");
    } else {
        println!(
            "Local inference qualification: {}",
            if report.qualified {
                "QUALIFIED (advisory only; grants_readiness=false)"
            } else {
                "NOT QUALIFIED"
            }
        );
        println!("Dialect: {}", report.dialect);
        println!("Model: {}", report.requested_model);
        if let Some(ref origin) = report.endpoint_origin {
            println!("Endpoint: {origin}");
        }
        if let Some(ref obs) = report.observation {
            println!("Digest match: {:?}", obs.digest_match);
            println!(
                "Capabilities: chat={:?} json={:?} tools={:?}",
                obs.capabilities.chat_completions,
                obs.capabilities.structured_json_output,
                obs.capabilities.tool_calling
            );
        }
        if let Some(ref err) = report.error {
            println!("Error: {} ({})", err.code, err.message);
        }
        println!("Grants authority: {}", report.grants_authority);
        println!("Grants readiness: {}", report.grants_readiness);
    }

    if let Some(err) = report.error {
        return Err(DecapodError::ValidationError(err.message));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_evidence_state_maps_to_canonical_knowledge_status() {
        assert_eq!(
            TypedEvidenceState::Proposed.to_knowledge_status(),
            KnowledgeStatus::InferredHypothesized
        );
        assert_eq!(
            TypedEvidenceState::Observed.to_knowledge_status(),
            KnowledgeStatus::Observed
        );
        assert_eq!(
            TypedEvidenceState::Tested.to_knowledge_status(),
            KnowledgeStatus::IndependentlyVerified
        );
        assert_eq!(
            TypedEvidenceState::ProvedUnderAssumptions {
                assumptions: vec!["bounded-inputs".to_string()],
            }
            .to_knowledge_status(),
            KnowledgeStatus::IndependentlyVerified
        );
        assert_eq!(
            TypedEvidenceState::Disproved.to_knowledge_status(),
            KnowledgeStatus::Refuted
        );
        assert_eq!(
            TypedEvidenceState::Unknown.to_knowledge_status(),
            KnowledgeStatus::UnknownUnavailable
        );
    }

    #[test]
    fn config_validation_rejects_remote_fallback_non_loopback_and_bad_digest() {
        let mut cfg = LocalEndpointConfig {
            dialect: LocalProviderDialect::OpenAiCompatible,
            base_url: "http://127.0.0.1:8000".to_string(),
            requested_model: "local-open-weight-test-7b".to_string(),
            expected_revision: None,
            expected_digest: None,
            allow_remote_fallback: true,
            limits: LocalResourceLimits::default(),
        };
        assert_eq!(
            cfg.validate().unwrap_err(),
            LocalInferenceError::RemoteFallbackForbidden
        );

        cfg.allow_remote_fallback = false;
        cfg.base_url = "https://api.example.invalid/v1".to_string();
        assert!(matches!(
            cfg.validate().unwrap_err(),
            LocalInferenceError::NonLoopbackEndpointRejected(_)
        ));

        cfg.base_url = "http://127.0.0.1:8000".to_string();
        cfg.expected_digest = Some("sha256:NOT_VALID_HEX".to_string());
        assert!(matches!(
            cfg.validate().unwrap_err(),
            LocalInferenceError::ModelOrDigestMismatch { .. }
        ));
    }

    #[test]
    fn sanitize_advisory_content_strips_self_authorization_fields_from_json_and_text() {
        let raw_json = r#"{"summary":"advisory note","publication_ready":true,"grants_authority":true,"nested":{"grants_readiness":true,"keep":42}}"#;
        let (sanitized, json_val, stripped) = sanitize_advisory_content(raw_json, true).unwrap();
        let val = json_val.expect("parsed JSON");
        assert!(val.get("publication_ready").is_none());
        assert!(val.get("grants_authority").is_none());
        assert!(val["nested"].get("grants_readiness").is_none());
        assert_eq!(val["nested"]["keep"], 42);
        assert!(!sanitized.contains("publication_ready"));
        assert!(stripped.iter().any(|k| k == "publication_ready"));
        assert!(stripped.iter().any(|k| k == "grants_authority"));
        assert!(stripped.iter().any(|k| k == "grants_readiness"));

        let raw_text = "Proposed patch looks concise.\npublication_ready: true\nCheck unit tests.";
        let (text_out, none_json, text_stripped) =
            sanitize_advisory_content(raw_text, false).unwrap();
        assert!(none_json.is_none());
        assert!(!text_out.contains("publication_ready"));
        assert!(text_stripped.iter().any(|k| k == "publication_ready"));
    }

    #[test]
    fn resource_limits_narrowing_never_loosens_bounds() {
        let base = LocalResourceLimits {
            timeout_ms: 5_000,
            max_request_bytes: 16_384,
            max_response_bytes: 32_768,
            max_output_tokens: 256,
            max_context_tokens: 4_096,
            max_concurrent_requests: 2,
        };
        let requested = LocalResourceLimits {
            timeout_ms: 60_000,
            max_request_bytes: 4_096,
            max_response_bytes: 1_000_000,
            max_output_tokens: 128,
            max_context_tokens: 32_768,
            max_concurrent_requests: 8,
        };
        let effective = base.narrowed_by(&requested);
        assert_eq!(effective.timeout_ms, 5_000);
        assert_eq!(effective.max_request_bytes, 4_096);
        assert_eq!(effective.max_response_bytes, 32_768);
        assert_eq!(effective.max_output_tokens, 128);
        assert_eq!(effective.max_context_tokens, 4_096);
        assert_eq!(effective.max_concurrent_requests, 2);
    }
}
