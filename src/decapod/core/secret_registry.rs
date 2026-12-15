//! Zero-Plaintext Secret Reference Registry (`decapod.secret.ref.v1`),
//! Ephemeral Confined Leases, Canary Redaction, and Pluggable Secret Stores
//! (`decapod.secret.store.v1`) for `DecapodLabs/decapod#2449`.
//!
//! Enforces `INV-ZERO-PLAINTEXT-SECRETS`:
//! - Repositories and registries store strictly opaque secret locators/metadata
//!   (never raw secret values, DSNs with credentials, PEM blocks, JWTs, or API
//!   tokens).
//! - Confined execution leases (`ActionClass::CredentialAccess`) inject bytes
//!   strictly through OCI tmpfs `0400` mounts (`/run/decapod-secrets/*`) or
//!   private inherited FDs with zero disk persistence and volatile zeroization
//!   on drop.
//! - `CanaryRedactor` scrubs leased secret material (and encoded variants) from
//!   child outputs and workspace diffs, emitting typed `ConfinementDenialCode`
//!   violations and triggering immediate emergency lease revocation.
//! - `SecretStorePlugin` keeps the kernel provider-neutral across zero-ceremony
//!   native backends (OIDC WIF, OS Keychain, KMS envelopes, OpenBao, AWS/GCP/
//!   Azure, K8s ESO, 1Password/Doppler/Infisical), with legacy Vault strictly an
//!   optional migration plugin.

use crate::core::confinement_assurance::{
    ConfinementDenialCode, ObservedSandboxLevel, RequiredSandboxLevel,
};
use crate::core::crypto_agility::encode_hex_lower;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::atomic::{Ordering, compiler_fence};
use std::sync::{Arc, Mutex};

pub const SECRET_REF_SCHEMA: &str = "decapod.secret.ref.v1";
pub const SECRET_STORE_SCHEMA: &str = "decapod.secret.store.v1";
pub const EPHEMERAL_LEASE_RECEIPT_SCHEMA: &str = "decapod.secret.lease-receipt.v1";
pub const SECRET_DRIFT_REPORT_SCHEMA: &str = "decapod.secret.drift.v1";

pub const MAX_SECRET_LEASE_TTL_SECS: u64 = 3600;
pub const OCI_TMPFS_SECRETS_ROOT: &str = "/run/decapod-secrets";
pub const CREDENTIAL_MATERIAL_FLOW_TAINT: &str = "credential_material";

/// Forbidden top-level or nested JSON property keys that indicate embedded
/// plaintext credential payloads rather than opaque secret references.
pub const FORBIDDEN_PLAINTEXT_JSON_KEYS: &[&str] = &[
    "value",
    "secret_value",
    "plaintext",
    "raw_secret",
    "password",
    "passwd",
    "private_key",
    "private_key_pem",
    "api_key",
    "access_token",
    "refresh_token",
    "client_secret",
    "dsn",
    "connection_string",
    "jwt",
    "bearer_token",
];

/// Volatile-zeroizing byte container that never exposes secret bytes via `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub struct ZeroizingBytes {
    inner: Vec<u8>,
}

impl ZeroizingBytes {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self { inner: bytes }
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.inner
    }

    pub fn len(&self) -> usize {
        self.inner.len()
    }

    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    pub fn zeroize_now(&mut self) {
        zeroize_slice(&mut self.inner);
        self.inner.clear();
    }
}

impl Drop for ZeroizingBytes {
    fn drop(&mut self) {
        zeroize_slice(&mut self.inner);
    }
}

impl fmt::Debug for ZeroizingBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ZeroizingBytes([REDACTED; {} bytes])", self.inner.len())
    }
}

fn zeroize_slice(buf: &mut [u8]) {
    for byte in buf.iter_mut() {
        // SAFETY: `byte` is a valid mutable reference to an initialized u8.
        unsafe {
            std::ptr::write_volatile(byte as *mut u8, 0u8);
        }
    }
    compiler_fence(Ordering::SeqCst);
}

/// Typed errors enforcing `INV-ZERO-PLAINTEXT-SECRETS` and confined leases.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretRegistryError {
    pub code: String,
    pub message: String,
}

impl SecretRegistryError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for SecretRegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for SecretRegistryError {}

/// Provider-neutral secret store classification prioritizing native zero-ceremony
/// identity/envelope stores over legacy standalone vault infrastructure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretStoreProviderKind {
    OidcWorkloadIdentity,
    OsKeychain,
    KmsEnvelope,
    OpenBao,
    AwsSecretsManager,
    AwsSsmParameterStore,
    GcpSecretManager,
    AzureKeyVault,
    KubernetesEsoCrd,
    OnePassword,
    Doppler,
    Infisical,
    /// Optional legacy migration adapter only — never a core kernel dependency.
    HashiCorpVaultMigration,
    /// Deterministic offline fixture store (zero disk persistence).
    InMemoryFixture,
}

impl SecretStoreProviderKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OidcWorkloadIdentity => "oidc_workload_identity",
            Self::OsKeychain => "os_keychain",
            Self::KmsEnvelope => "kms_envelope",
            Self::OpenBao => "openbao",
            Self::AwsSecretsManager => "aws_secrets_manager",
            Self::AwsSsmParameterStore => "aws_ssm_parameter_store",
            Self::GcpSecretManager => "gcp_secret_manager",
            Self::AzureKeyVault => "azure_key_vault",
            Self::KubernetesEsoCrd => "kubernetes_eso_crd",
            Self::OnePassword => "one_password",
            Self::Doppler => "doppler",
            Self::Infisical => "infisical",
            Self::HashiCorpVaultMigration => "hashicorp_vault_migration",
            Self::InMemoryFixture => "in_memory_fixture",
        }
    }

    pub const fn is_legacy_migration_only(self) -> bool {
        matches!(self, Self::HashiCorpVaultMigration)
    }
}

/// Confined runtime delivery mechanism for leased secret bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretDeliveryMode {
    /// Mounted strictly inside an OCI container tmpfs at `/run/decapod-secrets/<lease>/<key>` with mode `0400`.
    OciTmpfs0400,
    /// Passed strictly via an anonymous private inherited file descriptor (zero filesystem entry).
    PrivateInheritedFd,
}

/// Rotation and expiry metadata tracked without storing secret values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretRotationPolicy {
    pub max_age_days: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_rotated_epoch: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_epoch: Option<u64>,
    #[serde(default)]
    pub auto_rotate: bool,
}

/// Least-privilege ephemeral lease constraints attached to a `SecretRef`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretLeasePolicy {
    pub max_ttl_seconds: u64,
    pub require_confined_delivery: bool,
    pub allowed_delivery_modes: Vec<SecretDeliveryMode>,
    pub allowed_scopes: Vec<String>,
}

/// Zero-plaintext secret reference (`decapod.secret.ref.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretRef {
    pub schema: String,
    pub secret_ref_id: String,
    pub provider_kind: SecretStoreProviderKind,
    pub locator_uri: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mount: Option<String>,
    pub path: String,
    pub owning_component: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iac_module_ref: Option<String>,
    pub environment: String,
    pub workload_bindings: Vec<String>,
    pub expected_key_names: Vec<String>,
    pub rotation_policy: SecretRotationPolicy,
    pub lease_policy: SecretLeasePolicy,
}

/// Inspect arbitrary text for embedded plaintext secret material (DSNs with
/// credentials, PEM private keys, JWTs, well-known API token prefixes, or
/// inline `password=` / `secret=` assignments).
pub fn detect_plaintext_secret_violation(
    field: &str,
    text: &str,
) -> Result<(), SecretRegistryError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let lower = trimmed.to_ascii_lowercase();

    // 1. PEM private keys or certificate keys
    if trimmed.contains("-----BEGIN ") && trimmed.contains("PRIVATE KEY-----") {
        return Err(SecretRegistryError::new(
            "INV_ZERO_PLAINTEXT_SECRETS_VIOLATION",
            format!("field `{field}` contains an embedded PEM private key block"),
        ));
    }

    // 2. Database / cache DSNs with embedded credentials (`scheme://user:pass@host`)
    for scheme in [
        "postgres://",
        "postgresql://",
        "mysql://",
        "mariadb://",
        "mongodb://",
        "mongodb+srv://",
        "redis://",
        "rediss://",
        "amqp://",
        "amqps://",
    ] {
        if let Some(after) = lower.strip_prefix(scheme)
            && after.contains('@')
        {
            return Err(SecretRegistryError::new(
                "INV_ZERO_PLAINTEXT_SECRETS_VIOLATION",
                format!("field `{field}` contains a credential-bearing DSN ({scheme}...)"),
            ));
        }
    }
    if lower.contains("://")
        && let Some(after_scheme) = trimmed.split("://").nth(1)
    {
        let authority = after_scheme.split('/').next().unwrap_or("");
        if authority.contains('@') && authority.contains(':') {
            return Err(SecretRegistryError::new(
                "INV_ZERO_PLAINTEXT_SECRETS_VIOLATION",
                format!("field `{field}` contains embedded URI userinfo credentials"),
            ));
        }
    }

    // 3. JWT structure (`eyJ... . eyJ... . sig`)
    let dot_parts: Vec<&str> = trimmed.split('.').collect();
    if dot_parts.len() == 3
        && dot_parts[0].starts_with("eyJ")
        && dot_parts[1].starts_with("eyJ")
        && dot_parts[2].len() >= 16
    {
        return Err(SecretRegistryError::new(
            "INV_ZERO_PLAINTEXT_SECRETS_VIOLATION",
            format!("field `{field}` contains an embedded JWT credential"),
        ));
    }

    // 4. Static provider tokens & auth headers
    for marker in [
        "AKIA",
        "ASIA",
        "ghp_",
        "gho_",
        "ghs_",
        "github_pat_",
        "sk_live_",
        "sk_test_",
        "sk-ant-",
        "sk-proj-",
        "xoxb-",
        "xoxp-",
        "AIzaSy",
        "Bearer ",
        "Basic ",
    ] {
        if trimmed.contains(marker) {
            return Err(SecretRegistryError::new(
                "INV_ZERO_PLAINTEXT_SECRETS_VIOLATION",
                format!("field `{field}` contains a static credential token pattern (`{marker}`)"),
            ));
        }
    }

    // 5. Inline key=value secret assignments
    for kw in [
        "password=",
        "passwd=",
        "secret=",
        "api_key=",
        "apikey=",
        "private_key=",
        "access_token=",
        "client_secret=",
    ] {
        if lower.contains(kw) {
            return Err(SecretRegistryError::new(
                "INV_ZERO_PLAINTEXT_SECRETS_VIOLATION",
                format!(
                    "field `{field}` contains an inline plaintext credential assignment (`{kw}`)"
                ),
            ));
        }
    }

    Ok(())
}

/// Fail-closed check over a raw JSON value rejecting forbidden plaintext key
/// names and embedded secret patterns anywhere in the JSON tree.
pub fn reject_plaintext_in_json(
    value: &serde_json::Value,
    path: &str,
) -> Result<(), SecretRegistryError> {
    match value {
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                let k_lc = k.to_ascii_lowercase();
                if FORBIDDEN_PLAINTEXT_JSON_KEYS.contains(&k_lc.as_str()) {
                    return Err(SecretRegistryError::new(
                        "INV_ZERO_PLAINTEXT_SECRETS_VIOLATION",
                        format!(
                            "forbidden plaintext secret field `{path}.{k}` rejected by zero-plaintext invariant"
                        ),
                    ));
                }
                reject_plaintext_in_json(v, &format!("{path}.{k}"))?;
            }
            Ok(())
        }
        serde_json::Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                reject_plaintext_in_json(item, &format!("{path}[{i}]"))?;
            }
            Ok(())
        }
        serde_json::Value::String(s) => detect_plaintext_secret_violation(path, s),
        _ => Ok(()),
    }
}

impl SecretRef {
    pub fn validate(&self) -> Result<(), SecretRegistryError> {
        if self.schema != SECRET_REF_SCHEMA {
            return Err(SecretRegistryError::new(
                "SECRET_REF_INVALID_SCHEMA",
                format!(
                    "expected schema `{SECRET_REF_SCHEMA}`, got `{}`",
                    self.schema
                ),
            ));
        }
        if self.secret_ref_id.trim().is_empty()
            || self.secret_ref_id.len() > 128
            || self
                .secret_ref_id
                .chars()
                .any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(SecretRegistryError::new(
                "SECRET_REF_INVALID_ID",
                "secret_ref_id must be 1..=128 non-whitespace ASCII characters",
            ));
        }
        if self.locator_uri.trim().is_empty() || !self.locator_uri.contains("://") {
            return Err(SecretRegistryError::new(
                "SECRET_REF_INVALID_LOCATOR",
                "locator_uri must be a non-empty opaque URI (e.g. secret://provider/path)",
            ));
        }
        if self.path.trim().is_empty() || self.path.contains("..") {
            return Err(SecretRegistryError::new(
                "SECRET_REF_INVALID_PATH",
                "path must be non-empty and free of traversal segments",
            ));
        }
        if self.owning_component.trim().is_empty() || self.environment.trim().is_empty() {
            return Err(SecretRegistryError::new(
                "SECRET_REF_MISSING_OWNERSHIP",
                "owning_component and environment are mandatory",
            ));
        }
        if self.lease_policy.max_ttl_seconds == 0
            || self.lease_policy.max_ttl_seconds > MAX_SECRET_LEASE_TTL_SECS
        {
            return Err(SecretRegistryError::new(
                "SECRET_REF_INVALID_LEASE_TTL",
                format!("lease_policy.max_ttl_seconds must be in 1..={MAX_SECRET_LEASE_TTL_SECS}"),
            ));
        }
        if self.lease_policy.allowed_delivery_modes.is_empty() {
            return Err(SecretRegistryError::new(
                "SECRET_REF_NO_DELIVERY_MODE",
                "at least one confined delivery mode must be declared",
            ));
        }
        if !self.lease_policy.require_confined_delivery {
            return Err(SecretRegistryError::new(
                "SECRET_REF_CONFINEMENT_REQUIRED",
                "require_confined_delivery must be true",
            ));
        }
        if self.rotation_policy.max_age_days == 0 {
            return Err(SecretRegistryError::new(
                "SECRET_REF_INVALID_ROTATION_AGE",
                "rotation_policy.max_age_days must be >= 1",
            ));
        }

        // Enforce INV-ZERO-PLAINTEXT-SECRETS across all fields.
        for (field, val) in [
            ("secret_ref_id", self.secret_ref_id.as_str()),
            ("locator_uri", self.locator_uri.as_str()),
            ("path", self.path.as_str()),
            ("owning_component", self.owning_component.as_str()),
            ("environment", self.environment.as_str()),
        ] {
            detect_plaintext_secret_violation(field, val)?;
        }
        if let Some(ref m) = self.mount {
            detect_plaintext_secret_violation("mount", m)?;
        }
        if let Some(ref iac) = self.iac_module_ref {
            detect_plaintext_secret_violation("iac_module_ref", iac)?;
        }
        for wb in &self.workload_bindings {
            detect_plaintext_secret_violation("workload_bindings", wb)?;
        }
        for scope in &self.lease_policy.allowed_scopes {
            detect_plaintext_secret_violation("lease_policy.allowed_scopes", scope)?;
        }
        for key_name in &self.expected_key_names {
            if key_name.is_empty()
                || key_name.contains('=')
                || !key_name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
            {
                return Err(SecretRegistryError::new(
                    "INV_ZERO_PLAINTEXT_SECRETS_VIOLATION",
                    format!(
                        "expected_key_names entry `{key_name}` must be a key identifier only (no `=` or value bytes)"
                    ),
                ));
            }
            detect_plaintext_secret_violation("expected_key_names", key_name)?;
        }

        Ok(())
    }

    pub fn metadata_digest_sha256(&self) -> Result<String, SecretRegistryError> {
        let bytes = serde_json::to_vec(self)
            .map_err(|e| SecretRegistryError::new("SECRET_REF_SERIALIZE", e.to_string()))?;
        Ok(encode_hex_lower(&Sha256::digest(&bytes)))
    }
}

/// Deterministic in-memory registry of validated zero-plaintext `SecretRef` entries.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretRefRegistry {
    pub refs: BTreeMap<String, SecretRef>,
}

impl SecretRefRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, secret_ref: SecretRef) -> Result<(), SecretRegistryError> {
        secret_ref.validate()?;
        self.refs
            .insert(secret_ref.secret_ref_id.clone(), secret_ref);
        Ok(())
    }

    /// Parse and validate a registry JSON document fail-closed against
    /// `INV-ZERO-PLAINTEXT-SECRETS` before deserializing typed refs.
    pub fn from_json_str(raw: &str) -> Result<Self, SecretRegistryError> {
        let parsed: serde_json::Value = serde_json::from_str(raw)
            .map_err(|e| SecretRegistryError::new("SECRET_REGISTRY_INVALID_JSON", e.to_string()))?;
        reject_plaintext_in_json(&parsed, "$")?;

        let items: Vec<SecretRef> = if let Some(arr) = parsed.as_array() {
            serde_json::from_value(serde_json::Value::Array(arr.clone()))
                .map_err(|e| SecretRegistryError::new("SECRET_REF_SCHEMA_ERROR", e.to_string()))?
        } else if let Some(refs_val) = parsed.get("refs") {
            if refs_val.is_array() {
                serde_json::from_value(refs_val.clone()).map_err(|e| {
                    SecretRegistryError::new("SECRET_REF_SCHEMA_ERROR", e.to_string())
                })?
            } else {
                let map: BTreeMap<String, SecretRef> = serde_json::from_value(refs_val.clone())
                    .map_err(|e| {
                        SecretRegistryError::new("SECRET_REF_SCHEMA_ERROR", e.to_string())
                    })?;
                map.into_values().collect()
            }
        } else {
            let single: SecretRef = serde_json::from_value(parsed)
                .map_err(|e| SecretRegistryError::new("SECRET_REF_SCHEMA_ERROR", e.to_string()))?;
            vec![single]
        };

        let mut registry = Self::new();
        for item in items {
            registry.register(item)?;
        }
        Ok(registry)
    }

    pub fn list(&self) -> Vec<&SecretRef> {
        self.refs.values().collect()
    }

    pub fn inspect(&self, secret_ref_id: &str) -> Option<&SecretRef> {
        self.refs.get(secret_ref_id)
    }
}

/// Deterministic 7-class static-vs-target secret drift classification (`#2449`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretDriftClass {
    Undeclared,
    Orphaned,
    MissingInTarget,
    Unrotated,
    Expired,
    OverScoped,
    AuthUnavailable,
}

/// Metadata-only target observation returned by a `SecretStorePlugin`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TargetSecretObservation {
    pub secret_ref_id: String,
    pub exists_in_target: bool,
    pub auth_available: bool,
    #[serde(default)]
    pub observed_scopes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_last_rotated_epoch: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_expires_at_epoch: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Single deterministic drift finding.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SecretDriftFinding {
    pub secret_ref_id: String,
    pub drift_class: SecretDriftClass,
    pub detail: String,
}

/// Deterministic static-vs-target secret drift report (`decapod.secret.drift.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretDriftReport {
    pub schema: String,
    pub evaluated_at_epoch: u64,
    pub declared_count: usize,
    pub observed_count: usize,
    pub clean: bool,
    pub auth_unavailable_count: usize,
    pub findings: Vec<SecretDriftFinding>,
    pub report_digest_sha256: String,
}

/// Classify static registry refs vs code references vs live target metadata
/// observations deterministically without ever fabricating clean status when
/// target auth is unavailable.
pub fn classify_secret_drift(
    registry: &SecretRefRegistry,
    referenced_in_code: &BTreeSet<String>,
    observations: &[TargetSecretObservation],
    now_epoch: u64,
) -> Result<SecretDriftReport, SecretRegistryError> {
    let mut obs_by_id: BTreeMap<&str, &TargetSecretObservation> = BTreeMap::new();
    for obs in observations {
        obs_by_id.insert(obs.secret_ref_id.as_str(), obs);
    }

    let mut findings: BTreeSet<SecretDriftFinding> = BTreeSet::new();

    // 1. Undeclared secrets observed in target or code but absent from registry.
    for obs in observations {
        if !registry.refs.contains_key(&obs.secret_ref_id) && obs.exists_in_target {
            findings.insert(SecretDriftFinding {
                secret_ref_id: obs.secret_ref_id.clone(),
                drift_class: SecretDriftClass::Undeclared,
                detail: "secret exists in target store but is undeclared in decapod.secret.ref.v1 registry"
                    .to_string(),
            });
        }
    }
    for code_id in referenced_in_code {
        if !registry.refs.contains_key(code_id) {
            findings.insert(SecretDriftFinding {
                secret_ref_id: code_id.clone(),
                drift_class: SecretDriftClass::Undeclared,
                detail: "secret reference used by code/IaC is undeclared in registry".to_string(),
            });
        }
    }

    // 2. Evaluate each declared SecretRef.
    for (id, sref) in &registry.refs {
        if !referenced_in_code.contains(id) && sref.workload_bindings.is_empty() {
            findings.insert(SecretDriftFinding {
                secret_ref_id: id.clone(),
                drift_class: SecretDriftClass::Orphaned,
                detail: "declared secret reference has zero code/IaC references and zero workload bindings"
                    .to_string(),
            });
        }

        match obs_by_id.get(id.as_str()) {
            None => {
                findings.insert(SecretDriftFinding {
                    secret_ref_id: id.clone(),
                    drift_class: SecretDriftClass::AuthUnavailable,
                    detail:
                        "no target secret-store observation supplied; cannot assert clean parity"
                            .to_string(),
                });
            }
            Some(obs) => {
                if !obs.auth_available {
                    findings.insert(SecretDriftFinding {
                        secret_ref_id: id.clone(),
                        drift_class: SecretDriftClass::AuthUnavailable,
                        detail: obs.detail.clone().unwrap_or_else(|| {
                            "target secret store authentication unavailable".to_string()
                        }),
                    });
                    continue;
                }
                if !obs.exists_in_target {
                    findings.insert(SecretDriftFinding {
                        secret_ref_id: id.clone(),
                        drift_class: SecretDriftClass::MissingInTarget,
                        detail: "declared secret reference is absent in target secret store"
                            .to_string(),
                    });
                    continue;
                }

                // Expiry check
                let expires_at = obs
                    .observed_expires_at_epoch
                    .or(sref.rotation_policy.expires_at_epoch);
                if let Some(exp) = expires_at
                    && exp <= now_epoch
                {
                    findings.insert(SecretDriftFinding {
                        secret_ref_id: id.clone(),
                        drift_class: SecretDriftClass::Expired,
                        detail: format!("secret expired at epoch {exp} (now={now_epoch})"),
                    });
                }

                // Rotation age check
                let last_rotated = obs
                    .observed_last_rotated_epoch
                    .or(sref.rotation_policy.last_rotated_epoch);
                let max_age_secs = u64::from(sref.rotation_policy.max_age_days) * 86_400;
                match last_rotated {
                    None => {
                        findings.insert(SecretDriftFinding {
                            secret_ref_id: id.clone(),
                            drift_class: SecretDriftClass::Unrotated,
                            detail: "last rotation timestamp absent; rotation policy unproven"
                                .to_string(),
                        });
                    }
                    Some(rot) if now_epoch.saturating_sub(rot) > max_age_secs => {
                        findings.insert(SecretDriftFinding {
                            secret_ref_id: id.clone(),
                            drift_class: SecretDriftClass::Unrotated,
                            detail: format!(
                                "secret age exceeds max_age_days={} (last_rotated={rot}, now={now_epoch})",
                                sref.rotation_policy.max_age_days
                            ),
                        });
                    }
                    Some(_) => {}
                }

                // Least-privilege scope check
                let allowed: BTreeSet<&str> = sref
                    .lease_policy
                    .allowed_scopes
                    .iter()
                    .map(String::as_str)
                    .collect();
                let extra_scopes: Vec<&str> = obs
                    .observed_scopes
                    .iter()
                    .map(String::as_str)
                    .filter(|s| !allowed.contains(*s))
                    .collect();
                if !extra_scopes.is_empty() {
                    findings.insert(SecretDriftFinding {
                        secret_ref_id: id.clone(),
                        drift_class: SecretDriftClass::OverScoped,
                        detail: format!(
                            "target scopes exceed least-privilege allowlist: {}",
                            extra_scopes.join(", ")
                        ),
                    });
                }
            }
        }
    }

    let findings_vec: Vec<SecretDriftFinding> = findings.into_iter().collect();
    let auth_unavailable_count = findings_vec
        .iter()
        .filter(|f| f.drift_class == SecretDriftClass::AuthUnavailable)
        .count();
    let clean = findings_vec.is_empty();

    let digest_bytes = serde_json::to_vec(&(now_epoch, &findings_vec))
        .map_err(|e| SecretRegistryError::new("SECRET_DRIFT_SERIALIZE", e.to_string()))?;
    let report_digest_sha256 = encode_hex_lower(&Sha256::digest(&digest_bytes));

    Ok(SecretDriftReport {
        schema: SECRET_DRIFT_REPORT_SCHEMA.to_string(),
        evaluated_at_epoch: now_epoch,
        declared_count: registry.refs.len(),
        observed_count: observations.len(),
        clean,
        auth_unavailable_count,
        findings: findings_vec,
        report_digest_sha256,
    })
}

/// Confined runtime delivery descriptor emitted into metadata-only lease receipts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfinedDeliveryDescriptor {
    pub mode: SecretDeliveryMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mount_path: Option<String>,
    pub file_mode_octal: String,
    pub tmpfs_mount_options: Option<String>,
    pub zero_disk_persistence: bool,
    pub zeroize_on_drop: bool,
}

impl ConfinedDeliveryDescriptor {
    pub fn for_lease(mode: SecretDeliveryMode, lease_id: &str, key_name: &str) -> Self {
        match mode {
            SecretDeliveryMode::OciTmpfs0400 => Self {
                mode,
                mount_path: Some(format!("{OCI_TMPFS_SECRETS_ROOT}/{lease_id}/{key_name}")),
                file_mode_octal: "0400".to_string(),
                tmpfs_mount_options: Some("ro,nosuid,nodev,noexec,size=4m".to_string()),
                zero_disk_persistence: true,
                zeroize_on_drop: true,
            },
            SecretDeliveryMode::PrivateInheritedFd => Self {
                mode,
                mount_path: None,
                file_mode_octal: "0400".to_string(),
                tmpfs_mount_options: None,
                zero_disk_persistence: true,
                zeroize_on_drop: true,
            },
        }
    }
}

/// Request for an ephemeral confined credential lease under `ActionClass::CredentialAccess`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LeaseRequest {
    pub secret_ref_id: String,
    pub key_name: String,
    pub actor_id: String,
    pub task_id: String,
    pub requested_ttl_seconds: u64,
    pub delivery_mode: SecretDeliveryMode,
    pub required_sandbox: RequiredSandboxLevel,
    pub observed_sandbox: ObservedSandboxLevel,
    pub requested_scopes: Vec<String>,
}

impl LeaseRequest {
    /// Enforce confinement, zero-plaintext ID, TTL, scope, and delivery-mode
    /// invariants before a lease may be minted.
    pub fn validate_against(&self, secret_ref: &SecretRef) -> Result<(), SecretRegistryError> {
        secret_ref.validate()?;
        if self.secret_ref_id != secret_ref.secret_ref_id {
            return Err(SecretRegistryError::new(
                "SECRET_LEASE_REF_MISMATCH",
                "request secret_ref_id does not match target SecretRef",
            ));
        }
        detect_plaintext_secret_violation("lease_request.secret_ref_id", &self.secret_ref_id)?;
        detect_plaintext_secret_violation("lease_request.key_name", &self.key_name)?;
        if self.actor_id.trim().is_empty() || self.task_id.trim().is_empty() {
            return Err(SecretRegistryError::new(
                "SECRET_LEASE_MISSING_CUSTODY",
                "actor_id and task_id are mandatory for credential leases",
            ));
        }
        if !secret_ref.expected_key_names.is_empty()
            && !secret_ref.expected_key_names.contains(&self.key_name)
        {
            return Err(SecretRegistryError::new(
                "SECRET_LEASE_UNDECLARED_KEY",
                format!(
                    "key `{}` is not declared in SecretRef `{}`",
                    self.key_name, secret_ref.secret_ref_id
                ),
            ));
        }
        if self.requested_ttl_seconds == 0
            || self.requested_ttl_seconds > secret_ref.lease_policy.max_ttl_seconds
        {
            return Err(SecretRegistryError::new(
                "SECRET_LEASE_TTL_EXCEEDED",
                format!(
                    "requested TTL {}s exceeds policy bound 1..={}s",
                    self.requested_ttl_seconds, secret_ref.lease_policy.max_ttl_seconds
                ),
            ));
        }
        if !secret_ref
            .lease_policy
            .allowed_delivery_modes
            .contains(&self.delivery_mode)
        {
            return Err(SecretRegistryError::new(
                "SECRET_LEASE_DELIVERY_MODE_DENIED",
                "requested delivery mode is not allowed by SecretRef lease_policy",
            ));
        }
        // Require real OS container or Seatbelt/Seccomp confinement — never unconfined or rlimits-only.
        match self.observed_sandbox {
            ObservedSandboxLevel::OsContainer => {}
            ObservedSandboxLevel::SeatbeltOrSeccomp
                if self.delivery_mode == SecretDeliveryMode::PrivateInheritedFd
                    && self.required_sandbox != RequiredSandboxLevel::OsContainer => {}
            ObservedSandboxLevel::SeatbeltOrSeccomp => {
                return Err(SecretRegistryError::new(
                    "SECRET_LEASE_OCI_CONTAINER_REQUIRED",
                    "OciTmpfs0400 delivery requires ObservedSandboxLevel::OsContainer",
                ));
            }
            ObservedSandboxLevel::PosixRlimitsOnly | ObservedSandboxLevel::Unconfined => {
                return Err(SecretRegistryError::new(
                    "SECRET_LEASE_CONFINEMENT_DENIED",
                    "ActionClass::CredentialAccess refuses unconfined or POSIX-rlimits-only execution",
                ));
            }
        }
        let allowed_scopes: BTreeSet<&str> = secret_ref
            .lease_policy
            .allowed_scopes
            .iter()
            .map(String::as_str)
            .collect();
        for scope in &self.requested_scopes {
            if !allowed_scopes.contains(scope.as_str()) {
                return Err(SecretRegistryError::new(
                    "SECRET_LEASE_SCOPE_DENIED",
                    format!(
                        "requested scope `{scope}` exceeds SecretRef least-privilege allowlist"
                    ),
                ));
            }
        }
        Ok(())
    }
}

/// Metadata-only ephemeral lease proof safe for `ActionEffectReceipt` and audit logs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EphemeralLeaseReceipt {
    pub schema: String,
    pub lease_id: String,
    pub secret_ref_id: String,
    pub provider_kind: SecretStoreProviderKind,
    pub actor_id: String,
    pub task_id: String,
    pub issued_at_epoch: u64,
    pub expires_at_epoch: u64,
    pub delivery: ConfinedDeliveryDescriptor,
    pub flow_taint: String,
    pub revoked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at_epoch: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revocation_reason: Option<String>,
    pub receipt_digest_sha256: String,
}

impl EphemeralLeaseReceipt {
    pub fn is_expired(&self, now_epoch: u64) -> bool {
        now_epoch >= self.expires_at_epoch
    }
}

/// Receipt returned when an ephemeral lease is revoked normally or via emergency
/// canary-leak termination.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LeaseRevocationReceipt {
    pub lease_id: String,
    pub secret_ref_id: String,
    pub revoked_at_epoch: u64,
    pub reason: String,
    pub emergency: bool,
    pub already_revoked: bool,
}

/// Outcome of scanning child stdout/stderr or workspace diffs through `CanaryRedactor`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanaryScanResult {
    pub scrubbed_text: String,
    pub leaked: bool,
    pub matched_secret_ref_ids: Vec<String>,
    pub denial_code: Option<ConfinementDenialCode>,
    pub emergency_revocations: Vec<LeaseRevocationReceipt>,
}

/// Per-execution canary redactor holding zeroizing leased secret values and
/// scrubbing raw + hex-encoded variants from child outputs and workspace diffs.
pub struct CanaryRedactor {
    entries: Vec<(String, String, ZeroizingBytes)>,
}

impl fmt::Debug for CanaryRedactor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "CanaryRedactor([{} active canaries; REDACTED])",
            self.entries.len()
        )
    }
}

impl Default for CanaryRedactor {
    fn default() -> Self {
        Self::new()
    }
}

impl CanaryRedactor {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    pub fn register_canary(
        &mut self,
        lease_id: impl Into<String>,
        secret_ref_id: impl Into<String>,
        secret_bytes: &[u8],
    ) {
        if secret_bytes.len() >= 6 {
            self.entries.push((
                lease_id.into(),
                secret_ref_id.into(),
                ZeroizingBytes::new(secret_bytes.to_vec()),
            ));
        }
    }

    fn scan_and_scrub(
        &self,
        input: &str,
        denial_on_match: ConfinementDenialCode,
        plugin: Option<&dyn SecretStorePlugin>,
        now_epoch: u64,
    ) -> CanaryScanResult {
        let mut scrubbed = input.to_string();
        let mut matched_refs: BTreeSet<String> = BTreeSet::new();
        let mut matched_leases: BTreeSet<String> = BTreeSet::new();

        for (lease_id, ref_id, secret) in &self.entries {
            let mut hit = false;
            if let Ok(as_utf8) = std::str::from_utf8(secret.as_bytes())
                && !as_utf8.is_empty()
                && scrubbed.contains(as_utf8)
            {
                scrubbed = scrubbed.replace(as_utf8, "[REDACTED_SECRET_CANARY]");
                hit = true;
            }
            let as_hex = encode_hex_lower(secret.as_bytes());
            if !as_hex.is_empty() && scrubbed.contains(&as_hex) {
                scrubbed = scrubbed.replace(&as_hex, "[REDACTED_SECRET_CANARY_HEX]");
                hit = true;
            }
            let as_b64 = base64_std_encode(secret.as_bytes());
            if !as_b64.is_empty() && scrubbed.contains(&as_b64) {
                scrubbed = scrubbed.replace(&as_b64, "[REDACTED_SECRET_CANARY_B64]");
                hit = true;
            }
            if hit {
                matched_refs.insert(ref_id.clone());
                matched_leases.insert(lease_id.clone());
            }
        }

        let leaked = !matched_refs.is_empty();
        let mut emergency_revocations = Vec::new();
        if leaked && let Some(store) = plugin {
            for lease_id in &matched_leases {
                if let Ok(mut rev) = store.revoke_lease(
                    lease_id,
                    &format!("emergency revocation: {denial_on_match:?}"),
                    now_epoch,
                ) {
                    rev.emergency = true;
                    emergency_revocations.push(rev);
                }
            }
        }

        CanaryScanResult {
            scrubbed_text: scrubbed,
            leaked,
            matched_secret_ref_ids: matched_refs.into_iter().collect(),
            denial_code: if leaked { Some(denial_on_match) } else { None },
            emergency_revocations,
        }
    }

    pub fn scan_output(
        &self,
        output: &str,
        plugin: Option<&dyn SecretStorePlugin>,
        now_epoch: u64,
    ) -> CanaryScanResult {
        self.scan_and_scrub(
            output,
            ConfinementDenialCode::SecretCanaryLeakedInOutput,
            plugin,
            now_epoch,
        )
    }

    pub fn scan_workspace_diff(
        &self,
        diff: &str,
        plugin: Option<&dyn SecretStorePlugin>,
        now_epoch: u64,
    ) -> CanaryScanResult {
        self.scan_and_scrub(
            diff,
            ConfinementDenialCode::SecretCanaryLeakedInWorkspace,
            plugin,
            now_epoch,
        )
    }
}

fn base64_std_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Provider-neutral secret store plugin trait (`decapod.secret.store.v1`).
pub trait SecretStorePlugin: Send + Sync {
    fn provider_kind(&self) -> SecretStoreProviderKind;
    fn provider_id(&self) -> &str;
    fn is_legacy_migration_only(&self) -> bool {
        self.provider_kind().is_legacy_migration_only()
    }

    fn observe_metadata(
        &self,
        secret_ref: &SecretRef,
    ) -> Result<TargetSecretObservation, SecretRegistryError>;

    fn issue_ephemeral_lease(
        &self,
        secret_ref: &SecretRef,
        request: &LeaseRequest,
        now_epoch: u64,
    ) -> Result<(EphemeralLeaseReceipt, ZeroizingBytes), SecretRegistryError>;

    fn revoke_lease(
        &self,
        lease_id: &str,
        reason: &str,
        now_epoch: u64,
    ) -> Result<LeaseRevocationReceipt, SecretRegistryError>;
}

/// RAII lease guard that guarantees automatic revocation and memory zeroization
/// when a confined execution scope ends (whether normally or on error/panic).
pub struct ActiveSecretLease {
    receipt: EphemeralLeaseReceipt,
    material: ZeroizingBytes,
    plugin: Arc<dyn SecretStorePlugin>,
    revoked_explicitly: bool,
    revocation_epoch: u64,
}

impl fmt::Debug for ActiveSecretLease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ActiveSecretLease")
            .field("lease_id", &self.receipt.lease_id)
            .field("secret_ref_id", &self.receipt.secret_ref_id)
            .field("material", &"[REDACTED]")
            .field("revoked_explicitly", &self.revoked_explicitly)
            .finish()
    }
}

impl ActiveSecretLease {
    pub fn acquire(
        plugin: Arc<dyn SecretStorePlugin>,
        secret_ref: &SecretRef,
        request: &LeaseRequest,
        now_epoch: u64,
    ) -> Result<Self, SecretRegistryError> {
        request.validate_against(secret_ref)?;
        let (receipt, material) = plugin.issue_ephemeral_lease(secret_ref, request, now_epoch)?;
        Ok(Self {
            receipt,
            material,
            plugin,
            revoked_explicitly: false,
            revocation_epoch: now_epoch,
        })
    }

    pub fn receipt(&self) -> &EphemeralLeaseReceipt {
        &self.receipt
    }

    pub fn material_bytes(&self) -> &[u8] {
        self.material.as_bytes()
    }

    pub fn register_with_redactor(&self, redactor: &mut CanaryRedactor) {
        redactor.register_canary(
            &self.receipt.lease_id,
            &self.receipt.secret_ref_id,
            self.material.as_bytes(),
        );
    }

    pub fn revoke_now(
        mut self,
        reason: &str,
        now_epoch: u64,
    ) -> Result<LeaseRevocationReceipt, SecretRegistryError> {
        self.revocation_epoch = now_epoch;
        self.material.zeroize_now();
        self.revoked_explicitly = true;
        self.plugin
            .revoke_lease(&self.receipt.lease_id, reason, now_epoch)
    }
}

impl Drop for ActiveSecretLease {
    fn drop(&mut self) {
        self.material.zeroize_now();
        if !self.revoked_explicitly {
            let _ = self.plugin.revoke_lease(
                &self.receipt.lease_id,
                "raii_auto_revocation_on_scope_exit",
                self.revocation_epoch,
            );
        }
    }
}

struct StoredFixtureSecret {
    values: BTreeMap<String, ZeroizingBytes>,
    observation: TargetSecretObservation,
}

struct InMemoryStoreState {
    secrets: BTreeMap<String, StoredFixtureSecret>,
    leases: BTreeMap<String, EphemeralLeaseReceipt>,
    next_lease_seq: u64,
}

/// Deterministic zero-disk in-memory fixture adapter implementing
/// `SecretStorePlugin` for offline testing and reference verification.
pub struct InMemorySecretStorePlugin {
    provider_id: String,
    kind: SecretStoreProviderKind,
    state: Mutex<InMemoryStoreState>,
}

impl InMemorySecretStorePlugin {
    pub fn new(provider_id: impl Into<String>, kind: SecretStoreProviderKind) -> Self {
        Self {
            provider_id: provider_id.into(),
            kind,
            state: Mutex::new(InMemoryStoreState {
                secrets: BTreeMap::new(),
                leases: BTreeMap::new(),
                next_lease_seq: 1,
            }),
        }
    }

    /// Seed an in-memory secret entry strictly in RAM (never persisted to disk).
    pub fn seed_secret(
        &self,
        secret_ref_id: impl Into<String>,
        key_values: BTreeMap<String, Vec<u8>>,
        observation: TargetSecretObservation,
    ) {
        let mut guard = self.state.lock().expect("in-memory secret store lock");
        let zeroizing = key_values
            .into_iter()
            .map(|(k, v)| (k, ZeroizingBytes::new(v)))
            .collect();
        guard.secrets.insert(
            secret_ref_id.into(),
            StoredFixtureSecret {
                values: zeroizing,
                observation,
            },
        );
    }

    pub fn lease_receipt(&self, lease_id: &str) -> Option<EphemeralLeaseReceipt> {
        let guard = self.state.lock().expect("in-memory secret store lock");
        guard.leases.get(lease_id).cloned()
    }

    pub fn active_lease_count(&self, now_epoch: u64) -> usize {
        let guard = self.state.lock().expect("in-memory secret store lock");
        guard
            .leases
            .values()
            .filter(|r| !r.revoked && !r.is_expired(now_epoch))
            .count()
    }
}

impl SecretStorePlugin for InMemorySecretStorePlugin {
    fn provider_kind(&self) -> SecretStoreProviderKind {
        self.kind
    }

    fn provider_id(&self) -> &str {
        &self.provider_id
    }

    fn observe_metadata(
        &self,
        secret_ref: &SecretRef,
    ) -> Result<TargetSecretObservation, SecretRegistryError> {
        let guard = self.state.lock().expect("in-memory secret store lock");
        if let Some(entry) = guard.secrets.get(&secret_ref.secret_ref_id) {
            Ok(entry.observation.clone())
        } else {
            Ok(TargetSecretObservation {
                secret_ref_id: secret_ref.secret_ref_id.clone(),
                exists_in_target: false,
                auth_available: true,
                observed_scopes: Vec::new(),
                observed_last_rotated_epoch: None,
                observed_expires_at_epoch: None,
                detail: Some("absent in in-memory fixture store".to_string()),
            })
        }
    }

    fn issue_ephemeral_lease(
        &self,
        secret_ref: &SecretRef,
        request: &LeaseRequest,
        now_epoch: u64,
    ) -> Result<(EphemeralLeaseReceipt, ZeroizingBytes), SecretRegistryError> {
        request.validate_against(secret_ref)?;
        let mut guard = self.state.lock().expect("in-memory secret store lock");
        let Some(entry) = guard.secrets.get(&secret_ref.secret_ref_id) else {
            return Err(SecretRegistryError::new(
                "SECRET_NOT_FOUND_IN_STORE",
                format!("secret `{}` not found", secret_ref.secret_ref_id),
            ));
        };
        if !entry.observation.auth_available {
            return Err(SecretRegistryError::new(
                "SECRET_STORE_AUTH_UNAVAILABLE",
                "target secret store authentication unavailable",
            ));
        }
        let Some(material) = entry.values.get(&request.key_name) else {
            return Err(SecretRegistryError::new(
                "SECRET_KEY_NOT_FOUND",
                format!("key `{}` not found in target secret", request.key_name),
            ));
        };
        let leased_bytes = material.clone();

        let seq = guard.next_lease_seq;
        guard.next_lease_seq += 1;
        let lease_id = format!("lease_{:08}_{}", seq, now_epoch);
        let delivery = ConfinedDeliveryDescriptor::for_lease(
            request.delivery_mode,
            &lease_id,
            &request.key_name,
        );
        let expires_at_epoch = now_epoch.saturating_add(request.requested_ttl_seconds);

        let digest_payload = serde_json::json!({
            "lease_id": &lease_id,
            "secret_ref_id": &secret_ref.secret_ref_id,
            "provider_kind": self.kind.as_str(),
            "actor_id": &request.actor_id,
            "task_id": &request.task_id,
            "issued_at_epoch": now_epoch,
            "expires_at_epoch": expires_at_epoch,
            "delivery": &delivery,
            "flow_taint": CREDENTIAL_MATERIAL_FLOW_TAINT,
        });
        let receipt_digest_sha256 = encode_hex_lower(&Sha256::digest(
            serde_json::to_vec(&digest_payload)
                .map_err(|e| SecretRegistryError::new("LEASE_RECEIPT_SERIALIZE", e.to_string()))?,
        ));

        let receipt = EphemeralLeaseReceipt {
            schema: EPHEMERAL_LEASE_RECEIPT_SCHEMA.to_string(),
            lease_id: lease_id.clone(),
            secret_ref_id: secret_ref.secret_ref_id.clone(),
            provider_kind: self.kind,
            actor_id: request.actor_id.clone(),
            task_id: request.task_id.clone(),
            issued_at_epoch: now_epoch,
            expires_at_epoch,
            delivery,
            flow_taint: CREDENTIAL_MATERIAL_FLOW_TAINT.to_string(),
            revoked: false,
            revoked_at_epoch: None,
            revocation_reason: None,
            receipt_digest_sha256,
        };
        guard.leases.insert(lease_id, receipt.clone());
        Ok((receipt, leased_bytes))
    }

    fn revoke_lease(
        &self,
        lease_id: &str,
        reason: &str,
        now_epoch: u64,
    ) -> Result<LeaseRevocationReceipt, SecretRegistryError> {
        let mut guard = self.state.lock().expect("in-memory secret store lock");
        let Some(receipt) = guard.leases.get_mut(lease_id) else {
            return Err(SecretRegistryError::new(
                "SECRET_LEASE_NOT_FOUND",
                format!("unknown lease `{lease_id}`"),
            ));
        };
        let already_revoked = receipt.revoked;
        if !already_revoked {
            receipt.revoked = true;
            receipt.revoked_at_epoch = Some(now_epoch);
            receipt.revocation_reason = Some(reason.to_string());
        }
        Ok(LeaseRevocationReceipt {
            lease_id: lease_id.to_string(),
            secret_ref_id: receipt.secret_ref_id.clone(),
            revoked_at_epoch: receipt.revoked_at_epoch.unwrap_or(now_epoch),
            reason: receipt
                .revocation_reason
                .clone()
                .unwrap_or_else(|| reason.to_string()),
            emergency: reason.contains("emergency"),
            already_revoked,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_secret_ref() -> SecretRef {
        SecretRef {
            schema: SECRET_REF_SCHEMA.to_string(),
            secret_ref_id: "sec_ref:payments/signing-key".to_string(),
            provider_kind: SecretStoreProviderKind::OpenBao,
            locator_uri: "openbao://kv-v2/prod/payments/signing-key".to_string(),
            mount: Some("kv-v2".to_string()),
            path: "prod/payments/signing-key".to_string(),
            owning_component: "payments-api".to_string(),
            iac_module_ref: Some("infra/modules/payments".to_string()),
            environment: "prod".to_string(),
            workload_bindings: vec!["svc:payments-api".to_string()],
            expected_key_names: vec!["SIGNING_TOKEN".to_string()],
            rotation_policy: SecretRotationPolicy {
                max_age_days: 30,
                last_rotated_epoch: Some(1_700_000_000),
                expires_at_epoch: Some(1_710_000_000),
                auto_rotate: true,
            },
            lease_policy: SecretLeasePolicy {
                max_ttl_seconds: 300,
                require_confined_delivery: true,
                allowed_delivery_modes: vec![
                    SecretDeliveryMode::OciTmpfs0400,
                    SecretDeliveryMode::PrivateInheritedFd,
                ],
                allowed_scopes: vec!["payments:sign".to_string()],
            },
        }
    }

    #[test]
    fn inv_zero_plaintext_secrets_rejects_embedded_credentials() {
        let bad_json = r#"{
            "schema": "decapod.secret.ref.v1",
            "secret_ref_id": "sec_ref:db",
            "provider_kind": "openbao",
            "locator_uri": "postgres://admin:supersecret@db.internal:5432/prod",
            "path": "prod/db",
            "owning_component": "api",
            "environment": "prod",
            "workload_bindings": ["svc:api"],
            "expected_key_names": ["DB_URL"],
            "rotation_policy": { "max_age_days": 30 },
            "lease_policy": {
                "max_ttl_seconds": 300,
                "require_confined_delivery": true,
                "allowed_delivery_modes": ["oci_tmpfs0400"],
                "allowed_scopes": ["db:read"]
            },
            "value": "raw-secret-value"
        }"#;
        let err = SecretRefRegistry::from_json_str(bad_json).unwrap_err();
        assert_eq!(err.code, "INV_ZERO_PLAINTEXT_SECRETS_VIOLATION");

        let mut pem_ref = sample_secret_ref();
        pem_ref.locator_uri =
            "secret://-----BEGIN PRIVATE KEY-----MIIEvQIBADANBg-----END PRIVATE KEY-----"
                .to_string();
        assert_eq!(
            pem_ref.validate().unwrap_err().code,
            "INV_ZERO_PLAINTEXT_SECRETS_VIOLATION"
        );

        let mut jwt_ref = sample_secret_ref();
        jwt_ref.path =
            "eyJhbGciOiJFZERTQSJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.abcdefghijklmnopqrstuv".to_string();
        assert_eq!(
            jwt_ref.validate().unwrap_err().code,
            "INV_ZERO_PLAINTEXT_SECRETS_VIOLATION"
        );
    }

    #[test]
    fn ephemeral_lease_raii_auto_revocation_and_canary_redaction() {
        let sref = sample_secret_ref();
        let store = Arc::new(InMemorySecretStorePlugin::new(
            "openbao-fixture",
            SecretStoreProviderKind::OpenBao,
        ));
        let canary = b"CANARY_EPHEMERAL_TOKEN_9f8e7d6c";
        store.seed_secret(
            &sref.secret_ref_id,
            BTreeMap::from([("SIGNING_TOKEN".to_string(), canary.to_vec())]),
            TargetSecretObservation {
                secret_ref_id: sref.secret_ref_id.clone(),
                exists_in_target: true,
                auth_available: true,
                observed_scopes: vec!["payments:sign".to_string()],
                observed_last_rotated_epoch: Some(1_700_000_000),
                observed_expires_at_epoch: Some(1_710_000_000),
                detail: None,
            },
        );

        let req = LeaseRequest {
            secret_ref_id: sref.secret_ref_id.clone(),
            key_name: "SIGNING_TOKEN".to_string(),
            actor_id: "agent-wave3".to_string(),
            task_id: "secu_test".to_string(),
            requested_ttl_seconds: 120,
            delivery_mode: SecretDeliveryMode::OciTmpfs0400,
            required_sandbox: RequiredSandboxLevel::OsContainer,
            observed_sandbox: ObservedSandboxLevel::OsContainer,
            requested_scopes: vec!["payments:sign".to_string()],
        };

        let lease_id: String;
        {
            let lease = ActiveSecretLease::acquire(store.clone(), &sref, &req, 1_700_000_100)
                .expect("acquire confined lease");
            lease_id = lease.receipt().lease_id.clone();
            assert_eq!(lease.receipt().flow_taint, CREDENTIAL_MATERIAL_FLOW_TAINT);
            assert!(
                lease
                    .receipt()
                    .delivery
                    .mount_path
                    .as_deref()
                    .unwrap()
                    .starts_with(OCI_TMPFS_SECRETS_ROOT)
            );
            assert_eq!(lease.receipt().delivery.file_mode_octal, "0400");
            assert_eq!(store.active_lease_count(1_700_000_110), 1);

            // Simulate adversarial leak in stdout & workspace diff
            let mut redactor = CanaryRedactor::new();
            lease.register_with_redactor(&mut redactor);
            let out_scan = redactor.scan_output(
                "stdout leaked CANARY_EPHEMERAL_TOKEN_9f8e7d6c here",
                Some(store.as_ref()),
                1_700_000_120,
            );
            assert!(out_scan.leaked);
            assert!(!out_scan.scrubbed_text.contains("CANARY_EPHEMERAL_TOKEN"));
            assert_eq!(
                out_scan.denial_code,
                Some(ConfinementDenialCode::SecretCanaryLeakedInOutput)
            );
            assert_eq!(out_scan.emergency_revocations.len(), 1);
            assert!(out_scan.emergency_revocations[0].emergency);
        }

        // Verify lease is revoked in store after emergency revocation & drop
        let final_receipt = store.lease_receipt(&lease_id).unwrap();
        assert!(final_receipt.revoked);
        assert_eq!(store.active_lease_count(1_700_000_130), 0);
    }

    #[test]
    fn drift_classifier_emits_all_seven_drift_classes() {
        let mut reg = SecretRefRegistry::new();
        let mut orphaned = sample_secret_ref();
        orphaned.secret_ref_id = "sec_ref:orphaned".to_string();
        orphaned.workload_bindings.clear();
        reg.register(orphaned).unwrap();

        let mut missing = sample_secret_ref();
        missing.secret_ref_id = "sec_ref:missing".to_string();
        reg.register(missing).unwrap();

        let mut stale = sample_secret_ref();
        stale.secret_ref_id = "sec_ref:stale".to_string();
        reg.register(stale).unwrap();

        let mut no_auth = sample_secret_ref();
        no_auth.secret_ref_id = "sec_ref:no_auth".to_string();
        reg.register(no_auth).unwrap();

        let referenced = BTreeSet::from([
            "sec_ref:missing".to_string(),
            "sec_ref:stale".to_string(),
            "sec_ref:no_auth".to_string(),
        ]);

        let now = 1_720_000_000;
        let observations = vec![
            TargetSecretObservation {
                secret_ref_id: "sec_ref:undeclared_prod".to_string(),
                exists_in_target: true,
                auth_available: true,
                observed_scopes: vec![],
                observed_last_rotated_epoch: Some(now),
                observed_expires_at_epoch: None,
                detail: None,
            },
            TargetSecretObservation {
                secret_ref_id: "sec_ref:orphaned".to_string(),
                exists_in_target: true,
                auth_available: true,
                observed_scopes: vec!["payments:sign".to_string()],
                observed_last_rotated_epoch: Some(now - 10),
                observed_expires_at_epoch: Some(now + 1000),
                detail: None,
            },
            TargetSecretObservation {
                secret_ref_id: "sec_ref:missing".to_string(),
                exists_in_target: false,
                auth_available: true,
                observed_scopes: vec![],
                observed_last_rotated_epoch: None,
                observed_expires_at_epoch: None,
                detail: None,
            },
            TargetSecretObservation {
                secret_ref_id: "sec_ref:stale".to_string(),
                exists_in_target: true,
                auth_available: true,
                observed_scopes: vec!["payments:sign".to_string(), "admin:*".to_string()],
                observed_last_rotated_epoch: Some(1_700_000_000),
                observed_expires_at_epoch: Some(1_710_000_000),
                detail: None,
            },
            TargetSecretObservation {
                secret_ref_id: "sec_ref:no_auth".to_string(),
                exists_in_target: false,
                auth_available: false,
                observed_scopes: vec![],
                observed_last_rotated_epoch: None,
                observed_expires_at_epoch: None,
                detail: Some("OIDC token expired".to_string()),
            },
        ];

        let report = classify_secret_drift(&reg, &referenced, &observations, now).unwrap();
        assert!(!report.clean);
        assert_eq!(report.auth_unavailable_count, 1);
        let classes: BTreeSet<SecretDriftClass> =
            report.findings.iter().map(|f| f.drift_class).collect();
        for expected in [
            SecretDriftClass::Undeclared,
            SecretDriftClass::Orphaned,
            SecretDriftClass::MissingInTarget,
            SecretDriftClass::Unrotated,
            SecretDriftClass::Expired,
            SecretDriftClass::OverScoped,
            SecretDriftClass::AuthUnavailable,
        ] {
            assert!(
                classes.contains(&expected),
                "missing drift class {expected:?}"
            );
        }
    }
}
