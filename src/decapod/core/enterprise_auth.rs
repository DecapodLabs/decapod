//! Vendor-neutral enterprise workforce & non-human agent authentication
//! (`decapod auth`) and strictly read-only effective runtime configuration
//! (`decapod config effective`) (#2483).
//!
//! Security & Boundary Invariants:
//! - Canonical schemas: `decapod.principal.v1`, `decapod.auth-session.v1`,
//!   `decapod.effective-config.v1`, and `decapod.secret.ref.v1`.
//! - Non-human agents (`NonHumanAgent`) and workloads (`Workload`) strictly
//!   enforce `zero_static_keys = true`, bounded short-lived lifetimes, and
//!   Ed25519 RFC 9449 DPoP proof-of-possession binding (`cloud_dpop`). Static
//!   long-lived API keys fail closed with `AUTH_STATIC_KEY_FORBIDDEN`.
//! - Local session custody resides strictly outside any repository checkout
//!   with mode `0600` (and `0700` parent directories), refusing symlinks and
//!   group/world-accessible permissions.
//! - Plaintext access tokens, refresh tokens, assertions, and secret values
//!   are never emitted to stdout, stderr, JSON, RPC responses, Debug output,
//!   or logs.
//! - `auth status`, `auth whoami`, and `config effective` (CLI + session-free
//!   read-only RPCs `auth.status`, `auth.whoami`, `config.effective`) maintain
//!   physical zero-write invariance and zero network egress.
//! - Offline local-first Decapod workflows operate cleanly with zero account
//!   or network requirement when configured in local mode.
//! - `decapod config effective` is explicitly read-only: administrative org,
//!   billing, and identity provider mutation surfaces are excluded.

use crate::cli::{BackendType, DecapodProjectConfig};
use crate::core::cloud_dpop::{DeviceKeyStore, verify_dpop_proof};
use crate::core::error::DecapodError;
use crate::core::fs_permissions::ensure_private_dir;
use crate::core::repo_identity::resolve_repository_identity;
use crate::core::trust_egress::scan_for_credential_leaks;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

pub const AUTH_SESSION_SCHEMA_VERSION: &str = "decapod.auth-session.v1";
pub const PRINCIPAL_SCHEMA_VERSION: &str = "decapod.principal.v1";
pub const EFFECTIVE_CONFIG_SCHEMA_VERSION: &str = "decapod.effective-config.v1";
pub const SECRET_REF_SCHEMA_VERSION: &str = "decapod.secret.ref.v1";

/// Optional environment override for the outside-repository enterprise auth
/// custody directory (still strictly verified to reside outside repository trees).
pub const ENTERPRISE_AUTH_SESSION_DIR_ENV: &str = "DECAPOD_AUTH_SESSION_DIR";
/// Optional environment override for canonical enterprise auth origin scoping.
pub const ENTERPRISE_AUTH_ORIGIN_ENV: &str = "DECAPOD_AUTH_ORIGIN";
/// Optional test-only deterministic clock override in Unix seconds.
pub const ENTERPRISE_AUTH_NOW_EPOCH_ENV: &str = "DECAPOD_AUTH_NOW_EPOCH";

pub const DEFAULT_SESSION_TTL_SECONDS: i64 = 3_600;
pub const MAX_NON_HUMAN_TTL_SECONDS: i64 = 8 * 3_600;
pub const MAX_HUMAN_TTL_SECONDS: i64 = 24 * 3_600;
pub const DEFAULT_STEP_UP_TTL_SECONDS: i64 = 900;
pub const MAX_STEP_UP_TTL_SECONDS: i64 = 3_600;
pub const DEFAULT_REVOCATION_MAX_STALENESS_SECONDS: i64 = 300;

pub const ERR_STATIC_KEY_FORBIDDEN: &str = "AUTH_STATIC_KEY_FORBIDDEN";
pub const ERR_PRINCIPAL_REVOKED: &str = "AUTH_PRINCIPAL_REVOKED";
pub const ERR_SESSION_EXPIRED: &str = "AUTH_SESSION_EXPIRED";
pub const ERR_SCOPE_MISMATCH: &str = "AUTH_SCOPE_MISMATCH";
pub const ERR_SESSION_PATH_FORBIDDEN: &str = "AUTH_SESSION_PATH_FORBIDDEN";
pub const ERR_SESSION_INSECURE_PERMISSIONS: &str = "AUTH_SESSION_INSECURE_PERMISSIONS";
pub const ERR_SESSION_SYMLINK_REJECTED: &str = "AUTH_SESSION_SYMLINK_REJECTED";
pub const ERR_SESSION_MISSING: &str = "AUTH_SESSION_MISSING";
pub const ERR_DELEGATING_HUMAN_REQUIRED: &str = "AUTH_DELEGATING_HUMAN_REQUIRED";
pub const ERR_DPOP_BINDING_REQUIRED: &str = "AUTH_DPOP_BINDING_REQUIRED";
pub const ERR_AAL2_REQUIRED: &str = "AUTH_AAL2_REQUIRED";
pub const ERR_STEP_UP_FAILED: &str = "AUTH_STEP_UP_FAILED";
pub const ERR_REVOCATION_UNAVAILABLE: &str = "AUTH_REVOCATION_UNAVAILABLE";
pub const ERR_REVOCATION_SUBJECT_COVERAGE_MISSING: &str = "REVOCATION_SUBJECT_COVERAGE_MISSING";
pub const ERR_REVOCATION_DELEGATOR_COVERAGE_MISSING: &str = "REVOCATION_DELEGATOR_COVERAGE_MISSING";
pub const ERR_REVOCATION_COVERAGE_STALE_OR_REGRESSED: &str =
    "REVOCATION_COVERAGE_STALE_OR_REGRESSED";
pub const ERR_EFFECTIVE_CONFIG_SECRET_LEAK: &str = "EFFECTIVE_CONFIG_SECRET_LEAK_REJECTED";

const STATIC_API_KEY_PREFIXES: &[&str] = &[
    "sk-",
    "sk_live_",
    "sk_test_",
    "ghp_",
    "gho_",
    "github_pat_",
    "ak_live_",
    "ak_test_",
    "pat_",
    "api_key_",
    "apikey_",
    "static_key_",
    "static-key-",
];

const FORBIDDEN_OUTPUT_SECRET_KEYS: &[&str] = &[
    "access_token",
    "refresh_token",
    "id_token",
    "session_token",
    "step_up_token",
    "api_key",
    "apikey",
    "client_secret",
    "private_key",
    "pkcs8",
    "pkcs8_b64url",
    "pkce_verifier",
    "password",
    "secret_value",
    "raw_secret",
    "plaintext_secret",
    "bearer_token",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum PrincipalKind {
    #[clap(name = "human")]
    Human,
    #[clap(name = "non-human-agent", alias = "non_human_agent")]
    NonHumanAgent,
    #[clap(name = "workload")]
    Workload,
}

impl PrincipalKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Human => "human",
            Self::NonHumanAgent => "non_human_agent",
            Self::Workload => "workload",
        }
    }

    pub const fn is_non_human(self) -> bool {
        matches!(self, Self::NonHumanAgent | Self::Workload)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum PrincipalRole {
    #[clap(name = "admin")]
    Admin,
    #[clap(name = "contributor")]
    Contributor,
    #[clap(name = "observer")]
    Observer,
}

impl PrincipalRole {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::Contributor => "contributor",
            Self::Observer => "observer",
        }
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, clap::ValueEnum,
)]
#[serde(rename_all = "snake_case")]
pub enum AssuranceLevel {
    #[clap(name = "aal1")]
    Aal1,
    #[clap(name = "aal2")]
    Aal2,
}

impl AssuranceLevel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Aal1 => "aal1",
            Self::Aal2 => "aal2",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum AuthFlowMode {
    #[clap(name = "device")]
    Device,
    #[clap(name = "pkce")]
    Pkce,
    #[clap(name = "workload")]
    Workload,
}

impl AuthFlowMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Device => "device",
            Self::Pkce => "pkce",
            Self::Workload => "workload",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum AuthCredentialType {
    #[clap(name = "oidc-pkce", alias = "oidc_pkce")]
    OidcPkce,
    #[clap(name = "oidc-device", alias = "oidc_device")]
    OidcDevice,
    #[clap(name = "saml-pkce", alias = "saml_pkce")]
    SamlPkce,
    #[clap(name = "oidc-jwt", alias = "oidc_jwt")]
    OidcJwt,
    #[clap(name = "spiffe-svid", alias = "spiffe_svid")]
    SpiffeSvid,
    #[clap(name = "x509-client-cert", alias = "x509_client_cert")]
    X509ClientCert,
    #[clap(name = "static-api-key", alias = "static_api_key")]
    StaticApiKey,
}

impl AuthCredentialType {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OidcPkce => "oidc_pkce",
            Self::OidcDevice => "oidc_device",
            Self::SamlPkce => "saml_pkce",
            Self::OidcJwt => "oidc_jwt",
            Self::SpiffeSvid => "spiffe_svid",
            Self::X509ClientCert => "x509_client_cert",
            Self::StaticApiKey => "static_api_key",
        }
    }

    pub const fn is_short_lived_workload_credential(self) -> bool {
        matches!(
            self,
            Self::OidcJwt | Self::SpiffeSvid | Self::X509ClientCert
        )
    }

    pub const fn is_human_workforce_credential(self) -> bool {
        matches!(self, Self::OidcPkce | Self::OidcDevice | Self::SamlPkce)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackendMode {
    Local,
    Remote,
}

impl BackendMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Remote => "remote",
        }
    }

    pub fn from_backend_type(backend: BackendType) -> Self {
        if backend.is_cloud() {
            Self::Remote
        } else {
            Self::Local
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryPolicyMode {
    ObserveOnly,
    OperatorGovernedExecute,
    AutonomousHookDelivery,
}

impl DeliveryPolicyMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ObserveOnly => "observe_only",
            Self::OperatorGovernedExecute => "operator_governed_execute",
            Self::AutonomousHookDelivery => "autonomous_hook_delivery",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteObservationStatus {
    Observed,
    Unobserved,
    Unavailable,
}

impl RemoteObservationStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Observed => "observed",
            Self::Unobserved => "unobserved",
            Self::Unavailable => "unavailable",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RevocationStatus {
    Valid,
    Revoked,
    Unobserved,
    Unavailable,
}

impl RevocationStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Valid => "valid",
            Self::Revoked => "revoked",
            Self::Unobserved => "unobserved",
            Self::Unavailable => "unavailable",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthSessionState {
    LocalOffline,
    Unauthenticated,
    Active,
    Expired,
    Revoked,
    ScopeMismatch,
    StepUpRequired,
}

impl AuthSessionState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LocalOffline => "local_offline",
            Self::Unauthenticated => "unauthenticated",
            Self::Active => "active",
            Self::Expired => "expired",
            Self::Revoked => "revoked",
            Self::ScopeMismatch => "scope_mismatch",
            Self::StepUpRequired => "step_up_required",
        }
    }
}

/// Canonical vendor-neutral principal identity (`decapod.principal.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrincipalV1 {
    pub schema: String,
    pub kind: PrincipalKind,
    pub subject_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegating_human: Option<String>,
    pub idp: String,
    pub role: PrincipalRole,
    #[serde(default)]
    pub org_scopes: Vec<String>,
    #[serde(default)]
    pub repo_scopes: Vec<String>,
    pub aal: AssuranceLevel,
    pub expires_at_epoch: i64,
    pub expires_at: String,
    pub revocation_epoch: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegator_revocation_epoch: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dpop_jkt: Option<String>,
    pub zero_static_keys: bool,
}

/// Non-secret secret-slot descriptor (`decapod.secret.ref.v1`).
/// Carries slot names and availability only; never carries plaintext secret values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretRefV1 {
    #[serde(default = "default_secret_ref_schema")]
    pub schema: String,
    pub slot_name: String,
    pub scope: String,
    pub configured: bool,
    pub source: String,
}

fn default_secret_ref_schema() -> String {
    SECRET_REF_SCHEMA_VERSION.to_string()
}

/// Optional non-secret runtime assurance public key identity and protection posture
/// surfaced on `EffectiveConfigV1` for hosted backends (`backend = "darkmatter"`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EffectiveAssuranceConfig {
    pub mode: String,
    pub protection_state: String,
    pub scope_id: String,
    pub key_id: String,
    pub key_epoch: u64,
    pub sig_alg: String,
    pub public_key_encoding: String,
    pub public_key_b64: String,
    pub public_key_fingerprint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_digest: Option<String>,
    #[serde(default)]
    pub revocation_epoch: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tenant_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pq_public_key_b64: Option<String>,
}

impl EffectiveAssuranceConfig {
    /// Convert this runtime assurance identity into a pinned offline trust root.
    pub fn to_pinned_trust_root(
        &self,
        tenant_id: &str,
        project_id: &str,
    ) -> crate::core::admission_receipt::PinnedTrustRoot {
        let lifecycle_state = match self.protection_state.as_str() {
            "protected" => "active",
            "revoked" => "revoked",
            "suspended" => "suspended",
            "superseded" => "superseded",
            other => other,
        };
        crate::core::admission_receipt::PinnedTrustRoot {
            tenant_id: self
                .tenant_id
                .clone()
                .unwrap_or_else(|| tenant_id.to_string()),
            project_id: project_id.to_string(),
            scope_id: self.scope_id.clone(),
            key_id: self.key_id.clone(),
            active_epoch: self.key_epoch,
            min_accepted_epoch: self.revocation_epoch.max(self.key_epoch),
            lifecycle_state: lifecycle_state.to_string(),
            sig_alg: self.sig_alg.clone(),
            public_key_encoding: self.public_key_encoding.clone(),
            public_key_b64: self.public_key_b64.clone(),
            public_key_fingerprint: self.public_key_fingerprint.clone(),
            policy_digest: self.policy_digest.clone(),
            pq_public_key_b64: self.pq_public_key_b64.clone(),
        }
    }
}

/// Optional authenticated remote backend effective-policy projection snapshot.
/// Strictly validated to contain zero plaintext secret values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoteEffectivePolicySnapshot {
    #[serde(default)]
    pub delivery_mode: Option<DeliveryPolicyMode>,
    #[serde(default)]
    pub pii_guard_mode: Option<String>,
    #[serde(default)]
    pub egress_default_deny: Option<bool>,
    #[serde(default)]
    pub allowed_egress_hosts: Vec<String>,
    #[serde(default)]
    pub secret_refs: Vec<SecretRefV1>,
    #[serde(default)]
    pub read_only_observation_enabled: Option<bool>,
    #[serde(default)]
    pub intake_enabled: Option<bool>,
    #[serde(default)]
    pub principal_role_override: Option<PrincipalRole>,
    #[serde(default)]
    pub require_aal2_for_mutations: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assurance: Option<EffectiveAssuranceConfig>,
}

/// Persisted outside-repository enterprise session record.
/// Plaintext credentials live strictly in mode-0600 files outside repositories
/// and are redacted in `Debug` and zeroized on `Drop`.
#[derive(Clone, Serialize, Deserialize)]
pub struct StoredAuthSession {
    pub schema: String,
    pub session_id: String,
    pub principal: PrincipalV1,
    pub flow_mode: AuthFlowMode,
    pub credential_type: AuthCredentialType,
    pub zero_static_keys: bool,
    pub issued_at_epoch: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_up_verified_at_epoch: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_up_expires_at_epoch: Option<i64>,
    pub scope_origin: String,
    pub scope_repository: String,
    access_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    refresh_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dpop_jkt: Option<String>,
    #[serde(default)]
    pub revoked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_policy_snapshot: Option<RemoteEffectivePolicySnapshot>,
}

impl Drop for StoredAuthSession {
    fn drop(&mut self) {
        zeroize_string(&mut self.access_token);
        if let Some(ref mut rt) = self.refresh_token {
            zeroize_string(rt);
        }
    }
}

impl fmt::Debug for StoredAuthSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredAuthSession")
            .field("schema", &self.schema)
            .field("session_id", &self.session_id)
            .field("principal", &self.principal)
            .field("flow_mode", &self.flow_mode)
            .field("credential_type", &self.credential_type)
            .field("zero_static_keys", &self.zero_static_keys)
            .field("issued_at_epoch", &self.issued_at_epoch)
            .field("scope_origin", &self.scope_origin)
            .field("scope_repository", &self.scope_repository)
            .field("access_token", &"[REDACTED]")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("dpop_jkt", &self.dpop_jkt)
            .field("revoked", &self.revoked)
            .finish()
    }
}

impl StoredAuthSession {
    pub fn effective_aal(&self, now_epoch: i64) -> AssuranceLevel {
        match self.principal.aal {
            AssuranceLevel::Aal1 => AssuranceLevel::Aal1,
            AssuranceLevel::Aal2 => {
                if let Some(exp) = self.step_up_expires_at_epoch
                    && now_epoch >= exp
                {
                    return AssuranceLevel::Aal1;
                }
                AssuranceLevel::Aal2
            }
        }
    }

    pub fn is_expired(&self, now_epoch: i64) -> bool {
        now_epoch >= self.principal.expires_at_epoch
    }

    pub fn step_up_active(&self, now_epoch: i64) -> bool {
        self.effective_aal(now_epoch) == AssuranceLevel::Aal2
    }

    pub fn public_principal(&self, now_epoch: i64) -> PrincipalV1 {
        let mut p = self.principal.clone();
        p.aal = self.effective_aal(now_epoch);
        p
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionStorePosture {
    pub outside_repository: bool,
    pub exists: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permissions_mode: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthStatusReport {
    pub schema: String,
    pub read_only: bool,
    pub authenticated: bool,
    pub backend_mode: BackendMode,
    pub offline_local_first: bool,
    pub network_egress_performed: bool,
    pub state: AuthSessionState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub principal: Option<PrincipalV1>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow_mode: Option<AuthFlowMode>,
    pub zero_static_keys_enforced: bool,
    pub dpop_bound: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dpop_jkt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aal: Option<AssuranceLevel>,
    pub step_up_active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_up_expires_at: Option<String>,
    pub session_store: SessionStorePosture,
    pub revocation_status: RevocationStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_code: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthWhoamiReport {
    pub schema: String,
    pub read_only: bool,
    pub authenticated: bool,
    pub backend_mode: BackendMode,
    pub offline_local_first: bool,
    pub network_egress_performed: bool,
    pub dpop_bound: bool,
    pub scope_verified: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub principal: Option<PrincipalV1>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthLoginReport {
    pub schema: String,
    pub authenticated: bool,
    pub flow_mode: AuthFlowMode,
    pub credential_type: AuthCredentialType,
    pub zero_static_keys: bool,
    pub dpop_bound: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dpop_jkt: Option<String>,
    pub session_store: SessionStorePosture,
    pub principal: PrincipalV1,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthStepUpReport {
    pub schema: String,
    pub step_up_verified: bool,
    pub challenge_id: String,
    pub method: String,
    pub previous_aal: AssuranceLevel,
    pub current_aal: AssuranceLevel,
    pub step_up_expires_at_epoch: i64,
    pub step_up_expires_at: String,
    pub principal: PrincipalV1,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthRevocationReport {
    pub schema: String,
    pub verified_valid: bool,
    pub revocation_status: RevocationStatus,
    pub local_custody_invalidated: bool,
    pub principal_revocation_epoch: Option<u64>,
    pub observed_principal_epoch: Option<u64>,
    pub delegator_revocation_epoch: Option<u64>,
    pub observed_delegator_epoch: Option<u64>,
    #[serde(default)]
    pub coverage_complete: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_at_epoch: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_code: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthLogoutReport {
    pub schema: String,
    pub logged_out: bool,
    pub session_removed: bool,
    pub dpop_key_removed: bool,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectiveConfigRepositorySummary {
    pub product_name: String,
    pub base_branch: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_identity: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectiveConfigBackendSummary {
    pub mode: BackendMode,
    pub offline_local_first: bool,
    pub network_egress_performed: bool,
    pub remote_policy_status: RemoteObservationStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectiveConfigPrincipalSummary {
    pub authenticated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<PrincipalKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegating_human: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<PrincipalRole>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aal: Option<AssuranceLevel>,
    pub dpop_bound: bool,
    pub revocation_status: RevocationStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectiveConfigDeliveryPolicy {
    pub mode: DeliveryPolicyMode,
    pub source: String,
    pub security_enforcement_profile: String,
    pub require_causal_witness: bool,
    pub require_aal2_for_mutations: bool,
    #[serde(default)]
    pub protected_paths: Vec<String>,
    #[serde(default)]
    pub approval_categories: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectiveConfigDataGovernance {
    pub egress_default_deny: bool,
    #[serde(default)]
    pub allowed_egress_hosts: Vec<String>,
    pub pii_guard_mode: String,
    pub credential_isolation_enforced: bool,
    pub zero_static_non_human_keys: bool,
    #[serde(default)]
    pub secret_refs: Vec<SecretRefV1>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectiveConfigObservationCapabilities {
    pub read_only_observation_enabled: bool,
    pub intake_enabled: bool,
    pub remote_observation_status: RemoteObservationStatus,
    pub offline_local_first_intact: bool,
    #[serde(default)]
    pub declared_capabilities: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectiveConfigAdminBoundary {
    pub cli_admin_mutations_allowed: bool,
    pub control_plane_note: String,
}

/// Strictly read-only merged effective runtime configuration (`decapod.effective-config.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectiveConfigV1 {
    pub schema: String,
    pub read_only: bool,
    pub mutations_supported: bool,
    pub repository: EffectiveConfigRepositorySummary,
    pub backend: EffectiveConfigBackendSummary,
    pub principal: EffectiveConfigPrincipalSummary,
    pub delivery_policy: EffectiveConfigDeliveryPolicy,
    pub data_governance: EffectiveConfigDataGovernance,
    pub observation_capabilities: EffectiveConfigObservationCapabilities,
    pub admin_boundary: EffectiveConfigAdminBoundary,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assurance: Option<EffectiveAssuranceConfig>,
}

#[derive(Debug, Clone)]
pub struct AuthLoginInput {
    pub idp: String,
    pub mode: AuthFlowMode,
    pub principal_kind: Option<PrincipalKind>,
    pub subject_id: Option<String>,
    pub delegating_human: Option<String>,
    pub role: PrincipalRole,
    pub org_scopes: Vec<String>,
    pub repo_scopes: Vec<String>,
    pub aal: AssuranceLevel,
    pub ttl_seconds: i64,
    pub revocation_epoch: u64,
    pub delegator_revocation_epoch: Option<u64>,
    pub credential_type: Option<AuthCredentialType>,
    pub assertion_payload: Option<String>,
    pub origin_override: Option<String>,
    pub remote_policy_snapshot: Option<RemoteEffectivePolicySnapshot>,
    pub now_epoch: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct AuthStepUpInput {
    pub challenge_id: Option<String>,
    pub method: String,
    pub assertion_payload: String,
    pub ttl_seconds: i64,
    pub now_epoch: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RevocationFeed {
    #[serde(default)]
    pub principal_epochs: BTreeMap<String, u64>,
    #[serde(default)]
    pub delegator_epochs: BTreeMap<String, u64>,
    #[serde(default)]
    pub revoked_subjects: Vec<String>,
    #[serde(default)]
    pub principal_epoch: Option<u64>,
    #[serde(default)]
    pub delegator_epoch: Option<u64>,
    #[serde(default)]
    pub observed_at_epoch: Option<i64>,
    #[serde(default)]
    pub authority_observed: bool,
    /// When true, subject-scoped epoch maps are strictly required and unscoped scalar
    /// fallback fields cannot satisfy missing per-subject coverage (#2483).
    #[serde(default)]
    pub require_subject_scoped_coverage: bool,
    /// Optional maximum age in seconds for `observed_at_epoch` relative to current time.
    /// Defaults to `DEFAULT_REVOCATION_MAX_STALENESS_SECONDS` when `observed_at_epoch` is set.
    #[serde(default)]
    pub max_staleness_seconds: Option<i64>,
}

#[derive(Debug, Clone, Default)]
pub struct EffectiveConfigQuery {
    pub offline: bool,
    pub remote_snapshot_path: Option<PathBuf>,
    pub now_epoch: Option<i64>,
}

#[derive(Debug, Clone)]
struct RepositoryScope {
    backend_mode: BackendMode,
    scope_origin: String,
    scope_repository: String,
    repo_identity: Option<String>,
    config: Option<DecapodProjectConfig>,
}

/// Outside-repository mode-0600 session custody store for enterprise auth.
#[derive(Debug, Clone)]
pub struct EnterpriseSessionStore {
    scope_origin: String,
    scope_repository: String,
    base_dir: PathBuf,
    file_path: PathBuf,
    dpop_dir: PathBuf,
}

impl EnterpriseSessionStore {
    pub fn for_project(
        project_root: &Path,
        scope_origin: &str,
        scope_repository: &str,
    ) -> Result<Self, DecapodError> {
        let base_dir = enterprise_auth_root_dir(project_root)?;
        Self::with_root_dir(project_root, scope_origin, scope_repository, &base_dir)
    }

    pub fn with_root_dir(
        project_root: &Path,
        scope_origin: &str,
        scope_repository: &str,
        base_dir: &Path,
    ) -> Result<Self, DecapodError> {
        verify_outside_repository(project_root, base_dir)?;
        let scope_key = scope_hash(scope_origin, scope_repository);
        let file_path = base_dir.join(format!("{scope_key}.auth-session.json"));
        let dpop_dir = base_dir.join("dpop-keys");
        Ok(Self {
            scope_origin: scope_origin.trim_end_matches('/').to_string(),
            scope_repository: scope_repository.trim().to_string(),
            base_dir: base_dir.to_path_buf(),
            file_path,
            dpop_dir,
        })
    }

    pub fn file_path(&self) -> &Path {
        &self.file_path
    }

    pub fn dpop_store(&self, project_root: &Path) -> Result<DeviceKeyStore, DecapodError> {
        DeviceKeyStore::with_root_dir(
            &self.scope_origin,
            &self.scope_repository,
            project_root,
            &self.dpop_dir,
        )
    }

    /// Inspect session file custody posture without creating or mutating any files.
    pub fn posture(&self, project_root: &Path) -> SessionStorePosture {
        let outside_repository = verify_outside_repository(project_root, &self.base_dir).is_ok();
        match fs::symlink_metadata(&self.file_path) {
            Ok(meta) => {
                #[cfg(unix)]
                let permissions_mode = Some(format!("{:04o}", meta.permissions().mode() & 0o777));
                #[cfg(not(unix))]
                let permissions_mode = None;
                SessionStorePosture {
                    outside_repository,
                    exists: true,
                    permissions_mode,
                }
            }
            Err(_) => SessionStorePosture {
                outside_repository,
                exists: false,
                permissions_mode: None,
            },
        }
    }

    /// Strictly read-only session load. Creates zero files or directories.
    pub fn load_readonly(&self) -> Result<Option<StoredAuthSession>, DecapodError> {
        let meta = match fs::symlink_metadata(&self.file_path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(DecapodError::IoError(err)),
        };
        if meta.file_type().is_symlink() {
            return Err(DecapodError::ValidationError(format!(
                "{ERR_SESSION_SYMLINK_REJECTED}: enterprise auth session path must not be a symlink"
            )));
        }
        #[cfg(unix)]
        {
            let mode = meta.permissions().mode() & 0o777;
            if (mode & 0o077) != 0 {
                return Err(DecapodError::ValidationError(format!(
                    "{ERR_SESSION_INSECURE_PERMISSIONS}: enterprise auth session store has mode {mode:03o}; expected 0600"
                )));
            }
        }
        let raw = fs::read_to_string(&self.file_path).map_err(DecapodError::IoError)?;
        let record: StoredAuthSession = serde_json::from_str(&raw).map_err(|_| {
            DecapodError::ValidationError(
                "AUTH_SESSION_CORRUPT: stored enterprise auth session payload is invalid".into(),
            )
        })?;
        if record.schema != AUTH_SESSION_SCHEMA_VERSION
            || record.principal.schema != PRINCIPAL_SCHEMA_VERSION
        {
            return Err(DecapodError::ValidationError(
                "AUTH_SESSION_CORRUPT: unsupported enterprise auth session schema version".into(),
            ));
        }
        if record.scope_origin != self.scope_origin
            || record.scope_repository != self.scope_repository
        {
            return Err(DecapodError::ValidationError(format!(
                "{ERR_SCOPE_MISMATCH}: stored enterprise auth session belongs to a different origin or repository scope"
            )));
        }
        if record.principal.kind.is_non_human() {
            if !record.zero_static_keys
                || !record.principal.zero_static_keys
                || record.credential_type == AuthCredentialType::StaticApiKey
            {
                return Err(DecapodError::ValidationError(format!(
                    "{ERR_STATIC_KEY_FORBIDDEN}: non-human principals strictly require zero_static_keys = true"
                )));
            }
            if record.dpop_jkt.is_none() || record.principal.dpop_jkt.is_none() {
                return Err(DecapodError::ValidationError(format!(
                    "{ERR_DPOP_BINDING_REQUIRED}: non-human session is missing required DPoP key binding"
                )));
            }
        }
        Ok(Some(record))
    }

    /// Persist a session atomically with strict `0600` permissions outside any repository.
    pub fn save(&self, session: &StoredAuthSession) -> Result<(), DecapodError> {
        let parent = self.file_path.parent().ok_or_else(|| {
            DecapodError::PathError("invalid enterprise auth session path".into())
        })?;
        ensure_private_dir(parent).map_err(DecapodError::IoError)?;
        if let Ok(meta) = fs::symlink_metadata(&self.file_path)
            && meta.file_type().is_symlink()
        {
            return Err(DecapodError::ValidationError(format!(
                "{ERR_SESSION_SYMLINK_REJECTED}: refusing to overwrite symlinked session file"
            )));
        }
        let mut json = serde_json::to_vec_pretty(session).map_err(|e| {
            DecapodError::ValidationError(format!(
                "failed to serialize enterprise auth session: {e}"
            ))
        })?;
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let temp_path = parent.join(format!(".auth-session.tmp-{}-{nonce}", std::process::id()));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            options.mode(0o600);
            options.custom_flags(libc::O_NOFOLLOW);
        }
        let write_result = (|| -> Result<(), DecapodError> {
            let mut file = options.open(&temp_path).map_err(DecapodError::IoError)?;
            file.write_all(&json).map_err(DecapodError::IoError)?;
            file.sync_all().map_err(DecapodError::IoError)?;
            #[cfg(unix)]
            fs::set_permissions(&temp_path, fs::Permissions::from_mode(0o600))
                .map_err(DecapodError::IoError)?;
            drop(file);
            fs::rename(&temp_path, &self.file_path).map_err(DecapodError::IoError)?;
            #[cfg(unix)]
            fs::set_permissions(&self.file_path, fs::Permissions::from_mode(0o600))
                .map_err(DecapodError::IoError)?;
            Ok(())
        })();
        zeroize_bytes(&mut json);
        if write_result.is_err() {
            let _ = fs::remove_file(&temp_path);
        }
        write_result
    }

    pub fn delete(&self) -> Result<bool, DecapodError> {
        match fs::symlink_metadata(&self.file_path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(DecapodError::ValidationError(format!(
                        "{ERR_SESSION_SYMLINK_REJECTED}: refusing to remove symlink at session path"
                    )));
                }
                fs::remove_file(&self.file_path).map_err(DecapodError::IoError)?;
                Ok(true)
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(err) => Err(DecapodError::IoError(err)),
        }
    }
}

/// Fail-closed AAL2 requirement check for privileged governed operations.
pub fn require_aal2(session: &StoredAuthSession, now_epoch: i64) -> Result<(), DecapodError> {
    if session.revoked {
        return Err(DecapodError::ValidationError(format!(
            "{ERR_PRINCIPAL_REVOKED}: principal session is revoked"
        )));
    }
    if session.is_expired(now_epoch) {
        return Err(DecapodError::ValidationError(format!(
            "{ERR_SESSION_EXPIRED}: enterprise auth session has expired"
        )));
    }
    if session.effective_aal(now_epoch) != AssuranceLevel::Aal2 {
        return Err(DecapodError::ValidationError(format!(
            "{ERR_AAL2_REQUIRED}: operation requires active AAL2 step-up assurance; run `decapod auth step-up`"
        )));
    }
    Ok(())
}

/// Inspect active authentication status (read-only, zero-write, zero network egress).
pub fn auth_status(
    project_root: &Path,
    now_epoch_override: Option<i64>,
) -> Result<AuthStatusReport, DecapodError> {
    let now = resolve_now_epoch(now_epoch_override);
    let scope = resolve_repository_scope(project_root)?;
    let store = EnterpriseSessionStore::for_project(
        project_root,
        &scope.scope_origin,
        &scope.scope_repository,
    )?;
    let posture = store.posture(project_root);

    let loaded = match store.load_readonly() {
        Ok(Some(session)) => session,
        Ok(None) => {
            let offline_local_first = scope.backend_mode == BackendMode::Local;
            let state = if offline_local_first {
                AuthSessionState::LocalOffline
            } else {
                AuthSessionState::Unauthenticated
            };
            let revocation_status = if offline_local_first {
                RevocationStatus::Unobserved
            } else {
                RevocationStatus::Unavailable
            };
            let message = if offline_local_first {
                "Local-first offline mode active; zero network egress or enterprise account required."
                    .to_string()
            } else {
                "No enterprise auth session active for this repository; run `decapod auth login`."
                    .to_string()
            };
            return Ok(AuthStatusReport {
                schema: AUTH_SESSION_SCHEMA_VERSION.to_string(),
                read_only: true,
                authenticated: false,
                backend_mode: scope.backend_mode,
                offline_local_first,
                network_egress_performed: false,
                state,
                principal: None,
                flow_mode: None,
                zero_static_keys_enforced: true,
                dpop_bound: false,
                dpop_jkt: None,
                aal: None,
                step_up_active: false,
                step_up_expires_at: None,
                session_store: posture,
                revocation_status,
                reason_code: None,
                message,
            });
        }
        Err(err) => {
            let err_str = err.to_string();
            if err_str.contains(ERR_SCOPE_MISMATCH) {
                return Ok(AuthStatusReport {
                    schema: AUTH_SESSION_SCHEMA_VERSION.to_string(),
                    read_only: true,
                    authenticated: false,
                    backend_mode: scope.backend_mode,
                    offline_local_first: scope.backend_mode == BackendMode::Local,
                    network_egress_performed: false,
                    state: AuthSessionState::ScopeMismatch,
                    principal: None,
                    flow_mode: None,
                    zero_static_keys_enforced: true,
                    dpop_bound: false,
                    dpop_jkt: None,
                    aal: None,
                    step_up_active: false,
                    step_up_expires_at: None,
                    session_store: posture,
                    revocation_status: RevocationStatus::Unavailable,
                    reason_code: Some(ERR_SCOPE_MISMATCH.to_string()),
                    message:
                        "Stored session does not match this repository/origin scope (fail-closed)."
                            .to_string(),
                });
            }
            return Err(err);
        }
    };

    // Verify DPoP key continuity read-only when DPoP-bound.
    let dpop_verified = verify_dpop_binding_readonly(project_root, &store, &loaded)?;
    let effective_aal = loaded.effective_aal(now);
    let step_up_active = loaded.step_up_active(now);
    let step_up_expires_at = loaded.step_up_expires_at_epoch.and_then(|exp| {
        if step_up_active {
            Some(format_epoch_rfc3339(exp))
        } else {
            None
        }
    });
    let public_principal = loaded.public_principal(now);

    if loaded.revoked {
        return Ok(AuthStatusReport {
            schema: AUTH_SESSION_SCHEMA_VERSION.to_string(),
            read_only: true,
            authenticated: false,
            backend_mode: scope.backend_mode,
            offline_local_first: scope.backend_mode == BackendMode::Local,
            network_egress_performed: false,
            state: AuthSessionState::Revoked,
            principal: Some(public_principal),
            flow_mode: Some(loaded.flow_mode),
            zero_static_keys_enforced: loaded.zero_static_keys,
            dpop_bound: dpop_verified,
            dpop_jkt: loaded.dpop_jkt.clone(),
            aal: Some(effective_aal),
            step_up_active: false,
            step_up_expires_at: None,
            session_store: posture,
            revocation_status: RevocationStatus::Revoked,
            reason_code: Some(ERR_PRINCIPAL_REVOKED.to_string()),
            message: loaded
                .revoked_reason
                .clone()
                .unwrap_or_else(|| "Enterprise auth session has been revoked.".to_string()),
        });
    }

    if loaded.is_expired(now) {
        return Ok(AuthStatusReport {
            schema: AUTH_SESSION_SCHEMA_VERSION.to_string(),
            read_only: true,
            authenticated: false,
            backend_mode: scope.backend_mode,
            offline_local_first: scope.backend_mode == BackendMode::Local,
            network_egress_performed: false,
            state: AuthSessionState::Expired,
            principal: Some(public_principal),
            flow_mode: Some(loaded.flow_mode),
            zero_static_keys_enforced: loaded.zero_static_keys,
            dpop_bound: dpop_verified,
            dpop_jkt: loaded.dpop_jkt.clone(),
            aal: Some(effective_aal),
            step_up_active: false,
            step_up_expires_at: None,
            session_store: posture,
            revocation_status: RevocationStatus::Unavailable,
            reason_code: Some(ERR_SESSION_EXPIRED.to_string()),
            message:
                "Enterprise auth session has expired; re-authenticate with `decapod auth login`."
                    .to_string(),
        });
    }

    let report = AuthStatusReport {
        schema: AUTH_SESSION_SCHEMA_VERSION.to_string(),
        read_only: true,
        authenticated: true,
        backend_mode: scope.backend_mode,
        offline_local_first: scope.backend_mode == BackendMode::Local,
        network_egress_performed: false,
        state: AuthSessionState::Active,
        principal: Some(public_principal),
        flow_mode: Some(loaded.flow_mode),
        zero_static_keys_enforced: loaded.zero_static_keys,
        dpop_bound: dpop_verified,
        dpop_jkt: loaded.dpop_jkt.clone(),
        aal: Some(effective_aal),
        step_up_active,
        step_up_expires_at,
        session_store: posture,
        revocation_status: RevocationStatus::Unobserved,
        reason_code: None,
        message: "Enterprise auth session active (read-only status; zero network egress)."
            .to_string(),
    };
    assert_output_clean(&report, Some(&loaded))?;
    Ok(report)
}

/// Inspect canonical `decapod.principal.v1` identity (read-only, zero-write, zero egress).
/// Fails closed if a stored session is expired, revoked, or scope-mismatched.
pub fn auth_whoami(
    project_root: &Path,
    now_epoch_override: Option<i64>,
) -> Result<AuthWhoamiReport, DecapodError> {
    let now = resolve_now_epoch(now_epoch_override);
    let scope = resolve_repository_scope(project_root)?;
    let store = EnterpriseSessionStore::for_project(
        project_root,
        &scope.scope_origin,
        &scope.scope_repository,
    )?;

    let Some(loaded) = store.load_readonly()? else {
        let offline_local_first = scope.backend_mode == BackendMode::Local;
        return Ok(AuthWhoamiReport {
            schema: PRINCIPAL_SCHEMA_VERSION.to_string(),
            read_only: true,
            authenticated: false,
            backend_mode: scope.backend_mode,
            offline_local_first,
            network_egress_performed: false,
            dpop_bound: false,
            scope_verified: true,
            principal: None,
            message: if offline_local_first {
                "Local-first offline mode active; no enterprise principal session configured."
                    .to_string()
            } else {
                "Unauthenticated; run `decapod auth login` to establish principal identity."
                    .to_string()
            },
        });
    };

    if loaded.revoked {
        return Err(DecapodError::ValidationError(format!(
            "{ERR_PRINCIPAL_REVOKED}: stored principal session is revoked"
        )));
    }
    if loaded.is_expired(now) {
        return Err(DecapodError::ValidationError(format!(
            "{ERR_SESSION_EXPIRED}: stored principal session expired at {}",
            loaded.principal.expires_at
        )));
    }
    let dpop_bound = verify_dpop_binding_readonly(project_root, &store, &loaded)?;

    let report = AuthWhoamiReport {
        schema: PRINCIPAL_SCHEMA_VERSION.to_string(),
        read_only: true,
        authenticated: true,
        backend_mode: scope.backend_mode,
        offline_local_first: scope.backend_mode == BackendMode::Local,
        network_egress_performed: false,
        dpop_bound,
        scope_verified: true,
        principal: Some(loaded.public_principal(now)),
        message: "Authenticated enterprise principal identity verified from outside-repo custody."
            .to_string(),
    };
    assert_output_clean(&report, Some(&loaded))?;
    Ok(report)
}

/// Establish an enterprise workforce or non-human workload auth session.
///
/// Strictly enforces:
/// - `zero_static_keys = true` (rejecting static API keys with `AUTH_STATIC_KEY_FORBIDDEN`).
/// - Bounded short-lived TTL for non-human principals (`<= 8h`).
/// - Ed25519 DPoP proof-of-possession key binding for `NonHumanAgent | Workload`.
/// - Mode `0600` outside-repository custody.
pub fn auth_login(
    project_root: &Path,
    input: AuthLoginInput,
) -> Result<AuthLoginReport, DecapodError> {
    let now = resolve_now_epoch(input.now_epoch);
    let mut scope = resolve_repository_scope(project_root)?;
    if let Some(ref override_origin) = input.origin_override {
        let validated = validate_scope_origin(override_origin)?;
        scope.scope_origin = validated;
    }

    let idp = input.idp.trim().to_string();
    if idp.is_empty() || idp.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(DecapodError::ValidationError(
            "AUTH_INVALID_IDP: --idp must be a non-empty identifier without whitespace or control characters"
                .into(),
        ));
    }

    let kind = input.principal_kind.unwrap_or(match input.mode {
        AuthFlowMode::Workload => PrincipalKind::NonHumanAgent,
        AuthFlowMode::Device | AuthFlowMode::Pkce => PrincipalKind::Human,
    });

    let credential_type = input.credential_type.unwrap_or(match (kind, input.mode) {
        (PrincipalKind::Human, AuthFlowMode::Device) => AuthCredentialType::OidcDevice,
        (PrincipalKind::Human, AuthFlowMode::Pkce) => {
            if idp.eq_ignore_ascii_case("saml") {
                AuthCredentialType::SamlPkce
            } else {
                AuthCredentialType::OidcPkce
            }
        }
        (PrincipalKind::Human, AuthFlowMode::Workload) => AuthCredentialType::OidcPkce,
        (PrincipalKind::NonHumanAgent | PrincipalKind::Workload, _) => {
            if idp.eq_ignore_ascii_case("spiffe") {
                AuthCredentialType::SpiffeSvid
            } else {
                AuthCredentialType::OidcJwt
            }
        }
    });

    // Negative control 1: static long-lived API keys are strictly forbidden.
    if credential_type == AuthCredentialType::StaticApiKey {
        return Err(DecapodError::ValidationError(format!(
            "{ERR_STATIC_KEY_FORBIDDEN}: static long-lived API keys are forbidden; use short-lived OIDC/SAML/SPIFFE/X.509 credentials with zero_static_keys = true"
        )));
    }

    // Parse optional stdin assertion payload (may carry token/claims, must never be a static API key).
    let parsed_assertion = parse_and_validate_assertion(input.assertion_payload.as_deref(), kind)?;

    if kind.is_non_human() {
        if input.mode != AuthFlowMode::Workload {
            return Err(DecapodError::ValidationError(format!(
                "{ERR_STATIC_KEY_FORBIDDEN}: non-human principals must authenticate via `--mode workload` using short-lived OIDC/SPIFFE/X.509 + DPoP"
            )));
        }
        if !credential_type.is_short_lived_workload_credential() {
            return Err(DecapodError::ValidationError(format!(
                "{ERR_STATIC_KEY_FORBIDDEN}: non-human principal credential_type `{}` is not a short-lived workload credential",
                credential_type.as_str()
            )));
        }
        if input.ttl_seconds <= 0 || input.ttl_seconds > MAX_NON_HUMAN_TTL_SECONDS {
            return Err(DecapodError::ValidationError(format!(
                "{ERR_STATIC_KEY_FORBIDDEN}: non-human session TTL must be short-lived (1..={MAX_NON_HUMAN_TTL_SECONDS}s); got {}s",
                input.ttl_seconds
            )));
        }
    } else {
        if !credential_type.is_human_workforce_credential() {
            return Err(DecapodError::ValidationError(format!(
                "AUTH_FLOW_MISMATCH: human workforce login requires OIDC/SAML PKCE or device flow; got `{}`",
                credential_type.as_str()
            )));
        }
        if input.ttl_seconds <= 0 || input.ttl_seconds > MAX_HUMAN_TTL_SECONDS {
            return Err(DecapodError::ValidationError(format!(
                "AUTH_INVALID_TTL: workforce session TTL must be within 1..={MAX_HUMAN_TTL_SECONDS}s; got {}s",
                input.ttl_seconds
            )));
        }
    }

    let subject_id = input
        .subject_id
        .or(parsed_assertion.subject_id)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            DecapodError::ValidationError(
                "AUTH_SUBJECT_REQUIRED: --subject (or assertion `sub`) is required".into(),
            )
        })?;
    reject_control_or_whitespace(&subject_id, "subject_id")?;

    let delegating_human = input
        .delegating_human
        .or(parsed_assertion.delegating_human)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(ref dh) = delegating_human {
        reject_control_or_whitespace(dh, "delegating_human")?;
    }
    if kind == PrincipalKind::NonHumanAgent && delegating_human.is_none() {
        return Err(DecapodError::ValidationError(format!(
            "{ERR_DELEGATING_HUMAN_REQUIRED}: non-human agent sessions must bind a --delegating-human for SCIM/human revocation enforcement"
        )));
    }

    if let Some(ref snapshot) = input.remote_policy_snapshot {
        validate_remote_policy_snapshot(snapshot)?;
    }

    let store = EnterpriseSessionStore::for_project(
        project_root,
        &scope.scope_origin,
        &scope.scope_repository,
    )?;

    let session_id = format!("sess_{}", random_hex_16()?);
    let access_token = parsed_assertion
        .access_token
        .unwrap_or_else(|| format!("ephemeral_dpop_{}", random_hex_24().unwrap_or_default()));

    // Bind Ed25519 RFC 9449 DPoP proof-of-possession keypair for non-human principals
    // (and optionally for human sessions if workload-grade PoP is active).
    let dpop_jkt = if kind.is_non_human() {
        let dpop_store = store.dpop_store(project_root)?;
        let key_material = dpop_store.load_or_create()?;
        let htu = canonical_dpop_endpoint(&scope.scope_origin);
        let proof = key_material.sign_dpop_proof(
            "POST",
            &htu,
            Some(&access_token),
            None,
            Some(&scope.scope_origin),
            Some(now),
        )?;
        let verified = verify_dpop_proof(
            &proof,
            "POST",
            &htu,
            Some(&access_token),
            None,
            Some(&scope.scope_origin),
            now,
        )?;
        Some(verified.jkt)
    } else {
        None
    };

    let expires_at_epoch = now + input.ttl_seconds;
    let expires_at = format_epoch_rfc3339(expires_at_epoch);
    let mut repo_scopes = input.repo_scopes;
    if repo_scopes.is_empty() {
        repo_scopes.push(scope.scope_repository.clone());
    }
    repo_scopes.sort();
    repo_scopes.dedup();
    let mut org_scopes = input.org_scopes;
    org_scopes.sort();
    org_scopes.dedup();

    let delegator_revocation_epoch = if delegating_human.is_some() {
        Some(input.delegator_revocation_epoch.unwrap_or(1))
    } else {
        input.delegator_revocation_epoch
    };

    let principal = PrincipalV1 {
        schema: PRINCIPAL_SCHEMA_VERSION.to_string(),
        kind,
        subject_id,
        delegating_human,
        idp,
        role: input.role,
        org_scopes,
        repo_scopes,
        aal: input.aal,
        expires_at_epoch,
        expires_at,
        revocation_epoch: input.revocation_epoch.max(1),
        delegator_revocation_epoch,
        dpop_jkt: dpop_jkt.clone(),
        zero_static_keys: true,
    };

    let (step_up_verified_at_epoch, step_up_expires_at_epoch) = if input.aal == AssuranceLevel::Aal2
    {
        (
            Some(now),
            Some((now + DEFAULT_STEP_UP_TTL_SECONDS).min(expires_at_epoch)),
        )
    } else {
        (None, None)
    };

    let session = StoredAuthSession {
        schema: AUTH_SESSION_SCHEMA_VERSION.to_string(),
        session_id,
        principal: principal.clone(),
        flow_mode: input.mode,
        credential_type,
        zero_static_keys: true,
        issued_at_epoch: now,
        step_up_verified_at_epoch,
        step_up_expires_at_epoch,
        scope_origin: scope.scope_origin,
        scope_repository: scope.scope_repository,
        access_token,
        refresh_token: parsed_assertion.refresh_token,
        dpop_jkt: dpop_jkt.clone(),
        revoked: false,
        revoked_reason: None,
        remote_policy_snapshot: input.remote_policy_snapshot,
    };

    store.save(&session)?;
    let posture = store.posture(project_root);

    let report = AuthLoginReport {
        schema: AUTH_SESSION_SCHEMA_VERSION.to_string(),
        authenticated: true,
        flow_mode: input.mode,
        credential_type,
        zero_static_keys: true,
        dpop_bound: dpop_jkt.is_some(),
        dpop_jkt,
        session_store: posture,
        principal,
        message: "Enterprise auth session stored with 0600 custody outside repository tree."
            .to_string(),
    };
    assert_output_clean(&report, Some(&session))?;
    Ok(report)
}

/// Elevate an active session from AAL1 to AAL2 with a bounded step-up window.
pub fn auth_step_up(
    project_root: &Path,
    input: AuthStepUpInput,
) -> Result<AuthStepUpReport, DecapodError> {
    let now = resolve_now_epoch(input.now_epoch);
    let scope = resolve_repository_scope(project_root)?;
    let store = EnterpriseSessionStore::for_project(
        project_root,
        &scope.scope_origin,
        &scope.scope_repository,
    )?;

    let mut session = store.load_readonly()?.ok_or_else(|| {
        DecapodError::ValidationError(format!(
            "{ERR_SESSION_MISSING}: no active enterprise auth session; run `decapod auth login` first"
        ))
    })?;

    if session.revoked {
        return Err(DecapodError::ValidationError(format!(
            "{ERR_PRINCIPAL_REVOKED}: cannot step up a revoked session"
        )));
    }
    if session.is_expired(now) {
        return Err(DecapodError::ValidationError(format!(
            "{ERR_SESSION_EXPIRED}: cannot step up an expired session; re-authenticate first"
        )));
    }

    let method = input.method.trim().to_ascii_lowercase();
    if !matches!(
        method.as_str(),
        "webauthn" | "fido2" | "totp" | "hardware_key" | "passkey"
    ) {
        return Err(DecapodError::ValidationError(format!(
            "{ERR_STEP_UP_FAILED}: unsupported step-up method `{method}`; expected webauthn|fido2|totp|hardware_key|passkey"
        )));
    }

    let assertion = input.assertion_payload.trim();
    if assertion.len() < 6 || assertion.chars().any(char::is_control) {
        return Err(DecapodError::ValidationError(format!(
            "{ERR_STEP_UP_FAILED}: valid non-empty step-up verification assertion is required via stdin"
        )));
    }
    if looks_like_static_api_key(assertion) {
        return Err(DecapodError::ValidationError(format!(
            "{ERR_STATIC_KEY_FORBIDDEN}: static API keys cannot satisfy AAL2 step-up verification"
        )));
    }

    if input.ttl_seconds <= 0 || input.ttl_seconds > MAX_STEP_UP_TTL_SECONDS {
        return Err(DecapodError::ValidationError(format!(
            "{ERR_STEP_UP_FAILED}: step-up TTL must be within 1..={MAX_STEP_UP_TTL_SECONDS}s"
        )));
    }

    let challenge_id = input
        .challenge_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("aal2_{}", random_hex_16().unwrap_or_default()));
    reject_control_or_whitespace(&challenge_id, "challenge_id")?;

    let previous_aal = session.effective_aal(now);
    let step_up_expires_at_epoch =
        (now + input.ttl_seconds).min(session.principal.expires_at_epoch);
    session.principal.aal = AssuranceLevel::Aal2;
    session.step_up_verified_at_epoch = Some(now);
    session.step_up_expires_at_epoch = Some(step_up_expires_at_epoch);

    store.save(&session)?;

    let report = AuthStepUpReport {
        schema: AUTH_SESSION_SCHEMA_VERSION.to_string(),
        step_up_verified: true,
        challenge_id,
        method,
        previous_aal,
        current_aal: AssuranceLevel::Aal2,
        step_up_expires_at_epoch,
        step_up_expires_at: format_epoch_rfc3339(step_up_expires_at_epoch),
        principal: session.public_principal(now),
        message: "AAL2 step-up verification recorded for bounded window.".to_string(),
    };
    assert_output_clean(&report, Some(&session))?;
    assert_does_not_contain(&report, assertion)?;
    Ok(report)
}

/// Fail-closed verification against principal and delegating-human / SCIM
/// revocation epochs. Immediately invalidates local session custody on expiry
/// or revocation.
pub fn auth_verify_revocation(
    project_root: &Path,
    feed: &RevocationFeed,
    now_epoch_override: Option<i64>,
) -> Result<AuthRevocationReport, DecapodError> {
    let now = resolve_now_epoch(now_epoch_override);
    let scope = resolve_repository_scope(project_root)?;
    let store = EnterpriseSessionStore::for_project(
        project_root,
        &scope.scope_origin,
        &scope.scope_repository,
    )?;

    let Some(session) = store.load_readonly()? else {
        if scope.backend_mode == BackendMode::Local {
            return Ok(AuthRevocationReport {
                schema: AUTH_SESSION_SCHEMA_VERSION.to_string(),
                verified_valid: true,
                revocation_status: RevocationStatus::Unobserved,
                local_custody_invalidated: false,
                principal_revocation_epoch: None,
                observed_principal_epoch: None,
                delegator_revocation_epoch: None,
                observed_delegator_epoch: None,
                coverage_complete: false,
                observed_at_epoch: feed.observed_at_epoch,
                reason_code: None,
                message: "Local-first offline mode active with no enterprise session to verify."
                    .to_string(),
            });
        }
        return Err(DecapodError::ValidationError(format!(
            "{ERR_SESSION_MISSING}: no enterprise auth session active for revocation check"
        )));
    };

    // Expired credentials always fail closed and invalidate local custody.
    if session.is_expired(now) {
        let _ = store.delete();
        let _ = store.dpop_store(project_root).and_then(|d| d.delete());
        return Err(DecapodError::ValidationError(format!(
            "{ERR_SESSION_EXPIRED}: enterprise auth session expired at {}; local custody invalidated",
            session.principal.expires_at
        )));
    }

    if session.revoked {
        let _ = store.delete();
        let _ = store.dpop_store(project_root).and_then(|d| d.delete());
        return Err(DecapodError::ValidationError(format!(
            "{ERR_PRINCIPAL_REVOKED}: enterprise auth session was already revoked; local custody invalidated"
        )));
    }

    if !feed.authority_observed {
        return Err(DecapodError::ValidationError(format!(
            "{ERR_REVOCATION_UNAVAILABLE}: authoritative revocation epoch feed unavailable (fail-closed)"
        )));
    }

    // Never allow unscoped scalar fallback fields to silently mask missing per-subject
    // entries when subject-scoped maps are supplied or explicitly required (#2483).
    let scoped_maps_required = feed.require_subject_scoped_coverage
        || !feed.principal_epochs.is_empty()
        || !feed.delegator_epochs.is_empty();

    let scoped_principal_epoch = feed
        .principal_epochs
        .get(&session.principal.subject_id)
        .copied();
    let observed_principal_epoch = if scoped_maps_required {
        scoped_principal_epoch
    } else {
        scoped_principal_epoch.or(feed.principal_epoch)
    };

    let scoped_delegator_epoch = session
        .principal
        .delegating_human
        .as_ref()
        .and_then(|dh| feed.delegator_epochs.get(dh).copied());
    let observed_delegator_epoch = if session.principal.delegating_human.is_some() {
        if scoped_maps_required {
            scoped_delegator_epoch
        } else {
            scoped_delegator_epoch.or(feed.delegator_epoch)
        }
    } else {
        None
    };

    let subject_revoked = feed
        .revoked_subjects
        .iter()
        .any(|s| s == &session.principal.subject_id);
    let delegator_revoked = session
        .principal
        .delegating_human
        .as_ref()
        .is_some_and(|dh| feed.revoked_subjects.iter().any(|s| s == dh));

    let principal_epoch_advanced = observed_principal_epoch
        .or(feed.principal_epoch)
        .is_some_and(|observed| observed > session.principal.revocation_epoch);

    let delegator_epoch_advanced = session.principal.delegating_human.is_some()
        && observed_delegator_epoch
            .or(feed.delegator_epoch)
            .is_some_and(|observed| {
                observed > session.principal.delegator_revocation_epoch.unwrap_or(0)
            });

    // Explicit revocation or advanced revocation epoch always dominates and immediately
    // invalidates local custody, even on a partial feed.
    if subject_revoked || delegator_revoked || principal_epoch_advanced || delegator_epoch_advanced
    {
        let _ = store.delete();
        let _ = store.dpop_store(project_root).and_then(|d| d.delete());
        let detail = if delegator_revoked || delegator_epoch_advanced {
            format!(
                "delegating human revocation epoch advanced (session={}, observed={:?})",
                session.principal.delegator_revocation_epoch.unwrap_or(0),
                observed_delegator_epoch.or(feed.delegator_epoch)
            )
        } else {
            format!(
                "principal revocation epoch advanced (session={}, observed={:?})",
                session.principal.revocation_epoch,
                observed_principal_epoch.or(feed.principal_epoch)
            )
        };
        return Err(DecapodError::ValidationError(format!(
            "{ERR_PRINCIPAL_REVOKED}: {detail}; local session custody immediately invalidated"
        )));
    }

    // Strictly distinguish a complete authoritative negative from missing principal coverage.
    let Some(obs_principal) = observed_principal_epoch else {
        return Err(DecapodError::ValidationError(format!(
            "{ERR_REVOCATION_SUBJECT_COVERAGE_MISSING}: authoritative revocation feed lacks principal coverage for subject '{}' (missing coverage cannot prove valid)",
            session.principal.subject_id
        )));
    };

    // Delegated sessions require explicit delegator coverage in addition to principal coverage.
    if let Some(ref delegating_human) = session.principal.delegating_human
        && observed_delegator_epoch.is_none()
    {
        return Err(DecapodError::ValidationError(format!(
            "{ERR_REVOCATION_DELEGATOR_COVERAGE_MISSING}: authoritative revocation feed lacks delegator coverage for delegating_human '{}' (missing coverage cannot prove valid)",
            delegating_human
        )));
    }

    // Reject regressed/older principal or delegator epoch observations (observed < session epoch).
    if obs_principal < session.principal.revocation_epoch {
        return Err(DecapodError::ValidationError(format!(
            "{ERR_REVOCATION_COVERAGE_STALE_OR_REGRESSED}: observed principal revocation epoch ({obs_principal}) regressed below session revocation epoch ({}) for subject '{}'",
            session.principal.revocation_epoch, session.principal.subject_id
        )));
    }

    if let (Some(delegating_human), Some(obs_delegator)) = (
        session.principal.delegating_human.as_deref(),
        observed_delegator_epoch,
    ) {
        let session_delegator_epoch = session.principal.delegator_revocation_epoch.unwrap_or(0);
        if obs_delegator < session_delegator_epoch {
            return Err(DecapodError::ValidationError(format!(
                "{ERR_REVOCATION_COVERAGE_STALE_OR_REGRESSED}: observed delegator revocation epoch ({obs_delegator}) regressed below session delegator revocation epoch ({session_delegator_epoch}) for delegating_human '{delegating_human}'"
            )));
        }
    }

    // Reject stale observed_at_epoch (predating session issuance or exceeding freshness bound).
    if let Some(observed_at) = feed.observed_at_epoch {
        let max_staleness = feed
            .max_staleness_seconds
            .unwrap_or(DEFAULT_REVOCATION_MAX_STALENESS_SECONDS)
            .max(0);
        if observed_at < session.issued_at_epoch || now.saturating_sub(observed_at) > max_staleness
        {
            return Err(DecapodError::ValidationError(format!(
                "{ERR_REVOCATION_COVERAGE_STALE_OR_REGRESSED}: revocation feed observed_at_epoch ({observed_at}) is stale relative to session issued_at_epoch ({}) / now ({now}) with max_staleness={max_staleness}s",
                session.issued_at_epoch
            )));
        }
    }

    Ok(AuthRevocationReport {
        schema: AUTH_SESSION_SCHEMA_VERSION.to_string(),
        verified_valid: true,
        revocation_status: RevocationStatus::Valid,
        local_custody_invalidated: false,
        principal_revocation_epoch: Some(session.principal.revocation_epoch),
        observed_principal_epoch,
        delegator_revocation_epoch: session.principal.delegator_revocation_epoch,
        observed_delegator_epoch,
        coverage_complete: true,
        observed_at_epoch: feed.observed_at_epoch,
        reason_code: None,
        message:
            "Principal and delegator revocation epochs verified valid with complete fresh coverage."
                .to_string(),
    })
}

/// Immediately invalidate local enterprise auth session custody (and DPoP key by default).
pub fn auth_logout(
    project_root: &Path,
    keep_device_key: bool,
) -> Result<AuthLogoutReport, DecapodError> {
    let scope = resolve_repository_scope(project_root)?;
    let store = EnterpriseSessionStore::for_project(
        project_root,
        &scope.scope_origin,
        &scope.scope_repository,
    )?;
    let session_removed = store.delete()?;
    let dpop_key_removed = if keep_device_key {
        false
    } else {
        let dpop_store = store.dpop_store(project_root)?;
        let existed = dpop_store.file_path().exists();
        dpop_store.delete()?;
        existed
    };
    Ok(AuthLogoutReport {
        schema: AUTH_SESSION_SCHEMA_VERSION.to_string(),
        logged_out: true,
        session_removed,
        dpop_key_removed,
        message: if session_removed || dpop_key_removed {
            "Local enterprise auth custody invalidated.".to_string()
        } else {
            "No local enterprise auth session was present; logout complete.".to_string()
        },
    })
}

/// Resolve the merged, strictly read-only effective runtime configuration
/// (`decapod.effective-config.v1`) with physical zero-write and zero-egress guarantees.
pub fn resolve_effective_config(
    project_root: &Path,
    query: &EffectiveConfigQuery,
) -> Result<EffectiveConfigV1, DecapodError> {
    let now = resolve_now_epoch(query.now_epoch);
    let scope = resolve_repository_scope(project_root)?;
    let status = auth_status(project_root, Some(now))?;

    let store = EnterpriseSessionStore::for_project(
        project_root,
        &scope.scope_origin,
        &scope.scope_repository,
    )?;
    let active_session = if status.authenticated {
        store.load_readonly()?
    } else {
        None
    };

    let (remote_snapshot, remote_policy_status) = if query.offline {
        let st = if scope.backend_mode == BackendMode::Local {
            RemoteObservationStatus::Unobserved
        } else {
            RemoteObservationStatus::Unavailable
        };
        (None, st)
    } else if let Some(ref snapshot_path) = query.remote_snapshot_path {
        if scope.backend_mode == BackendMode::Remote && !status.authenticated {
            (None, RemoteObservationStatus::Unavailable)
        } else {
            let raw = fs::read_to_string(snapshot_path).map_err(DecapodError::IoError)?;
            let parsed = parse_remote_policy_snapshot(&raw)?;
            (Some(parsed), RemoteObservationStatus::Observed)
        }
    } else if let Some(ref session) = active_session
        && let Some(ref snapshot) = session.remote_policy_snapshot
    {
        validate_remote_policy_snapshot(snapshot)?;
        (Some(snapshot.clone()), RemoteObservationStatus::Observed)
    } else if scope.backend_mode == BackendMode::Local {
        (None, RemoteObservationStatus::Unobserved)
    } else {
        (None, RemoteObservationStatus::Unavailable)
    };

    let cfg = scope.config.as_ref();
    let product_name = cfg
        .and_then(|c| c.repo.product_name.clone())
        .unwrap_or_else(|| "unknown".to_string());
    let base_branch = cfg
        .and_then(|c| c.repo.base_branch.clone())
        .unwrap_or_else(|| "main".to_string());
    let declared_capabilities = cfg.map(|c| c.repo.capabilities.clone()).unwrap_or_default();
    let security_profile = cfg
        .map(|c| c.security.enforcement_profile.as_str().to_string())
        .unwrap_or_else(|| "cooperative".to_string());
    let require_causal_witness = cfg
        .map(|c| c.security.effective_require_causal_witness())
        .unwrap_or(false);
    let protected_paths = cfg
        .map(|c| c.governance.protected_paths.clone())
        .unwrap_or_default();
    let approval_categories = cfg
        .map(|c| c.governance.approval_categories.clone())
        .unwrap_or_default();

    let local_delivery_mode =
        if cfg.is_some_and(|c| c.governance.standing_pr_merge || c.governance.main_merge) {
            DeliveryPolicyMode::AutonomousHookDelivery
        } else {
            DeliveryPolicyMode::OperatorGovernedExecute
        };

    let effective_role = remote_snapshot
        .as_ref()
        .and_then(|s| s.principal_role_override)
        .or_else(|| status.principal.as_ref().map(|p| p.role));

    let (delivery_mode, delivery_source) =
        if scope.backend_mode == BackendMode::Remote && !status.authenticated {
            (
                DeliveryPolicyMode::ObserveOnly,
                "fail_closed_unauthenticated".to_string(),
            )
        } else if effective_role == Some(PrincipalRole::Observer) {
            (
                DeliveryPolicyMode::ObserveOnly,
                if remote_snapshot.is_some() {
                    "remote_merged".to_string()
                } else {
                    "local_config".to_string()
                },
            )
        } else if let Some(remote_mode) = remote_snapshot.as_ref().and_then(|s| s.delivery_mode) {
            // Merge conservatively: stricter of local ceiling and remote policy.
            let merged = local_delivery_mode.min(remote_mode);
            (merged, "remote_merged".to_string())
        } else {
            (local_delivery_mode, "local_config".to_string())
        };

    let mut allowed_egress_hosts: BTreeSet<String> = cfg
        .map(|c| c.security.allowed_egress_hosts.iter().cloned().collect())
        .unwrap_or_default();
    if let Some(ref snap) = remote_snapshot {
        for host in &snap.allowed_egress_hosts {
            let trimmed = host.trim();
            if !trimmed.is_empty() {
                allowed_egress_hosts.insert(trimmed.to_string());
            }
        }
    }

    let egress_default_deny = remote_snapshot
        .as_ref()
        .and_then(|s| s.egress_default_deny)
        .unwrap_or(true);
    let pii_guard_mode = remote_snapshot
        .as_ref()
        .and_then(|s| s.pii_guard_mode.clone())
        .unwrap_or_else(|| "redact_and_block".to_string());
    let require_aal2_for_mutations = remote_snapshot
        .as_ref()
        .and_then(|s| s.require_aal2_for_mutations)
        .unwrap_or(scope.backend_mode == BackendMode::Remote);

    let mut secret_refs: Vec<SecretRefV1> = remote_snapshot
        .as_ref()
        .map(|s| s.secret_refs.clone())
        .unwrap_or_default();
    secret_refs.sort_by(|a, b| a.slot_name.cmp(&b.slot_name));

    let read_only_observation_enabled = remote_snapshot
        .as_ref()
        .and_then(|s| s.read_only_observation_enabled)
        .unwrap_or(true);
    let intake_enabled = remote_snapshot
        .as_ref()
        .and_then(|s| s.intake_enabled)
        .unwrap_or(false);

    let assurance = if scope.backend_mode == BackendMode::Remote {
        remote_snapshot.as_ref().and_then(|s| s.assurance.clone())
    } else {
        None
    };

    let effective = EffectiveConfigV1 {
        schema: EFFECTIVE_CONFIG_SCHEMA_VERSION.to_string(),
        read_only: true,
        mutations_supported: false,
        repository: EffectiveConfigRepositorySummary {
            product_name,
            base_branch,
            repo_identity: scope.repo_identity,
        },
        backend: EffectiveConfigBackendSummary {
            mode: scope.backend_mode,
            offline_local_first: scope.backend_mode == BackendMode::Local,
            network_egress_performed: false,
            remote_policy_status,
        },
        principal: EffectiveConfigPrincipalSummary {
            authenticated: status.authenticated,
            kind: status.principal.as_ref().map(|p| p.kind),
            subject_id: status.principal.as_ref().map(|p| p.subject_id.clone()),
            delegating_human: status
                .principal
                .as_ref()
                .and_then(|p| p.delegating_human.clone()),
            role: effective_role,
            aal: status.aal,
            dpop_bound: status.dpop_bound,
            revocation_status: status.revocation_status,
        },
        delivery_policy: EffectiveConfigDeliveryPolicy {
            mode: delivery_mode,
            source: delivery_source,
            security_enforcement_profile: security_profile,
            require_causal_witness,
            require_aal2_for_mutations,
            protected_paths,
            approval_categories,
        },
        data_governance: EffectiveConfigDataGovernance {
            egress_default_deny,
            allowed_egress_hosts: allowed_egress_hosts.into_iter().collect(),
            pii_guard_mode,
            credential_isolation_enforced: true,
            zero_static_non_human_keys: true,
            secret_refs,
        },
        observation_capabilities: EffectiveConfigObservationCapabilities {
            read_only_observation_enabled,
            intake_enabled,
            remote_observation_status: remote_policy_status,
            offline_local_first_intact: true,
            declared_capabilities,
        },
        admin_boundary: EffectiveConfigAdminBoundary {
            cli_admin_mutations_allowed: false,
            control_plane_note: "Read-only effective configuration view. Administrative organization, billing, and identity provider mutations are intentionally excluded from the CLI."
                .to_string(),
        },
        assurance,
    };

    assert_output_clean(&effective, active_session.as_ref())?;
    Ok(effective)
}

/// Parse and strictly validate a remote effective-policy snapshot JSON payload,
/// rejecting any embedded plaintext secret values (`EFFECTIVE_CONFIG_SECRET_LEAK_REJECTED`).
pub fn parse_remote_policy_snapshot(
    raw: &str,
) -> Result<RemoteEffectivePolicySnapshot, DecapodError> {
    let raw_val: serde_json::Value = serde_json::from_str(raw).map_err(|e| {
        DecapodError::ValidationError(format!(
            "EFFECTIVE_CONFIG_SNAPSHOT_INVALID: invalid JSON snapshot: {e}"
        ))
    })?;
    reject_secret_fields_in_json(&raw_val)?;
    let snapshot: RemoteEffectivePolicySnapshot = serde_json::from_value(raw_val).map_err(|e| {
        DecapodError::ValidationError(format!(
            "{ERR_EFFECTIVE_CONFIG_SECRET_LEAK}: snapshot schema validation failed (unknown or secret fields rejected): {e}"
        ))
    })?;
    validate_remote_policy_snapshot(&snapshot)?;
    Ok(snapshot)
}

pub fn validate_remote_policy_snapshot(
    snapshot: &RemoteEffectivePolicySnapshot,
) -> Result<(), DecapodError> {
    for secret_ref in &snapshot.secret_refs {
        if secret_ref.schema != SECRET_REF_SCHEMA_VERSION {
            return Err(DecapodError::ValidationError(format!(
                "{ERR_EFFECTIVE_CONFIG_SECRET_LEAK}: secret_ref schema must be `{SECRET_REF_SCHEMA_VERSION}`"
            )));
        }
        let slot = secret_ref.slot_name.trim();
        if slot.is_empty()
            || slot.contains('=')
            || slot.contains(':')
            || slot.chars().any(|c| c.is_control() || c.is_whitespace())
            || looks_like_static_api_key(slot)
            || looks_like_jwt(slot)
        {
            return Err(DecapodError::ValidationError(format!(
                "{ERR_EFFECTIVE_CONFIG_SECRET_LEAK}: secret_ref slot_name must be a non-secret slot identifier only"
            )));
        }
        if looks_like_static_api_key(&secret_ref.source) || looks_like_jwt(&secret_ref.source) {
            return Err(DecapodError::ValidationError(format!(
                "{ERR_EFFECTIVE_CONFIG_SECRET_LEAK}: secret_ref source must never carry plaintext secret values"
            )));
        }
    }
    if let Some(ref assurance) = snapshot.assurance {
        for field in [
            assurance.mode.as_str(),
            assurance.protection_state.as_str(),
            assurance.scope_id.as_str(),
            assurance.key_id.as_str(),
            assurance.sig_alg.as_str(),
            assurance.public_key_encoding.as_str(),
            assurance.public_key_b64.as_str(),
            assurance.public_key_fingerprint.as_str(),
            assurance.policy_digest.as_deref().unwrap_or(""),
        ] {
            if field.contains("PRIVATE KEY")
                || looks_like_static_api_key(field)
                || looks_like_jwt(field)
            {
                return Err(DecapodError::ValidationError(format!(
                    "{ERR_EFFECTIVE_CONFIG_SECRET_LEAK}: assurance configuration must carry public key metadata only"
                )));
            }
        }
    }
    Ok(())
}

pub fn render_auth_status_human(report: &AuthStatusReport) -> String {
    let mut out = format!(
        "Decapod Auth Status ({})\n  backend_mode: {}\n  state: {}\n  authenticated: {}\n  zero_static_keys_enforced: {}\n  dpop_bound: {}\n  revocation_status: {}\n",
        report.schema,
        report.backend_mode.as_str(),
        report.state.as_str(),
        report.authenticated,
        report.zero_static_keys_enforced,
        report.dpop_bound,
        report.revocation_status.as_str(),
    );
    if let Some(ref p) = report.principal {
        out.push_str(&format!(
            "  principal: {} ({}) role={} aal={} expires_at={}\n",
            p.subject_id,
            p.kind.as_str(),
            p.role.as_str(),
            p.aal.as_str(),
            p.expires_at,
        ));
        if let Some(ref dh) = p.delegating_human {
            out.push_str(&format!("  delegating_human: {dh}\n"));
        }
    }
    if let Some(ref code) = report.reason_code {
        out.push_str(&format!("  reason_code: {code}\n"));
    }
    out.push_str(&format!("  message: {}\n", report.message));
    out
}

pub fn render_auth_whoami_human(report: &AuthWhoamiReport) -> String {
    if let Some(ref p) = report.principal {
        let mut out = format!(
            "Decapod Principal ({})\n  subject_id: {}\n  kind: {}\n  idp: {}\n  role: {}\n  aal: {}\n  expires_at: {}\n  revocation_epoch: {}\n  dpop_bound: {}\n  zero_static_keys: {}\n",
            p.schema,
            p.subject_id,
            p.kind.as_str(),
            p.idp,
            p.role.as_str(),
            p.aal.as_str(),
            p.expires_at,
            p.revocation_epoch,
            report.dpop_bound,
            p.zero_static_keys,
        );
        if let Some(ref dh) = p.delegating_human {
            out.push_str(&format!("  delegating_human: {dh}\n"));
        }
        if let Some(de) = p.delegator_revocation_epoch {
            out.push_str(&format!("  delegator_revocation_epoch: {de}\n"));
        }
        out
    } else {
        format!(
            "Decapod Principal ({})\n  authenticated: false\n  backend_mode: {}\n  offline_local_first: {}\n  message: {}\n",
            report.schema,
            report.backend_mode.as_str(),
            report.offline_local_first,
            report.message
        )
    }
}

pub fn render_effective_config_human(cfg: &EffectiveConfigV1) -> String {
    let mut out = format!(
        "Decapod Effective Config ({}, read_only={})\n  repository: {} (base={})\n  backend: {} (offline_local_first={}, remote_policy_status={})\n  principal: authenticated={} role={} aal={} dpop_bound={}\n  delivery_policy: {} (source={}, security_profile={})\n  data_governance: egress_default_deny={} pii_guard={} secret_ref_slots={}\n  observation: read_only={} intake={} remote_status={}\n",
        cfg.schema,
        cfg.read_only,
        cfg.repository.product_name,
        cfg.repository.base_branch,
        cfg.backend.mode.as_str(),
        cfg.backend.offline_local_first,
        cfg.backend.remote_policy_status.as_str(),
        cfg.principal.authenticated,
        cfg.principal.role.map_or("none", PrincipalRole::as_str),
        cfg.principal.aal.map_or("none", AssuranceLevel::as_str),
        cfg.principal.dpop_bound,
        cfg.delivery_policy.mode.as_str(),
        cfg.delivery_policy.source,
        cfg.delivery_policy.security_enforcement_profile,
        cfg.data_governance.egress_default_deny,
        cfg.data_governance.pii_guard_mode,
        cfg.data_governance.secret_refs.len(),
        cfg.observation_capabilities.read_only_observation_enabled,
        cfg.observation_capabilities.intake_enabled,
        cfg.observation_capabilities
            .remote_observation_status
            .as_str(),
    );
    if !cfg.data_governance.secret_refs.is_empty() {
        let slots: Vec<&str> = cfg
            .data_governance
            .secret_refs
            .iter()
            .map(|r| r.slot_name.as_str())
            .collect();
        out.push_str(&format!("  secret_refs: {}\n", slots.join(", ")));
    }
    out
}

#[derive(Default)]
struct ParsedAssertion {
    subject_id: Option<String>,
    delegating_human: Option<String>,
    access_token: Option<String>,
    refresh_token: Option<String>,
}

fn parse_and_validate_assertion(
    raw: Option<&str>,
    kind: PrincipalKind,
) -> Result<ParsedAssertion, DecapodError> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(ParsedAssertion::default());
    };
    if looks_like_static_api_key(raw) {
        return Err(DecapodError::ValidationError(format!(
            "{ERR_STATIC_KEY_FORBIDDEN}: static long-lived API keys are forbidden for {} authentication",
            kind.as_str()
        )));
    }
    if raw.starts_with('{') {
        let val: serde_json::Value = serde_json::from_str(raw).map_err(|e| {
            DecapodError::ValidationError(format!(
                "AUTH_ASSERTION_INVALID: invalid JSON assertion: {e}"
            ))
        })?;
        let obj = val.as_object().ok_or_else(|| {
            DecapodError::ValidationError(
                "AUTH_ASSERTION_INVALID: JSON assertion must be an object".into(),
            )
        })?;
        if obj.get("zero_static_keys").and_then(|v| v.as_bool()) == Some(false) {
            return Err(DecapodError::ValidationError(format!(
                "{ERR_STATIC_KEY_FORBIDDEN}: assertion explicitly disabled zero_static_keys"
            )));
        }
        if obj
            .get("credential_type")
            .and_then(|v| v.as_str())
            .is_some_and(|ct| {
                ct.eq_ignore_ascii_case("static_api_key")
                    || ct.eq_ignore_ascii_case("static-api-key")
            })
        {
            return Err(DecapodError::ValidationError(format!(
                "{ERR_STATIC_KEY_FORBIDDEN}: static_api_key credential_type is forbidden"
            )));
        }
        for key in ["api_key", "apikey", "static_key", "static_api_key"] {
            if obj.contains_key(key) {
                return Err(DecapodError::ValidationError(format!(
                    "{ERR_STATIC_KEY_FORBIDDEN}: assertion contains forbidden static key field `{key}`"
                )));
            }
        }
        let token = obj
            .get("access_token")
            .or_else(|| obj.get("token"))
            .or_else(|| obj.get("svid"))
            .or_else(|| obj.get("assertion"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if let Some(ref t) = token
            && looks_like_static_api_key(t)
        {
            return Err(DecapodError::ValidationError(format!(
                "{ERR_STATIC_KEY_FORBIDDEN}: assertion token matches forbidden static API key format"
            )));
        }
        return Ok(ParsedAssertion {
            subject_id: obj
                .get("sub")
                .or_else(|| obj.get("subject_id"))
                .and_then(|v| v.as_str())
                .map(str::to_string),
            delegating_human: obj
                .get("delegating_human")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            access_token: token,
            refresh_token: obj
                .get("refresh_token")
                .and_then(|v| v.as_str())
                .map(str::to_string),
        });
    }
    Ok(ParsedAssertion {
        access_token: Some(raw.to_string()),
        ..Default::default()
    })
}

fn verify_dpop_binding_readonly(
    project_root: &Path,
    store: &EnterpriseSessionStore,
    session: &StoredAuthSession,
) -> Result<bool, DecapodError> {
    let Some(expected_jkt) = session.dpop_jkt.as_deref() else {
        if session.principal.kind.is_non_human() {
            return Err(DecapodError::ValidationError(format!(
                "{ERR_DPOP_BINDING_REQUIRED}: non-human session lacks DPoP proof-of-possession binding"
            )));
        }
        return Ok(false);
    };
    let dpop_store = store.dpop_store(project_root)?;
    let Some(key_material) = dpop_store.load()? else {
        return Err(DecapodError::ValidationError(format!(
            "{ERR_DPOP_BINDING_REQUIRED}: bound DPoP signing key is absent from outside-repo custody"
        )));
    };
    if key_material.jkt != expected_jkt {
        return Err(DecapodError::ValidationError(format!(
            "{ERR_DPOP_BINDING_REQUIRED}: stored DPoP key thumbprint does not match session binding"
        )));
    }
    Ok(true)
}

fn resolve_repository_scope(project_root: &Path) -> Result<RepositoryScope, DecapodError> {
    let config_path = project_root.join(".decapod/config.toml");
    let config = if config_path.exists() {
        Some(DecapodProjectConfig::load(project_root)?)
    } else {
        None
    };
    let backend_mode = config
        .as_ref()
        .map(|c| BackendMode::from_backend_type(c.repo.effective_backend()))
        .unwrap_or(BackendMode::Local);

    let repo_identity = resolve_repository_identity(project_root)
        .ok()
        .map(|id| id.canonical_name);

    let canonical_root = project_root
        .canonicalize()
        .unwrap_or_else(|_| project_root.to_path_buf());
    let scope_repository = repo_identity
        .clone()
        .unwrap_or_else(|| canonical_root.to_string_lossy().into_owned());

    let scope_origin = if let Ok(explicit_origin) = std::env::var(ENTERPRISE_AUTH_ORIGIN_ENV)
        && !explicit_origin.trim().is_empty()
    {
        validate_scope_origin(&explicit_origin)?
    } else if backend_mode == BackendMode::Remote {
        std::env::var(crate::cli::CLOUD_API_URL_ENV)
            .ok()
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "https://remote.decapod.invalid".to_string())
    } else {
        "local".to_string()
    };

    Ok(RepositoryScope {
        backend_mode,
        scope_origin,
        scope_repository,
        repo_identity,
        config,
    })
}

fn enterprise_auth_root_dir(project_root: &Path) -> Result<PathBuf, DecapodError> {
    let dir = if let Some(explicit) =
        std::env::var_os(ENTERPRISE_AUTH_SESSION_DIR_ENV).filter(|v| !v.is_empty())
    {
        PathBuf::from(explicit)
    } else if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        PathBuf::from(xdg).join("decapod").join("enterprise-auth")
    } else if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
        PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("decapod")
            .join("enterprise-auth")
    } else {
        return Err(DecapodError::Config(
            "Unable to locate DECAPOD_AUTH_SESSION_DIR, XDG_DATA_HOME, or HOME for enterprise auth custody"
                .into(),
        ));
    };
    verify_outside_repository(project_root, &dir)?;
    Ok(dir)
}

fn verify_outside_repository(project_root: &Path, candidate: &Path) -> Result<(), DecapodError> {
    let canonical_candidate = canonicalize_with_nonexistent_tail(candidate);
    let canonical_project = canonicalize_with_nonexistent_tail(project_root);
    if canonical_candidate.starts_with(&canonical_project) {
        return Err(DecapodError::ValidationError(format!(
            "{ERR_SESSION_PATH_FORBIDDEN}: enterprise auth session custody must reside strictly outside repository trees"
        )));
    }
    // Also reject any ancestor directory that is itself a Git checkout or Decapod repository root.
    for ancestor in canonical_candidate.ancestors() {
        if ancestor.join(".git").exists() || ancestor.join(".decapod/config.toml").exists() {
            return Err(DecapodError::ValidationError(format!(
                "{ERR_SESSION_PATH_FORBIDDEN}: enterprise auth session custody path cannot reside inside a Git or Decapod repository"
            )));
        }
    }
    Ok(())
}

fn canonicalize_with_nonexistent_tail(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let mut tail = Vec::new();
    let mut cursor = absolute.as_path();
    loop {
        if let Ok(canon) = cursor.canonicalize() {
            let mut result = canon;
            for component in tail.into_iter().rev() {
                result.push(component);
            }
            return result;
        }
        let Some(name) = cursor.file_name() else {
            return absolute;
        };
        tail.push(name.to_os_string());
        let Some(parent) = cursor.parent() else {
            return absolute;
        };
        cursor = parent;
    }
}

fn validate_scope_origin(raw: &str) -> Result<String, DecapodError> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed == "local" {
        return Ok("local".to_string());
    }
    if trimmed.is_empty()
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
        || trimmed.contains('#')
        || trimmed.contains('?')
    {
        return Err(DecapodError::ValidationError(
            "AUTH_INVALID_ORIGIN: origin must be `local` or a clean https:// origin without query, fragment, or whitespace"
                .into(),
        ));
    }
    let is_https = trimmed.starts_with("https://");
    let is_loopback_http = trimmed.starts_with("http://127.0.0.1")
        || trimmed.starts_with("http://localhost")
        || trimmed.starts_with("http://[::1]");
    if !is_https && !is_loopback_http {
        return Err(DecapodError::ValidationError(
            "AUTH_INVALID_ORIGIN: remote origin must use https:// (or loopback http:// for local tests)"
                .into(),
        ));
    }
    let after = trimmed.split_once("://").map(|(_, r)| r).unwrap_or("");
    let authority = after.split('/').next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return Err(DecapodError::ValidationError(
            "AUTH_INVALID_ORIGIN: origin must not embed userinfo credentials".into(),
        ));
    }
    Ok(trimmed.to_string())
}

fn canonical_dpop_endpoint(scope_origin: &str) -> String {
    if scope_origin.starts_with("https://") || scope_origin.starts_with("http://") {
        format!("{}/auth/token", scope_origin.trim_end_matches('/'))
    } else {
        "https://local.decapod.invalid/auth/token".to_string()
    }
}

fn reject_control_or_whitespace(value: &str, label: &str) -> Result<(), DecapodError> {
    if value.is_empty() || value.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(DecapodError::ValidationError(format!(
            "AUTH_INVALID_INPUT: `{label}` must be non-empty without whitespace or control characters"
        )));
    }
    Ok(())
}

fn looks_like_static_api_key(value: &str) -> bool {
    let lower = value.trim().to_ascii_lowercase();
    STATIC_API_KEY_PREFIXES
        .iter()
        .any(|prefix| lower.starts_with(prefix))
}

fn looks_like_jwt(value: &str) -> bool {
    let trimmed = value.trim();
    if !trimmed.starts_with("eyJ") {
        return false;
    }
    let mut parts = trimmed.split('.');
    matches!(
        (parts.next(), parts.next(), parts.next(), parts.next()),
        (Some(a), Some(b), Some(c), None) if a.len() >= 4 && b.len() >= 4 && c.len() >= 4
    )
}

fn reject_secret_fields_in_json(value: &serde_json::Value) -> Result<(), DecapodError> {
    match value {
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                let lower = k.to_ascii_lowercase();
                if FORBIDDEN_OUTPUT_SECRET_KEYS.contains(&lower.as_str())
                    || lower == "value"
                    || lower == "secret"
                    || lower == "token"
                {
                    return Err(DecapodError::ValidationError(format!(
                        "{ERR_EFFECTIVE_CONFIG_SECRET_LEAK}: forbidden plaintext secret field `{k}` in effective config snapshot"
                    )));
                }
                reject_secret_fields_in_json(v)?;
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                reject_secret_fields_in_json(item)?;
            }
        }
        serde_json::Value::String(s) if looks_like_static_api_key(s) || looks_like_jwt(s) => {
            return Err(DecapodError::ValidationError(format!(
                "{ERR_EFFECTIVE_CONFIG_SECRET_LEAK}: plaintext secret or token value detected in effective config snapshot"
            )));
        }
        _ => {}
    }
    Ok(())
}

fn assert_output_clean<T: Serialize>(
    output: &T,
    session: Option<&StoredAuthSession>,
) -> Result<(), DecapodError> {
    let json = serde_json::to_value(output).map_err(|e| {
        DecapodError::ValidationError(format!("failed serializing auth/config report: {e}"))
    })?;
    reject_secret_fields_in_json(&json)?;
    if let Some(sess) = session {
        let serialized = serde_json::to_string(&json).unwrap_or_default();
        let mut canaries: Vec<&str> = vec![sess.access_token.as_str()];
        if let Some(ref rt) = sess.refresh_token {
            canaries.push(rt.as_str());
        }
        scan_for_credential_leaks(&serialized, &canaries).map_err(DecapodError::ValidationError)?;
    }
    Ok(())
}

fn assert_does_not_contain<T: Serialize>(output: &T, secret: &str) -> Result<(), DecapodError> {
    let serialized = serde_json::to_string(output).unwrap_or_default();
    scan_for_credential_leaks(&serialized, &[secret]).map_err(DecapodError::ValidationError)
}

fn resolve_now_epoch(override_secs: Option<i64>) -> i64 {
    if let Some(ts) = override_secs {
        return ts;
    }
    if let Ok(raw) = std::env::var(ENTERPRISE_AUTH_NOW_EPOCH_ENV)
        && let Ok(parsed) = raw.trim().parse::<i64>()
    {
        return parsed;
    }
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn format_epoch_rfc3339(epoch_secs: i64) -> String {
    OffsetDateTime::from_unix_timestamp(epoch_secs)
        .ok()
        .and_then(|dt| dt.format(&Rfc3339).ok())
        .unwrap_or_else(|| format!("{epoch_secs}Z"))
}

fn scope_hash(origin: &str, repository: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(origin.trim_end_matches('/').as_bytes());
    hasher.update([0u8]);
    hasher.update(repository.trim().as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(32);
    for byte in &digest[..16] {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn random_hex_16() -> Result<String, DecapodError> {
    let mut bytes = [0u8; 16];
    SystemRandom::new().fill(&mut bytes).map_err(|_| {
        DecapodError::ValidationError("failed generating random auth identifier".into())
    })?;
    let mut out = String::with_capacity(32);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    Ok(out)
}

fn random_hex_24() -> Result<String, DecapodError> {
    let mut bytes = [0u8; 24];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| DecapodError::ValidationError("failed generating random auth token".into()))?;
    let mut out = String::with_capacity(48);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    Ok(out)
}

fn zeroize_bytes(bytes: &mut [u8]) {
    for b in bytes.iter_mut() {
        // Volatile zeroization avoids dead-store elimination without extra dependencies.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

fn zeroize_string(s: &mut String) {
    // SAFETY: writing all-zero ASCII NUL bytes leaves valid UTF-8.
    unsafe { zeroize_bytes(s.as_bytes_mut()) };
    s.clear();
}
