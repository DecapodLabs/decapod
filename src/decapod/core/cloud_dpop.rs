//! Device-bound Ed25519 keypair custody and RFC 9449 DPoP proof generation (#1778, #1033).
//!
//! Private key material is bound to an origin + canonical repository scope,
//! persisted via OS keychain when enabled or a strict mode-0600 private-store
//! fallback outside any repository checkout, and never serialized to tracked
//! config files, environment variables, command arguments, URLs, or logs.

use crate::core::error::{CloudAuthDiagnostic, CloudAuthErrorCode, CloudAuthStatus, DecapodError};
use crate::core::fs_permissions::ensure_private_dir;
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

const DEVICE_KEY_SCHEMA_VERSION: u32 = 1;
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows", test))]
const KEYSTORE_SERVICE: &str = "com.decapod.cloud.device-key";
pub const MAX_DPOP_CLOCK_SKEW_SECONDS: i64 = 300;
/// Version of the `decapod_req` DPoP request-integrity extension claim (`#2041`, Dactyl `#167`).
pub const DPOP_REQUEST_INTEGRITY_VERSION: u8 = 1;
/// Maximum retained `jti` entries in a bounded [`DpopReplayGuard`].
pub const MAX_DPOP_REPLAY_CACHE_ENTRIES: usize = 4096;
/// Maximum byte length of an immutable repository/task scope attached to `decapod_req`.
pub const MAX_DPOP_SCOPE_LEN: usize = 256;
/// Canonical first-party signed Decapod Cloud API origin (`#2041`).
pub const FIRST_PARTY_CLOUD_ORIGIN: &str = "https://api.decapodlabs.ai";

/// Versioned `decapod_req` application-specific integrity claim embedded in
/// RFC 9449 Ed25519 DPoP proofs (`#2041`, companion Dactyl `#167`).
///
/// Binds the finalized canonical target+query (`target_sha256`), the exact
/// serialized outbound body bytes including empty bodies (`body_sha256`), and
/// an optional immutable repository scope (`scope`) into the signed JWT payload
/// while keeping mandatory RFC 9449 claims (`htm`, `htu`, `ath`, `iat`, `jti`,
/// `nonce`, `aud`) compliant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DpopRequestIntegrity {
    pub version: u8,
    pub target_sha256: String,
    pub body_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
}

impl DpopRequestIntegrity {
    /// Construct a validated version-1 request integrity claim from precomputed
    /// base64url-unpadded SHA-256 target and body digests.
    pub fn version_1(target_sha256: String, body_sha256: String) -> Result<Self, DecapodError> {
        let integrity = Self {
            version: DPOP_REQUEST_INTEGRITY_VERSION,
            target_sha256,
            body_sha256,
            scope: None,
        };
        integrity.validate()?;
        Ok(integrity)
    }

    /// Compute a version-1 request integrity claim directly from the finalized
    /// request URL (including exact serialized query, excluding `#fragment`) and
    /// exact serialized outbound body bytes (including empty bodies).
    pub fn from_request(url: &str, body: &[u8]) -> Result<Self, DecapodError> {
        let target_sha256 = dpop_target_sha256(url)?;
        let body_sha256 = dpop_body_sha256(body);
        Self::version_1(target_sha256, body_sha256)
    }

    /// Convert and validate a finalized Dactyl [`dactyl_db::RequestProofIntegrity`].
    pub fn from_dactyl(
        integrity: &memoria_core::data_handler::RequestProofIntegrity,
    ) -> Result<Self, DecapodError> {
        if integrity.version() != DPOP_REQUEST_INTEGRITY_VERSION {
            return Err(DecapodError::ValidationError(format!(
                "DPOP_UNSUPPORTED_INTEGRITY_VERSION: unsupported decapod_req version {}",
                integrity.version()
            )));
        }
        Self::version_1(
            integrity.target_sha256().to_string(),
            integrity.body_sha256().to_string(),
        )
    }

    /// Attach a validated immutable repository scope to this integrity claim.
    pub fn with_scope(mut self, scope: impl Into<String>) -> Result<Self, DecapodError> {
        self.scope = Some(validate_dpop_scope(&scope.into())?);
        Ok(self)
    }

    /// Validate version, base64url-unpadded 32-byte SHA-256 digests, and optional scope.
    pub fn validate(&self) -> Result<(), DecapodError> {
        if self.version != DPOP_REQUEST_INTEGRITY_VERSION {
            return Err(DecapodError::ValidationError(format!(
                "DPOP_UNSUPPORTED_INTEGRITY_VERSION: unsupported decapod_req version {}",
                self.version
            )));
        }
        validate_base64url_sha256("decapod_req.target_sha256", &self.target_sha256)?;
        validate_base64url_sha256("decapod_req.body_sha256", &self.body_sha256)?;
        if let Some(scope) = self.scope.as_deref() {
            let normalized = validate_dpop_scope(scope)?;
            if normalized != scope {
                return Err(DecapodError::ValidationError(
                    "DPOP_INVALID_SCOPE: decapod_req.scope must not have leading/trailing whitespace"
                        .into(),
                ));
            }
        }
        Ok(())
    }
}

/// Low-level signing inputs for [`DeviceKeyMaterial::sign_dpop_proof_with_integrity`].
#[derive(Debug, Clone)]
pub struct DpopSigningRequest<'a> {
    pub method: &'a str,
    pub url: &'a str,
    pub ath: Option<&'a str>,
    pub nonce: Option<&'a str>,
    pub audience: Option<&'a str>,
    pub request_integrity: Option<&'a DpopRequestIntegrity>,
    pub now_secs: Option<i64>,
}

/// High-level finalized HTTP request inputs for [`DeviceKeyMaterial::sign_dpop_request_proof`].
#[derive(Debug, Clone)]
pub struct DpopFullRequest<'a> {
    pub method: &'a str,
    pub url: &'a str,
    pub body: &'a [u8],
    pub access_token: Option<&'a str>,
    pub nonce: Option<&'a str>,
    pub audience: Option<&'a str>,
    pub scope: Option<&'a str>,
    pub now_secs: Option<i64>,
}

impl<'a> DpopFullRequest<'a> {
    pub fn new(method: &'a str, url: &'a str, body: &'a [u8]) -> Self {
        Self {
            method,
            url,
            body,
            access_token: None,
            nonce: None,
            audience: None,
            scope: None,
            now_secs: None,
        }
    }

    pub fn with_access_token(mut self, token: &'a str) -> Self {
        self.access_token = Some(token);
        self
    }

    pub fn with_nonce(mut self, nonce: &'a str) -> Self {
        self.nonce = Some(nonce);
        self
    }

    pub fn with_audience(mut self, audience: &'a str) -> Self {
        self.audience = Some(audience);
        self
    }

    pub fn with_scope(mut self, scope: &'a str) -> Self {
        self.scope = Some(scope);
        self
    }

    pub fn with_now_secs(mut self, now_secs: i64) -> Self {
        self.now_secs = Some(now_secs);
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKeyStorageBackend {
    OsKeychain,
    PrivateFile0600,
}

impl DeviceKeyStorageBackend {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OsKeychain => "os_keychain",
            Self::PrivateFile0600 => "private_file_0600",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicEd25519Jwk {
    pub crv: String,
    pub kty: String,
    pub x: String,
}

impl PublicEd25519Jwk {
    pub fn from_public_bytes(pub_bytes: &[u8]) -> Result<Self, DecapodError> {
        if pub_bytes.len() != 32 {
            return Err(DecapodError::ValidationError(
                "Ed25519 public key must be 32 bytes".to_string(),
            ));
        }
        Ok(Self {
            crv: "Ed25519".to_string(),
            kty: "OKP".to_string(),
            x: base64url_encode(pub_bytes),
        })
    }

    /// Canonical RFC 7638 JWK JSON with keys sorted lexicographically: crv, kty, x.
    pub fn canonical_rfc7638_json(&self) -> String {
        format!(
            "{{\"crv\":\"{}\",\"kty\":\"{}\",\"x\":\"{}\"}}",
            self.crv, self.kty, self.x
        )
    }

    /// RFC 7638 SHA-256 JWK thumbprint encoded with base64url (no padding).
    pub fn thumbprint_jkt(&self) -> String {
        let digest = Sha256::digest(self.canonical_rfc7638_json().as_bytes());
        base64url_encode(&digest)
    }

    /// Explicit `decapod.crypto-agility.v1` descriptor for RFC 9449 Ed25519 DPoP proofs (`#2454`).
    pub fn crypto_agility_descriptor(
        &self,
    ) -> crate::core::crypto_agility::CryptoAgilityDescriptor {
        crate::core::crypto_agility::CryptoAgilityDescriptor::classical_ed25519_sha256()
    }
}

pub struct DeviceKeyMaterial {
    pkcs8_bytes: Vec<u8>,
    pub public_jwk: PublicEd25519Jwk,
    pub jkt: String,
    pub backend: DeviceKeyStorageBackend,
    pub created_at: i64,
}

impl Drop for DeviceKeyMaterial {
    fn drop(&mut self) {
        zeroize_bytes(&mut self.pkcs8_bytes);
    }
}

impl fmt::Debug for DeviceKeyMaterial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceKeyMaterial")
            .field("pkcs8_bytes", &"[REDACTED]")
            .field("jkt", &self.jkt)
            .field("backend", &self.backend)
            .field("created_at", &self.created_at)
            .finish()
    }
}

impl DeviceKeyMaterial {
    pub fn generate(backend: DeviceKeyStorageBackend) -> Result<Self, DecapodError> {
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).map_err(|_| {
            DecapodError::ValidationError("failed to generate device Ed25519 keypair".to_string())
        })?;
        Self::from_pkcs8(pkcs8.as_ref().to_vec(), backend, current_unix_seconds())
    }

    pub fn from_pkcs8(
        pkcs8_bytes: Vec<u8>,
        backend: DeviceKeyStorageBackend,
        created_at: i64,
    ) -> Result<Self, DecapodError> {
        let pair = Ed25519KeyPair::from_pkcs8(&pkcs8_bytes).map_err(|_| {
            DecapodError::CloudAuth(CloudAuthDiagnostic::new(
                CloudAuthStatus::Unauthorized,
                "Stored device signing key could not be decoded",
                "Re-enroll this device using `decapod cloud login --restart`.",
            ))
        })?;
        let public_jwk = PublicEd25519Jwk::from_public_bytes(pair.public_key().as_ref())?;
        let jkt = public_jwk.thumbprint_jkt();
        Ok(Self {
            pkcs8_bytes,
            public_jwk,
            jkt,
            backend,
            created_at,
        })
    }

    /// Generate a fresh RFC 9449 DPoP proof JWT bound to HTTP method, canonical
    /// target URI (`htm`/`htu`), optional access token (`ath` computed from raw
    /// token), server `nonce`, and `aud`.
    pub fn sign_dpop_proof(
        &self,
        method: &str,
        url: &str,
        access_token: Option<&str>,
        nonce: Option<&str>,
        audience: Option<&str>,
        now_secs: Option<i64>,
    ) -> Result<String, DecapodError> {
        let ath = access_token.map(dpop_access_token_hash).transpose()?;
        self.sign_dpop_proof_with_ath(method, url, ath.as_deref(), nonce, audience, now_secs)
    }

    /// Generate a fresh RFC 9449 DPoP proof JWT using a precomputed base64url
    /// SHA-256 `ath` digest (such as `dactyl_db::RequestProofInput::access_token_sha256`).
    pub fn sign_dpop_proof_with_ath(
        &self,
        method: &str,
        url: &str,
        ath: Option<&str>,
        nonce: Option<&str>,
        audience: Option<&str>,
        now_secs: Option<i64>,
    ) -> Result<String, DecapodError> {
        self.sign_dpop_proof_with_integrity(&DpopSigningRequest {
            method,
            url,
            ath,
            nonce,
            audience,
            request_integrity: None,
            now_secs,
        })
    }

    /// Generate a fresh full-payload, session-bound Ed25519 DPoP proof JWT from
    /// finalized HTTP request bytes (`#2041`).
    pub fn sign_dpop_request_proof(
        &self,
        request: &DpopFullRequest<'_>,
    ) -> Result<String, DecapodError> {
        let ath = request
            .access_token
            .map(dpop_access_token_hash)
            .transpose()?;
        let mut integrity = DpopRequestIntegrity::from_request(request.url, request.body)?;
        if let Some(scope) = request.scope {
            integrity = integrity.with_scope(scope)?;
        }
        self.sign_dpop_proof_with_integrity(&DpopSigningRequest {
            method: request.method,
            url: request.url,
            ath: ath.as_deref(),
            nonce: request.nonce,
            audience: request.audience,
            request_integrity: Some(&integrity),
            now_secs: request.now_secs,
        })
    }

    /// Generate a fresh RFC 9449 Ed25519 DPoP proof JWT with optional versioned
    /// `decapod_req` full-request integrity claims (`#2041`).
    pub fn sign_dpop_proof_with_integrity(
        &self,
        req: &DpopSigningRequest<'_>,
    ) -> Result<String, DecapodError> {
        let pair = Ed25519KeyPair::from_pkcs8(&self.pkcs8_bytes).map_err(|_| {
            DecapodError::ValidationError("device signing key is unavailable or corrupt".into())
        })?;
        let htm = normalize_http_method(req.method)?;
        let htu = canonical_dpop_htu(req.url)?;
        let iat = req.now_secs.unwrap_or_else(current_unix_seconds);
        let jti = random_jti()?;

        if let Some(integrity) = req.request_integrity {
            integrity.validate()?;
        }

        let header = serde_json::json!({
            "typ": "dpop+jwt",
            "alg": "EdDSA",
            "jwk": self.public_jwk,
        });

        let mut claims = serde_json::Map::new();
        claims.insert("jti".to_string(), serde_json::Value::String(jti));
        claims.insert("htm".to_string(), serde_json::Value::String(htm));
        claims.insert("htu".to_string(), serde_json::Value::String(htu));
        claims.insert("iat".to_string(), serde_json::Value::Number(iat.into()));
        if let Some(ath) = req.ath {
            let trimmed = ath.trim();
            if !trimmed.is_empty() {
                if req.request_integrity.is_some() {
                    validate_base64url_sha256("ath", trimmed)?;
                } else if trimmed.len() > 256 || !trimmed.bytes().all(|b| b.is_ascii_graphic()) {
                    return Err(DecapodError::ValidationError(
                        "DPoP ath must be printable ASCII without whitespace or control characters"
                            .into(),
                    ));
                }
                claims.insert(
                    "ath".to_string(),
                    serde_json::Value::String(trimmed.to_string()),
                );
            }
        }
        if let Some(nonce) = req.nonce {
            let trimmed = nonce.trim();
            if !trimmed.is_empty() {
                if trimmed.len() > 256 || !trimmed.bytes().all(|b| b.is_ascii_graphic()) {
                    return Err(DecapodError::ValidationError(
                        "DPoP nonce must be 1..=256 printable ASCII characters".into(),
                    ));
                }
                claims.insert(
                    "nonce".to_string(),
                    serde_json::Value::String(trimmed.to_string()),
                );
            }
        }
        if let Some(aud) = req.audience {
            let trimmed = aud.trim();
            if !trimmed.is_empty() {
                if trimmed.len() > 512
                    || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
                {
                    return Err(DecapodError::ValidationError(
                        "DPoP aud must not contain whitespace or control characters".into(),
                    ));
                }
                claims.insert(
                    "aud".to_string(),
                    serde_json::Value::String(trimmed.to_string()),
                );
            }
        }
        if let Some(integrity) = req.request_integrity {
            let value = serde_json::to_value(integrity).map_err(|e| {
                DecapodError::ValidationError(format!("failed to encode decapod_req claim: {e}"))
            })?;
            claims.insert("decapod_req".to_string(), value);
        }

        let header_bytes = serde_json::to_vec(&header).map_err(|e| {
            DecapodError::ValidationError(format!("failed to encode DPoP header: {e}"))
        })?;
        let claims_bytes = serde_json::to_vec(&serde_json::Value::Object(claims)).map_err(|e| {
            DecapodError::ValidationError(format!("failed to encode DPoP claims: {e}"))
        })?;

        let signing_input = format!(
            "{}.{}",
            base64url_encode(&header_bytes),
            base64url_encode(&claims_bytes)
        );
        let sig = pair.sign(signing_input.as_bytes());
        Ok(format!(
            "{signing_input}.{}",
            base64url_encode(sig.as_ref())
        ))
    }
}

#[derive(Serialize, Deserialize)]
struct PersistedDeviceKeyRecord {
    schema_version: u32,
    origin: String,
    repository: String,
    jkt: String,
    pkcs8_b64url: String,
    created_at: i64,
}

impl Drop for PersistedDeviceKeyRecord {
    fn drop(&mut self) {
        zeroize_string(&mut self.pkcs8_b64url);
    }
}

#[derive(Debug, Clone)]
pub struct DeviceKeyStore {
    origin: String,
    repository: String,
    scope_key: String,
    file_path: PathBuf,
    allow_os_keychain: bool,
}

impl DeviceKeyStore {
    pub fn for_project(
        origin: &str,
        repository: &str,
        project_root: &Path,
    ) -> Result<Self, DecapodError> {
        let base_dir = device_keys_root_dir(project_root)?;
        let mut store = Self::with_root_dir(origin, repository, project_root, &base_dir)?;
        store.allow_os_keychain = should_use_os_keychain(&base_dir);
        Ok(store)
    }

    pub fn with_root_dir(
        origin: &str,
        repository: &str,
        project_root: &Path,
        base_dir: &Path,
    ) -> Result<Self, DecapodError> {
        let canonical_base = canonicalize_with_nonexistent_tail(base_dir);
        if let Ok(canonical_project) = project_root.canonicalize()
            && canonical_base.starts_with(&canonical_project)
        {
            return Err(DecapodError::ValidationError(
                "DEVICE_KEY_PATH_FORBIDDEN: device signing keys must reside outside repository directories"
                    .to_string(),
            ));
        }
        let scope_key = scope_hash(origin, repository);
        let file_path = base_dir.join(format!("{scope_key}.pkcs8.json"));
        Ok(Self {
            origin: origin.trim_end_matches('/').to_string(),
            repository: repository.trim().to_string(),
            scope_key,
            file_path,
            allow_os_keychain: false,
        })
    }

    pub fn file_path(&self) -> &Path {
        &self.file_path
    }

    #[cfg(test)]
    pub(crate) fn with_os_keychain(mut self, allow: bool) -> Self {
        self.allow_os_keychain = allow;
        self
    }

    pub fn load(&self) -> Result<Option<DeviceKeyMaterial>, DecapodError> {
        if self.allow_os_keychain
            && let Some(raw) = keychain_load(&self.scope_key)?
        {
            let record: PersistedDeviceKeyRecord = serde_json::from_str(&raw).map_err(|_| {
                DecapodError::ValidationError("DEVICE_KEY_CORRUPT: keychain record invalid".into())
            })?;
            return self
                .decode_record(record, DeviceKeyStorageBackend::OsKeychain)
                .map(Some);
        }
        self.load_from_private_file()
    }

    pub fn load_or_create(&self) -> Result<DeviceKeyMaterial, DecapodError> {
        if let Some(existing) = self.load()? {
            return Ok(existing);
        }
        let target_backend = if self.allow_os_keychain {
            DeviceKeyStorageBackend::OsKeychain
        } else {
            DeviceKeyStorageBackend::PrivateFile0600
        };
        let key = DeviceKeyMaterial::generate(target_backend)?;
        self.save(&key)
    }

    pub fn rotate(&self) -> Result<DeviceKeyMaterial, DecapodError> {
        self.delete()?;
        let target_backend = if self.allow_os_keychain {
            DeviceKeyStorageBackend::OsKeychain
        } else {
            DeviceKeyStorageBackend::PrivateFile0600
        };
        let key = DeviceKeyMaterial::generate(target_backend)?;
        self.save(&key)
    }

    pub fn save(&self, key: &DeviceKeyMaterial) -> Result<DeviceKeyMaterial, DecapodError> {
        let mut record = PersistedDeviceKeyRecord {
            schema_version: DEVICE_KEY_SCHEMA_VERSION,
            origin: self.origin.clone(),
            repository: self.repository.clone(),
            jkt: key.jkt.clone(),
            pkcs8_b64url: base64url_encode(&key.pkcs8_bytes),
            created_at: key.created_at,
        };
        let json = serde_json::to_string(&record).map_err(|e| {
            DecapodError::ValidationError(format!("failed to serialize device key: {e}"))
        })?;
        zeroize_string(&mut record.pkcs8_b64url);

        if self.allow_os_keychain && keychain_store(&self.scope_key, &json).is_ok() {
            return DeviceKeyMaterial::from_pkcs8(
                key.pkcs8_bytes.clone(),
                DeviceKeyStorageBackend::OsKeychain,
                key.created_at,
            );
        }
        self.save_to_private_file(&json)?;
        DeviceKeyMaterial::from_pkcs8(
            key.pkcs8_bytes.clone(),
            DeviceKeyStorageBackend::PrivateFile0600,
            key.created_at,
        )
    }

    pub fn delete(&self) -> Result<(), DecapodError> {
        if self.allow_os_keychain {
            let _ = keychain_delete(&self.scope_key);
        }
        match fs::symlink_metadata(&self.file_path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(DecapodError::ValidationError(
                        "DEVICE_KEY_SYMLINK_REJECTED: refusing to follow symlink".into(),
                    ));
                }
                fs::remove_file(&self.file_path).map_err(DecapodError::IoError)
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(DecapodError::IoError(err)),
        }
    }

    fn decode_record(
        &self,
        record: PersistedDeviceKeyRecord,
        backend: DeviceKeyStorageBackend,
    ) -> Result<DeviceKeyMaterial, DecapodError> {
        if record.schema_version != DEVICE_KEY_SCHEMA_VERSION
            || record.origin != self.origin
            || record.repository != self.repository
        {
            return Err(DecapodError::ValidationError(
                "DEVICE_KEY_SCOPE_MISMATCH: stored device key belongs to another origin or repository"
                    .to_string(),
            ));
        }
        let pkcs8 = base64url_decode(&record.pkcs8_b64url)?;
        let mat = DeviceKeyMaterial::from_pkcs8(pkcs8, backend, record.created_at)?;
        if mat.jkt != record.jkt {
            return Err(DecapodError::ValidationError(
                "DEVICE_KEY_CORRUPT: JWK thumbprint mismatch".to_string(),
            ));
        }
        Ok(mat)
    }

    fn load_from_private_file(&self) -> Result<Option<DeviceKeyMaterial>, DecapodError> {
        let meta = match fs::symlink_metadata(&self.file_path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(DecapodError::IoError(err)),
        };
        if meta.file_type().is_symlink() {
            return Err(DecapodError::ValidationError(
                "DEVICE_KEY_SYMLINK_REJECTED: device key path must not be a symlink".into(),
            ));
        }
        #[cfg(unix)]
        {
            let mode = meta.permissions().mode() & 0o777;
            if (mode & 0o077) != 0 {
                return Err(DecapodError::ValidationError(format!(
                    "DEVICE_KEY_INSECURE_PERMISSIONS: private key store has mode {:03o}; expected 0600",
                    mode
                )));
            }
        }
        let raw = fs::read_to_string(&self.file_path).map_err(DecapodError::IoError)?;
        let record: PersistedDeviceKeyRecord = serde_json::from_str(&raw).map_err(|_| {
            DecapodError::ValidationError("DEVICE_KEY_CORRUPT: invalid key store payload".into())
        })?;
        self.decode_record(record, DeviceKeyStorageBackend::PrivateFile0600)
            .map(Some)
    }

    fn save_to_private_file(&self, json: &str) -> Result<(), DecapodError> {
        let parent = self
            .file_path
            .parent()
            .ok_or_else(|| DecapodError::PathError("invalid device key path".into()))?;
        ensure_private_dir(parent).map_err(DecapodError::IoError)?;
        if let Ok(meta) = fs::symlink_metadata(&self.file_path) {
            if meta.file_type().is_symlink() {
                return Err(DecapodError::ValidationError(
                    "DEVICE_KEY_SYMLINK_REJECTED: refusing to overwrite symlink".into(),
                ));
            }
            fs::remove_file(&self.file_path).map_err(DecapodError::IoError)?;
        }
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            options.mode(0o600);
            options.custom_flags(libc::O_NOFOLLOW);
        }
        let mut file = options
            .open(&self.file_path)
            .map_err(DecapodError::IoError)?;
        file.write_all(json.as_bytes())
            .map_err(DecapodError::IoError)?;
        file.sync_all().map_err(DecapodError::IoError)?;
        #[cfg(unix)]
        fs::set_permissions(&self.file_path, fs::Permissions::from_mode(0o600))
            .map_err(DecapodError::IoError)?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedDpopClaims {
    pub jkt: String,
    pub jti: String,
    pub htm: String,
    pub htu: String,
    pub iat: i64,
    pub ath: Option<String>,
    pub nonce: Option<String>,
    pub aud: Option<String>,
    pub decapod_req: Option<DpopRequestIntegrity>,
}

/// Bounded in-memory DPoP `jti` replay detector (`#2041`) with deterministic
/// skew-window expiry eviction.
#[derive(Debug, Clone)]
pub struct DpopReplayGuard {
    seen: std::collections::BTreeMap<String, i64>,
    max_entries: usize,
}

impl Default for DpopReplayGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl DpopReplayGuard {
    pub fn new() -> Self {
        Self::with_capacity(MAX_DPOP_REPLAY_CACHE_ENTRIES)
    }

    pub fn with_capacity(max_entries: usize) -> Self {
        Self {
            seen: std::collections::BTreeMap::new(),
            max_entries: max_entries.max(1),
        }
    }

    pub fn len(&self) -> usize {
        self.seen.len()
    }

    pub fn is_empty(&self) -> bool {
        self.seen.is_empty()
    }

    /// Reject replayed `jti` values within the active clock-skew window and
    /// record a newly accepted proof identifier.
    pub fn check_and_record(
        &mut self,
        jti: &str,
        iat: i64,
        now_secs: i64,
    ) -> Result<(), DecapodError> {
        self.seen
            .retain(|_, seen_iat| (now_secs - *seen_iat).abs() <= MAX_DPOP_CLOCK_SKEW_SECONDS);
        if self.seen.contains_key(jti) {
            return Err(DecapodError::ValidationError(
                "DPoP jti replay detected".into(),
            ));
        }
        if self.seen.len() >= self.max_entries
            && let Some(oldest_jti) = self
                .seen
                .iter()
                .min_by_key(|(k, v)| (**v, (*k).as_str()))
                .map(|(k, _)| k.clone())
        {
            self.seen.remove(&oldest_jti);
        }
        self.seen.insert(jti.to_string(), iat);
        Ok(())
    }
}

/// Expected request, session, key-thumbprint, and payload-integrity binding for
/// [`verify_dpop_request_proof`].
#[derive(Debug, Clone)]
pub struct DpopRequestExpectation<'a> {
    pub method: &'a str,
    pub url: &'a str,
    pub body: Option<&'a [u8]>,
    pub access_token: Option<&'a str>,
    pub access_token_sha256: Option<&'a str>,
    pub expected_jkt: Option<&'a str>,
    pub nonce: Option<&'a str>,
    pub audience: Option<&'a str>,
    pub scope: Option<&'a str>,
    pub require_request_integrity: bool,
    pub require_session_binding: bool,
    pub now_secs: i64,
}

impl<'a> DpopRequestExpectation<'a> {
    pub fn new(method: &'a str, url: &'a str, now_secs: i64) -> Self {
        Self {
            method,
            url,
            body: None,
            access_token: None,
            access_token_sha256: None,
            expected_jkt: None,
            nonce: None,
            audience: None,
            scope: None,
            require_request_integrity: false,
            require_session_binding: false,
            now_secs,
        }
    }

    pub fn with_body(mut self, body: &'a [u8]) -> Self {
        self.body = Some(body);
        self
    }

    pub fn with_access_token(mut self, token: &'a str) -> Self {
        self.access_token = Some(token);
        self
    }

    pub fn with_access_token_sha256(mut self, ath: &'a str) -> Self {
        self.access_token_sha256 = Some(ath);
        self
    }

    pub fn with_expected_jkt(mut self, jkt: &'a str) -> Self {
        self.expected_jkt = Some(jkt);
        self
    }

    pub fn with_nonce(mut self, nonce: &'a str) -> Self {
        self.nonce = Some(nonce);
        self
    }

    pub fn with_audience(mut self, audience: &'a str) -> Self {
        self.audience = Some(audience);
        self
    }

    pub fn with_scope(mut self, scope: &'a str) -> Self {
        self.scope = Some(scope);
        self
    }

    pub fn require_request_integrity(mut self) -> Self {
        self.require_request_integrity = true;
        self
    }

    pub fn require_session_binding(mut self) -> Self {
        self.require_session_binding = true;
        self
    }
}

/// Offline RFC 9449 EdDSA DPoP verifier used for client conformance tests and
/// bounded host-side verification checks.
pub fn verify_dpop_proof(
    jwt: &str,
    expected_method: &str,
    expected_url: &str,
    expected_access_token: Option<&str>,
    expected_nonce: Option<&str>,
    expected_aud: Option<&str>,
    now_secs: i64,
) -> Result<VerifiedDpopClaims, DecapodError> {
    let mut expectation = DpopRequestExpectation::new(expected_method, expected_url, now_secs);
    expectation.access_token = expected_access_token;
    expectation.nonce = expected_nonce;
    expectation.audience = expected_aud;
    verify_dpop_request_proof(jwt, &expectation, None)
}

/// Deterministic verifier for full-payload, session-bound Ed25519 DPoP proofs
/// (`#2041`). Verifies RFC 9449 header/signature/method/URI/skew/token/nonce/aud
/// claims, enforces `decapod_req` v1 canonical target+query and exact payload
/// SHA-256 binding plus optional immutable repository scope and `jkt` match, and
/// rejects replayed `jti` values when a [`DpopReplayGuard`] is supplied.
pub fn verify_dpop_request_proof(
    jwt: &str,
    expected: &DpopRequestExpectation<'_>,
    replay_guard: Option<&mut DpopReplayGuard>,
) -> Result<VerifiedDpopClaims, DecapodError> {
    let parts: Vec<&str> = jwt.split('.').collect();
    if parts.len() != 3 {
        return Err(DecapodError::ValidationError(
            "invalid DPoP JWT format".into(),
        ));
    }
    let header_bytes = base64url_decode(parts[0])?;
    let claims_bytes = base64url_decode(parts[1])?;
    let sig_bytes = base64url_decode(parts[2])?;

    let header: serde_json::Value = serde_json::from_slice(&header_bytes)
        .map_err(|_| DecapodError::ValidationError("invalid DPoP header JSON".into()))?;
    if header.get("typ").and_then(|v| v.as_str()) != Some("dpop+jwt") {
        return Err(DecapodError::ValidationError("invalid DPoP typ".into()));
    }
    if header.get("alg").and_then(|v| v.as_str()) != Some("EdDSA") {
        return Err(DecapodError::ValidationError("unsupported DPoP alg".into()));
    }
    let jwk_obj = header
        .get("jwk")
        .and_then(|v| v.as_object())
        .ok_or_else(|| DecapodError::ValidationError("missing DPoP jwk".into()))?;
    for forbidden in ["d", "p", "q", "dp", "dq", "qi", "oth", "k"] {
        if jwk_obj.contains_key(forbidden) {
            return Err(DecapodError::ValidationError(
                "DPoP jwk must never contain private key parameters".into(),
            ));
        }
    }
    let jwk: PublicEd25519Jwk = serde_json::from_value(serde_json::Value::Object(jwk_obj.clone()))
        .map_err(|_| DecapodError::ValidationError("invalid DPoP OKP jwk".into()))?;
    if jwk.kty != "OKP" || jwk.crv != "Ed25519" {
        return Err(DecapodError::ValidationError(
            "invalid DPoP jwk curve/type".into(),
        ));
    }
    let pub_bytes = base64url_decode(&jwk.x)?;
    if pub_bytes.len() != 32 {
        return Err(DecapodError::ValidationError(
            "invalid Ed25519 x coordinate".into(),
        ));
    }
    let signing_input = format!("{}.{}", parts[0], parts[1]);
    UnparsedPublicKey::new(&ED25519, &pub_bytes)
        .verify(signing_input.as_bytes(), &sig_bytes)
        .map_err(|_| DecapodError::ValidationError("DPoP signature verification failed".into()))?;

    let jkt = jwk.thumbprint_jkt();
    if let Some(exp_jkt) = expected.expected_jkt
        && !ct_eq_bytes(jkt.as_bytes(), exp_jkt.as_bytes())
    {
        return Err(DecapodError::ValidationError("DPoP jkt mismatch".into()));
    }

    let claims: serde_json::Value = serde_json::from_slice(&claims_bytes)
        .map_err(|_| DecapodError::ValidationError("invalid DPoP claims JSON".into()))?;
    let jti = claims
        .get("jti")
        .and_then(|v| v.as_str())
        .filter(|s| (16..=128).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_graphic()))
        .ok_or_else(|| DecapodError::ValidationError("invalid DPoP jti".into()))?
        .to_string();
    let htm = claims
        .get("htm")
        .and_then(|v| v.as_str())
        .ok_or_else(|| DecapodError::ValidationError("missing DPoP htm".into()))?
        .to_string();
    if htm != normalize_http_method(expected.method)? {
        return Err(DecapodError::ValidationError("DPoP htm mismatch".into()));
    }
    let htu = claims
        .get("htu")
        .and_then(|v| v.as_str())
        .ok_or_else(|| DecapodError::ValidationError("missing DPoP htu".into()))?
        .to_string();
    if htu != canonical_dpop_htu(expected.url)? {
        return Err(DecapodError::ValidationError("DPoP htu mismatch".into()));
    }
    let iat = claims
        .get("iat")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| DecapodError::ValidationError("missing DPoP iat".into()))?;
    if (expected.now_secs - iat).abs() > MAX_DPOP_CLOCK_SKEW_SECONDS {
        return Err(DecapodError::ValidationError(
            "DPoP iat outside skew window".into(),
        ));
    }

    let ath = claims
        .get("ath")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    if let Some(ref actual_ath) = ath {
        if expected.require_session_binding
            || expected.require_request_integrity
            || expected.access_token.is_some()
            || expected.access_token_sha256.is_some()
        {
            validate_base64url_sha256("ath", actual_ath)?;
        } else if actual_ath.is_empty()
            || actual_ath.len() > 256
            || !actual_ath.bytes().all(|b| b.is_ascii_graphic())
        {
            return Err(DecapodError::ValidationError("invalid DPoP ath".into()));
        }
    }
    if expected.require_session_binding && ath.is_none() {
        return Err(DecapodError::ValidationError(
            "DPoP session ath binding required".into(),
        ));
    }
    if let Some(token) = expected.access_token {
        let expected_ath = dpop_access_token_hash(token)?;
        match ath.as_deref() {
            Some(actual) if ct_eq_bytes(actual.as_bytes(), expected_ath.as_bytes()) => {}
            _ => return Err(DecapodError::ValidationError("DPoP ath mismatch".into())),
        }
    }
    if let Some(expected_ath) = expected.access_token_sha256 {
        validate_base64url_sha256("expected_ath", expected_ath)?;
        match ath.as_deref() {
            Some(actual) if ct_eq_bytes(actual.as_bytes(), expected_ath.as_bytes()) => {}
            _ => return Err(DecapodError::ValidationError("DPoP ath mismatch".into())),
        }
    }

    let nonce = claims
        .get("nonce")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    if let Some(exp_nonce) = expected.nonce
        && nonce.as_deref() != Some(exp_nonce)
    {
        return Err(DecapodError::ValidationError("DPoP nonce mismatch".into()));
    }

    let aud = claims
        .get("aud")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    if let Some(exp_aud) = expected.audience
        && aud.as_deref() != Some(exp_aud)
    {
        return Err(DecapodError::ValidationError("DPoP aud mismatch".into()));
    }

    let decapod_req = match claims.get("decapod_req") {
        Some(raw) => {
            let parsed: DpopRequestIntegrity =
                serde_json::from_value(raw.clone()).map_err(|_| {
                    DecapodError::ValidationError("invalid DPoP decapod_req claim".into())
                })?;
            parsed.validate()?;
            Some(parsed)
        }
        None => None,
    };

    if (expected.require_request_integrity || expected.body.is_some() || expected.scope.is_some())
        && decapod_req.is_none()
    {
        return Err(DecapodError::ValidationError(
            "DPoP decapod_req request integrity binding required".into(),
        ));
    }

    if let Some(ref integrity) = decapod_req {
        let expected_target = dpop_target_sha256(expected.url)?;
        if !ct_eq_bytes(
            integrity.target_sha256.as_bytes(),
            expected_target.as_bytes(),
        ) {
            return Err(DecapodError::ValidationError(
                "DPoP decapod_req target_sha256 mismatch".into(),
            ));
        }
        if let Some(body) = expected.body {
            let expected_body = dpop_body_sha256(body);
            if !ct_eq_bytes(integrity.body_sha256.as_bytes(), expected_body.as_bytes()) {
                return Err(DecapodError::ValidationError(
                    "DPoP decapod_req body_sha256 mismatch".into(),
                ));
            }
        }
        if let Some(exp_scope) = expected.scope
            && integrity.scope.as_deref() != Some(exp_scope)
        {
            return Err(DecapodError::ValidationError(
                "DPoP decapod_req scope mismatch".into(),
            ));
        }
    }

    // Record `jti` only after cryptographic and claim verification succeeds so
    // unauthenticated forged tokens cannot pollute the replay cache.
    if let Some(guard) = replay_guard {
        guard.check_and_record(&jti, iat, expected.now_secs)?;
    }

    Ok(VerifiedDpopClaims {
        jkt,
        jti,
        htm,
        htu,
        iat,
        ath,
        nonce,
        aud,
        decapod_req,
    })
}

pub fn dpop_access_token_hash(access_token: &str) -> Result<String, DecapodError> {
    if access_token.trim().is_empty() {
        return Err(DecapodError::ValidationError(
            "cannot compute DPoP ath from empty token".into(),
        ));
    }
    let digest = Sha256::digest(access_token.as_bytes());
    Ok(base64url_encode(&digest))
}

/// Compute the version-1 `decapod_req.target_sha256` digest: base64url-unpadded
/// SHA-256 of `<canonical_htu>` (or `<canonical_htu>?<exact_serialized_query>`
/// when a non-empty query is present), matching `dactyl-db 0.29.0` byte-for-byte.
pub fn dpop_target_sha256(url: &str) -> Result<String, DecapodError> {
    let canonical_htu = canonical_dpop_htu(url)?;
    let trimmed = url.trim();
    let without_fragment = trimmed.split('#').next().unwrap_or(trimmed);
    let query = without_fragment
        .split_once('?')
        .map(|(_, q)| q)
        .filter(|q| !q.is_empty());
    let mut hasher = Sha256::new();
    hasher.update(canonical_htu.as_bytes());
    if let Some(q) = query {
        hasher.update(b"?");
        hasher.update(q.as_bytes());
    }
    Ok(base64url_encode(&hasher.finalize()))
}

/// Compute the version-1 `decapod_req.body_sha256` digest: base64url-unpadded
/// SHA-256 of the exact serialized outbound body bytes (including empty bodies).
pub fn dpop_body_sha256(body: &[u8]) -> String {
    base64url_encode(&Sha256::digest(body))
}

/// Verify that `value` is a strictly formatted 43-character base64url-unpadded
/// SHA-256 digest decoding to 32 bytes.
pub fn validate_base64url_sha256(label: &str, value: &str) -> Result<(), DecapodError> {
    if value.len() != 43
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(DecapodError::ValidationError(format!(
            "invalid base64url SHA-256 digest for {label}"
        )));
    }
    let decoded = base64url_decode(value)?;
    if decoded.len() != 32 {
        return Err(DecapodError::ValidationError(format!(
            "invalid decoded SHA-256 byte length for {label}"
        )));
    }
    Ok(())
}

/// Validate an immutable repository/project scope bound into `decapod_req.scope`.
pub fn validate_dpop_scope(scope: &str) -> Result<String, DecapodError> {
    let trimmed = scope.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_DPOP_SCOPE_LEN
        || !trimmed.bytes().all(|b| b.is_ascii_graphic())
        || trimmed.contains('?')
        || trimmed.contains('#')
    {
        return Err(DecapodError::ValidationError(
            "DPOP_INVALID_SCOPE: scope must be 1..=256 printable ASCII chars without query/fragment"
                .into(),
        ));
    }
    Ok(trimmed.to_string())
}

fn ct_eq_bytes(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn normalize_authority(scheme_lower: &str, authority: &str) -> Result<String, DecapodError> {
    if authority.is_empty() || authority.contains('@') {
        return Err(DecapodError::ValidationError(
            "DPoP URL authority must be valid and omit userinfo".into(),
        ));
    }
    let lower = authority.to_ascii_lowercase();
    let stripped = if let Some(rest) = lower.strip_prefix('[') {
        // IPv6 literal: [host] or [host]:port
        let Some((host, after)) = rest.split_once(']') else {
            return Err(DecapodError::ValidationError(
                "DPoP URL has malformed IPv6 authority".into(),
            ));
        };
        if after.is_empty() {
            format!("[{host}]")
        } else if let Some(port) = after.strip_prefix(':') {
            if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
                return Err(DecapodError::ValidationError(
                    "DPoP URL authority has invalid port".into(),
                ));
            }
            if (scheme_lower == "https" && port == "443")
                || (scheme_lower == "http" && port == "80")
            {
                format!("[{host}]")
            } else {
                format!("[{host}]:{port}")
            }
        } else {
            return Err(DecapodError::ValidationError(
                "DPoP URL has invalid characters after IPv6 authority".into(),
            ));
        }
    } else if let Some((host, port)) = lower.rsplit_once(':') {
        if host.is_empty() || port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
            return Err(DecapodError::ValidationError(
                "DPoP URL authority has invalid host/port".into(),
            ));
        }
        if (scheme_lower == "https" && port == "443") || (scheme_lower == "http" && port == "80") {
            host.to_string()
        } else {
            format!("{host}:{port}")
        }
    } else {
        lower
    };
    Ok(stripped)
}

/// Extract canonical `scheme://authority` (lowercase, default ports `:443`/`:80`
/// normalized away, rejecting userinfo/whitespace/control chars).
pub fn canonical_origin(url: &str) -> Result<String, DecapodError> {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(DecapodError::ValidationError(
            "DPoP URL must not contain whitespace or control characters".into(),
        ));
    }
    let without_fragment = trimmed.split('#').next().unwrap_or(trimmed);
    let without_query = without_fragment
        .split('?')
        .next()
        .unwrap_or(without_fragment);
    let Some((scheme, rest)) = without_query.split_once("://") else {
        return Err(DecapodError::ValidationError(
            "DPoP URL must include an HTTP(S) scheme".into(),
        ));
    };
    let scheme_lower = scheme.to_ascii_lowercase();
    if scheme_lower != "https" && scheme_lower != "http" {
        return Err(DecapodError::ValidationError(
            "DPoP URL scheme must be http or https".into(),
        ));
    }
    let authority = match rest.find('/') {
        Some(idx) => &rest[..idx],
        None => rest,
    };
    let normalized_authority = normalize_authority(&scheme_lower, authority)?;
    Ok(format!("{scheme_lower}://{normalized_authority}"))
}

/// Whether `origin` is strictly the first-party signed Decapod Cloud API origin
/// (`https://api.decapodlabs.ai`, normalizing default `:443`, rejecting any
/// path/query/fragment/userinfo smuggling).
pub fn is_first_party_cloud_origin(origin: &str) -> bool {
    let trimmed = origin.trim().trim_end_matches('/');
    if trimmed.contains('?') || trimmed.contains('#') {
        return false;
    }
    let Some((_, rest)) = trimmed.split_once("://") else {
        return false;
    };
    if rest.contains('/') {
        return false;
    }
    canonical_origin(trimmed).is_ok_and(|c| c == FIRST_PARTY_CLOUD_ORIGIN)
}

/// Check whether `url` targets the exact canonical scheme+authority of `bound_origin`.
pub fn url_matches_bound_origin(url: &str, bound_origin: &str) -> Result<bool, DecapodError> {
    Ok(canonical_origin(url)? == canonical_origin(bound_origin)?)
}

pub fn canonical_dpop_htu(url: &str) -> Result<String, DecapodError> {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(DecapodError::ValidationError(
            "DPoP URL must not contain whitespace or control characters".into(),
        ));
    }
    let without_fragment = trimmed.split('#').next().unwrap_or(trimmed);
    let without_query = without_fragment
        .split('?')
        .next()
        .unwrap_or(without_fragment);
    let Some((scheme, rest)) = without_query.split_once("://") else {
        return Err(DecapodError::ValidationError(
            "DPoP URL must include an HTTP(S) scheme".into(),
        ));
    };
    let scheme_lower = scheme.to_ascii_lowercase();
    if scheme_lower != "https" && scheme_lower != "http" {
        return Err(DecapodError::ValidationError(
            "DPoP URL scheme must be http or https".into(),
        ));
    }
    let (authority, path_suffix) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    let normalized_authority = normalize_authority(&scheme_lower, authority)?;
    Ok(format!(
        "{scheme_lower}://{normalized_authority}{}",
        if path_suffix.is_empty() {
            "/"
        } else {
            path_suffix
        }
    ))
}

fn normalize_http_method(method: &str) -> Result<String, DecapodError> {
    let trimmed = method.trim().to_ascii_uppercase();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err(DecapodError::ValidationError(
            "DPoP HTTP method must be ASCII letters".into(),
        ));
    }
    Ok(trimmed)
}

fn random_jti() -> Result<String, DecapodError> {
    let mut bytes = [0u8; 24];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| DecapodError::ValidationError("failed generating random DPoP jti".into()))?;
    Ok(base64url_encode(&bytes))
}

fn scope_hash(origin: &str, repository: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(origin.trim_end_matches('/').as_bytes());
    hasher.update([0u8]);
    hasher.update(repository.trim().as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(32);
    for byte in &digest[..16] {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn device_keys_root_dir(project_root: &Path) -> Result<PathBuf, DecapodError> {
    let dir = if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        PathBuf::from(xdg).join("decapod").join("device-keys")
    } else if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
        PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("decapod")
            .join("device-keys")
    } else {
        return Err(DecapodError::Config(
            "Unable to locate XDG_DATA_HOME or HOME for device key custody".into(),
        ));
    };
    let canonical_project = project_root
        .canonicalize()
        .unwrap_or_else(|_| project_root.to_path_buf());
    if dir.starts_with(&canonical_project) {
        return Err(DecapodError::ValidationError(
            "DEVICE_KEY_PATH_FORBIDDEN: device key store must reside outside repository".into(),
        ));
    }
    Ok(dir)
}

pub(crate) fn os_keychain_platform_supported() -> bool {
    cfg!(any(
        target_os = "macos",
        target_os = "linux",
        target_os = "windows"
    ))
}

pub(crate) fn keystore_policy_label() -> &'static str {
    match std::env::var("DECAPOD_CLOUD_KEYSTORE").as_deref() {
        Ok("file") => "file",
        Ok("keychain") => "keychain",
        _ => "auto",
    }
}

pub(crate) fn os_keychain_available() -> bool {
    #[cfg(test)]
    if let Some(driver_avail) = test_keystore_available_override() {
        return driver_avail;
    }
    #[cfg(target_os = "macos")]
    {
        true
    }
    #[cfg(target_os = "linux")]
    {
        linux_secret_service_available()
    }
    #[cfg(target_os = "windows")]
    {
        windows_credential_manager_available()
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        false
    }
}

#[cfg(any(target_os = "linux", target_os = "windows", test))]
pub(crate) fn command_on_path(cmd: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(cmd);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn linux_secret_service_available_from(
    dbus_session: Option<&str>,
    secret_tool_path: Option<&Path>,
) -> bool {
    dbus_session.is_some_and(|v| !v.trim().is_empty()) && secret_tool_path.is_some()
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn secret_tool_lookup_args(scope_key: &str) -> Vec<String> {
    vec![
        "lookup".to_string(),
        "service".to_string(),
        KEYSTORE_SERVICE.to_string(),
        "account".to_string(),
        scope_key.to_string(),
    ]
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn secret_tool_store_args(scope_key: &str) -> Vec<String> {
    vec![
        "store".to_string(),
        "--label".to_string(),
        format!("Darkmatter Device Key ({scope_key})"),
        "service".to_string(),
        KEYSTORE_SERVICE.to_string(),
        "account".to_string(),
        scope_key.to_string(),
    ]
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn secret_tool_clear_args(scope_key: &str) -> Vec<String> {
    vec![
        "clear".to_string(),
        "service".to_string(),
        KEYSTORE_SERVICE.to_string(),
        "account".to_string(),
        scope_key.to_string(),
    ]
}

#[cfg(target_os = "linux")]
fn linux_secret_service_available() -> bool {
    let dbus = std::env::var("DBUS_SESSION_BUS_ADDRESS").ok();
    let secret_tool = command_on_path("secret-tool");
    linux_secret_service_available_from(dbus.as_deref(), secret_tool.as_deref())
}

#[cfg(any(target_os = "windows", test))]
pub(crate) fn windows_credential_target(scope_key: &str) -> String {
    format!("{KEYSTORE_SERVICE}/{scope_key}")
}

#[cfg(any(target_os = "windows", test))]
pub(crate) fn windows_credential_manager_available_from(
    powershell_path: Option<&Path>,
    _session_name: Option<&str>,
) -> bool {
    powershell_path.is_some()
}

#[cfg(target_os = "windows")]
fn windows_credential_manager_available() -> bool {
    let ps = command_on_path("powershell.exe").or_else(|| command_on_path("powershell"));
    let session = std::env::var("SESSIONNAME").ok();
    windows_credential_manager_available_from(ps.as_deref(), session.as_deref())
}

#[cfg(test)]
pub(crate) trait TestKeystoreDriver {
    fn available(&self) -> bool;
    fn load(&self, scope_key: &str) -> Result<Option<String>, DecapodError>;
    fn store(&self, scope_key: &str, payload: &str) -> Result<(), DecapodError>;
    fn delete(&self, scope_key: &str) -> Result<(), DecapodError>;
}

#[cfg(test)]
thread_local! {
    static TEST_KEYSTORE_DRIVER: std::cell::RefCell<Option<std::sync::Arc<dyn TestKeystoreDriver>>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) struct TestKeystoreDriverGuard {
    previous: Option<std::sync::Arc<dyn TestKeystoreDriver>>,
}

#[cfg(test)]
impl Drop for TestKeystoreDriverGuard {
    fn drop(&mut self) {
        TEST_KEYSTORE_DRIVER.with(|cell| {
            *cell.borrow_mut() = self.previous.take();
        });
    }
}

#[cfg(test)]
pub(crate) fn install_test_keystore_driver(
    driver: std::sync::Arc<dyn TestKeystoreDriver>,
) -> TestKeystoreDriverGuard {
    let previous = TEST_KEYSTORE_DRIVER.with(|cell| cell.borrow_mut().replace(driver));
    TestKeystoreDriverGuard { previous }
}

#[cfg(test)]
fn test_keystore_available_override() -> Option<bool> {
    TEST_KEYSTORE_DRIVER.with(|cell| cell.borrow().as_ref().map(|driver| driver.available()))
}

#[cfg(test)]
fn test_keystore_driver() -> Option<std::sync::Arc<dyn TestKeystoreDriver>> {
    TEST_KEYSTORE_DRIVER.with(|cell| cell.borrow().clone())
}

/// Non-secret local device custody inventory record (never exposes private key material).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct DeviceKeyInventory {
    pub origin: String,
    pub repository: String,
    pub jkt: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_key_id: Option<String>,
    pub backend: String,
    pub created_at: i64,
    pub active: bool,
    pub scope: String,
    pub keystore_policy: String,
    pub os_keychain_available: bool,
}

#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
struct DeviceKeyRegistrationMeta {
    version: u16,
    jkt: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    device_key_id: Option<String>,
    updated_at: i64,
}

impl DeviceKeyStore {
    fn registration_meta_path(&self) -> PathBuf {
        self.file_path().with_extension("meta.json")
    }

    pub fn record_device_key_id(&self, jkt: &str, device_key_id: &str) -> Result<(), DecapodError> {
        let trimmed = device_key_id.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        let path = self.registration_meta_path();
        if let Some(parent) = path.parent() {
            crate::core::fs_permissions::ensure_private_dir(parent)
                .map_err(DecapodError::IoError)?;
        }
        let meta = DeviceKeyRegistrationMeta {
            version: 1,
            jkt: jkt.to_string(),
            device_key_id: Some(trimmed.to_string()),
            updated_at: current_unix_seconds(),
        };
        let bytes = serde_json::to_vec_pretty(&meta).map_err(|e| {
            DecapodError::ValidationError(format!("failed serializing device key metadata: {e}"))
        })?;
        crate::core::fs_permissions::write_private(&path, bytes).map_err(DecapodError::IoError)
    }

    pub fn registered_device_key_id(&self, expected_jkt: &str) -> Option<String> {
        let path = self.registration_meta_path();
        let bytes = std::fs::read(path).ok()?;
        let meta: DeviceKeyRegistrationMeta = serde_json::from_slice(&bytes).ok()?;
        if meta.jkt == expected_jkt {
            meta.device_key_id.filter(|v| !v.trim().is_empty())
        } else {
            None
        }
    }

    pub fn clear_registered_device_key_id(&self) {
        let _ = std::fs::remove_file(self.registration_meta_path());
    }

    pub fn inspect(
        &self,
        origin: &str,
        repository: &str,
    ) -> Result<Option<DeviceKeyInventory>, DecapodError> {
        let Some(key) = self.load()? else {
            return Ok(None);
        };
        let device_key_id = self.registered_device_key_id(&key.jkt);
        Ok(Some(DeviceKeyInventory {
            origin: origin.to_string(),
            repository: repository.to_string(),
            jkt: key.jkt.clone(),
            device_key_id,
            backend: key.backend.as_str().to_string(),
            created_at: key.created_at,
            active: true,
            scope: "repository".to_string(),
            keystore_policy: keystore_policy_label().to_string(),
            os_keychain_available: os_keychain_available(),
        }))
    }
}

fn should_use_os_keychain(base_dir: &Path) -> bool {
    match std::env::var("DECAPOD_CLOUD_KEYSTORE").as_deref() {
        Ok("file") => return false,
        Ok("keychain") => return os_keychain_platform_supported(),
        _ => {}
    }
    #[cfg(test)]
    if let Some(driver_avail) = test_keystore_available_override() {
        let _ = base_dir;
        return driver_avail;
    }
    if cfg!(test) || std::env::var_os("XDG_DATA_HOME").is_some() {
        let _ = base_dir;
        return false;
    }
    os_keychain_available()
}

fn keychain_load(scope_key: &str) -> Result<Option<String>, DecapodError> {
    #[cfg(test)]
    if let Some(driver) = test_keystore_driver() {
        return driver.load(scope_key);
    }
    platform_keychain_load(scope_key)
}

fn keychain_store(scope_key: &str, payload: &str) -> Result<(), DecapodError> {
    #[cfg(test)]
    if let Some(driver) = test_keystore_driver() {
        return driver.store(scope_key, payload);
    }
    platform_keychain_store(scope_key, payload)
}

fn keychain_delete(scope_key: &str) -> Result<(), DecapodError> {
    #[cfg(test)]
    if let Some(driver) = test_keystore_driver() {
        return driver.delete(scope_key);
    }
    platform_keychain_delete(scope_key)
}

#[cfg(target_os = "macos")]
fn platform_keychain_load(scope_key: &str) -> Result<Option<String>, DecapodError> {
    let output = std::process::Command::new("security")
        .args([
            "find-generic-password",
            "-s",
            KEYSTORE_SERVICE,
            "-a",
            scope_key,
            "-w",
        ])
        .output()
        .map_err(DecapodError::IoError)?;
    if output.status.success() {
        let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if value.is_empty() {
            return Ok(None);
        }
        return Ok(Some(value));
    }
    Ok(None)
}

#[cfg(target_os = "linux")]
fn platform_keychain_load(scope_key: &str) -> Result<Option<String>, DecapodError> {
    if !linux_secret_service_available() {
        return Ok(None);
    }
    let args = secret_tool_lookup_args(scope_key);
    let output = match std::process::Command::new("secret-tool")
        .args(args)
        .output()
    {
        Ok(out) => out,
        Err(_) => return Ok(None),
    };
    if !output.status.success() {
        return Ok(None);
    }
    let value = String::from_utf8(output.stdout)
        .map_err(|_| DecapodError::ValidationError("non-UTF8 secret service payload".into()))?;
    let trimmed = value.trim();
    if trimmed.is_empty() {
        Ok(None)
    } else {
        Ok(Some(trimmed.to_string()))
    }
}

#[cfg(target_os = "windows")]
fn platform_keychain_load(scope_key: &str) -> Result<Option<String>, DecapodError> {
    use std::io::Write;
    use std::process::Stdio;
    if !windows_credential_manager_available() {
        return Ok(None);
    }
    let target = windows_credential_target(scope_key);
    let script = r#"
$ErrorActionPreference = 'Stop'
$target = [Console]::In.ReadLine()
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
using System.Text;
public class DecapodCred {
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public struct CREDENTIAL {
        public int Flags;
        public int Type;
        public string TargetName;
        public string Comment;
        public System.Runtime.InteropServices.ComTypes.FILETIME LastWritten;
        public int CredentialBlobSize;
        public IntPtr CredentialBlob;
        public int Persist;
        public int AttributeCount;
        public IntPtr Attributes;
        public string TargetAlias;
        public string UserName;
    }
    [DllImport("advapi32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern bool CredRead(string target, int type, int reservedFlag, out IntPtr credentialPtr);
    [DllImport("advapi32.dll", SetLastError = true)]
    public static extern void CredFree(IntPtr buffer);
    public static string Read(string target) {
        IntPtr ptr;
        if (!CredRead(target, 1, 0, out ptr)) return null;
        try {
            CREDENTIAL cred = Marshal.PtrToStructure<CREDENTIAL>(ptr);
            if (cred.CredentialBlob == IntPtr.Zero || cred.CredentialBlobSize <= 0) return null;
            byte[] bytes = new byte[cred.CredentialBlobSize];
            Marshal.Copy(cred.CredentialBlob, bytes, 0, cred.CredentialBlobSize);
            return Encoding.UTF8.GetString(bytes);
        } finally {
            CredFree(ptr);
        }
    }
}
"@
$val = [DecapodCred]::Read($target)
if ($null -ne $val) { [Console]::Out.Write($val) }
"#;
    let ps = command_on_path("powershell.exe").unwrap_or_else(|| PathBuf::from("powershell.exe"));
    let mut child = match std::process::Command::new(ps)
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(_) => return Ok(None),
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = writeln!(stdin, "{target}");
    }
    let Ok(output) = child.wait_with_output() else {
        return Ok(None);
    };
    if !output.status.success() {
        return Ok(None);
    }
    let value = String::from_utf8(output.stdout)
        .map_err(|_| DecapodError::ValidationError("non-UTF8 credential payload".into()))?;
    let trimmed = value.trim();
    if trimmed.is_empty() {
        Ok(None)
    } else {
        Ok(Some(trimmed.to_string()))
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn platform_keychain_load(_scope_key: &str) -> Result<Option<String>, DecapodError> {
    Ok(None)
}

#[cfg(target_os = "macos")]
fn platform_keychain_store(scope_key: &str, payload: &str) -> Result<(), DecapodError> {
    let status = std::process::Command::new("security")
        .args([
            "add-generic-password",
            "-U",
            "-s",
            KEYSTORE_SERVICE,
            "-a",
            scope_key,
            "-w",
            payload,
        ])
        .status()
        .map_err(DecapodError::IoError)?;
    if status.success() {
        Ok(())
    } else {
        Err(DecapodError::ValidationError(
            "OS keychain write failed; falling back to mode-0600 private store".into(),
        ))
    }
}

#[cfg(target_os = "linux")]
fn platform_keychain_store(scope_key: &str, payload: &str) -> Result<(), DecapodError> {
    use std::io::Write;
    use std::process::Stdio;
    if !linux_secret_service_available() {
        return Err(DecapodError::ValidationError(
            "FreeDesktop Secret Service is unavailable; falling back to mode-0600 private store"
                .into(),
        ));
    }
    let args = secret_tool_store_args(scope_key);
    let mut child = std::process::Command::new("secret-tool")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(DecapodError::IoError)?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(payload.as_bytes())
            .map_err(DecapodError::IoError)?;
    }
    let output = child.wait_with_output().map_err(DecapodError::IoError)?;
    if output.status.success() {
        Ok(())
    } else {
        Err(DecapodError::ValidationError(
            "FreeDesktop Secret Service write failed; falling back to mode-0600 private store"
                .into(),
        ))
    }
}

#[cfg(target_os = "windows")]
fn platform_keychain_store(scope_key: &str, payload: &str) -> Result<(), DecapodError> {
    use std::io::Write;
    use std::process::Stdio;
    if !windows_credential_manager_available() {
        return Err(DecapodError::ValidationError(
            "Windows Credential Manager is unavailable; falling back to mode-0600 private store"
                .into(),
        ));
    }
    let target = windows_credential_target(scope_key);
    let script = r#"
$ErrorActionPreference = 'Stop'
$target = [Console]::In.ReadLine()
$secret = [Console]::In.ReadToEnd()
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
using System.Text;
public class DecapodCredWrite {
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public struct CREDENTIAL {
        public int Flags;
        public int Type;
        public string TargetName;
        public string Comment;
        public System.Runtime.InteropServices.ComTypes.FILETIME LastWritten;
        public int CredentialBlobSize;
        public IntPtr CredentialBlob;
        public int Persist;
        public int AttributeCount;
        public IntPtr Attributes;
        public string TargetAlias;
        public string UserName;
    }
    [DllImport("advapi32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern bool CredWrite(ref CREDENTIAL userCredential, int flags);
    public static bool Write(string target, string user, string secret) {
        byte[] bytes = Encoding.UTF8.GetBytes(secret);
        IntPtr blob = Marshal.AllocCoTaskMem(bytes.Length);
        try {
            Marshal.Copy(bytes, 0, blob, bytes.Length);
            CREDENTIAL cred = new CREDENTIAL();
            cred.Type = 1;
            cred.TargetName = target;
            cred.UserName = user;
            cred.CredentialBlobSize = bytes.Length;
            cred.CredentialBlob = blob;
            cred.Persist = 2;
            return CredWrite(ref cred, 0);
        } finally {
            Marshal.FreeCoTaskMem(blob);
        }
    }
}
"@
if (-not [DecapodCredWrite]::Write($target, $target, $secret)) { exit 1 }
"#;
    let ps = command_on_path("powershell.exe").unwrap_or_else(|| PathBuf::from("powershell.exe"));
    let mut child = std::process::Command::new(ps)
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(DecapodError::IoError)?;
    if let Some(mut stdin) = child.stdin.take() {
        writeln!(stdin, "{target}").map_err(DecapodError::IoError)?;
        stdin
            .write_all(payload.as_bytes())
            .map_err(DecapodError::IoError)?;
    }
    let output = child.wait_with_output().map_err(DecapodError::IoError)?;
    if output.status.success() {
        Ok(())
    } else {
        Err(DecapodError::ValidationError(
            "Windows Credential Manager write failed; falling back to mode-0600 private store"
                .into(),
        ))
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn platform_keychain_store(_scope_key: &str, _payload: &str) -> Result<(), DecapodError> {
    Err(DecapodError::ValidationError(
        "OS keychain unsupported on this platform".into(),
    ))
}

#[cfg(target_os = "macos")]
fn platform_keychain_delete(scope_key: &str) -> Result<(), DecapodError> {
    let _ = std::process::Command::new("security")
        .args([
            "delete-generic-password",
            "-s",
            KEYSTORE_SERVICE,
            "-a",
            scope_key,
        ])
        .status();
    Ok(())
}

#[cfg(target_os = "linux")]
fn platform_keychain_delete(scope_key: &str) -> Result<(), DecapodError> {
    if linux_secret_service_available() {
        let args = secret_tool_clear_args(scope_key);
        let _ = std::process::Command::new("secret-tool")
            .args(args)
            .status();
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn platform_keychain_delete(scope_key: &str) -> Result<(), DecapodError> {
    use std::io::Write;
    use std::process::Stdio;
    if !windows_credential_manager_available() {
        return Ok(());
    }
    let target = windows_credential_target(scope_key);
    let script = r#"
$target = [Console]::In.ReadLine()
Add-Type -TypeDefinition @"
using System.Runtime.InteropServices;
public class DecapodCredDel {
    [DllImport("advapi32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern bool CredDelete(string target, int type, int flags);
}
"@
[void][DecapodCredDel]::CredDelete($target, 1, 0)
"#;
    let ps = command_on_path("powershell.exe").unwrap_or_else(|| PathBuf::from("powershell.exe"));
    if let Ok(mut child) = std::process::Command::new(ps)
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = writeln!(stdin, "{target}");
        }
        let _ = child.wait();
    }
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn platform_keychain_delete(_scope_key: &str) -> Result<(), DecapodError> {
    Ok(())
}

fn current_unix_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn canonicalize_with_nonexistent_tail(path: &Path) -> PathBuf {
    let mut existing = path.to_path_buf();
    let mut tail = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name().map(|s| s.to_os_string()) else {
            return path.to_path_buf();
        };
        tail.push(name);
        let Some(parent) = existing.parent() else {
            return path.to_path_buf();
        };
        existing = parent.to_path_buf();
    }
    let mut out = existing.canonicalize().unwrap_or(existing);
    for comp in tail.into_iter().rev() {
        out.push(comp);
    }
    out
}

pub(crate) fn zeroize_bytes(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

fn zeroize_string(s: &mut String) {
    unsafe { zeroize_bytes(s.as_bytes_mut()) };
    s.clear();
}

const B64URL_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

pub fn base64url_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = if chunk.len() > 1 {
            chunk[1] as usize
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            chunk[2] as usize
        } else {
            0
        };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64URL_TABLE[(triple >> 18) & 0x3f] as char);
        out.push(B64URL_TABLE[(triple >> 12) & 0x3f] as char);
        if chunk.len() > 1 {
            out.push(B64URL_TABLE[(triple >> 6) & 0x3f] as char);
        }
        if chunk.len() > 2 {
            out.push(B64URL_TABLE[triple & 0x3f] as char);
        }
    }
    out
}

pub fn base64url_decode(input: &str) -> Result<Vec<u8>, DecapodError> {
    let bytes = input.as_bytes();
    if bytes.is_empty() || bytes.len() % 4 == 1 {
        return Err(DecapodError::ValidationError(
            "invalid base64url length".into(),
        ));
    }
    let mut out = Vec::with_capacity((bytes.len() * 3) / 4);
    for chunk in bytes.chunks(4) {
        let vals: Vec<u8> = chunk
            .iter()
            .map(|&b| match b {
                b'A'..=b'Z' => Ok(b - b'A'),
                b'a'..=b'z' => Ok(b - b'a' + 26),
                b'0'..=b'9' => Ok(b - b'0' + 52),
                b'-' => Ok(62),
                b'_' => Ok(63),
                _ => Err(DecapodError::ValidationError(
                    "invalid base64url character".into(),
                )),
            })
            .collect::<Result<Vec<_>, _>>()?;
        out.push((vals[0] << 2) | (vals[1] >> 4));
        if vals.len() >= 3 {
            out.push((vals[1] << 4) | (vals[2] >> 2));
        }
        if vals.len() == 4 {
            out.push((vals[2] << 6) | vals[3]);
        }
    }
    Ok(out)
}

/// Synchronous `dactyl_db::RequestProofSigner` backed by a locally custodied
/// Ed25519 device key (`#1778`, `#2041`, `dactyl-db 0.29.0`). Binds finalized
/// Dactyl `decapod_req` target/query/body digests, optional immutable
/// repository scope, exact origin constraint, active session `ath` binding, and
/// bounded server `DPoP-Nonce` updates observed on responses/challenges.
pub struct DeviceDpopSigner {
    key: std::sync::Arc<DeviceKeyMaterial>,
    audience: Option<String>,
    bound_origin: Option<String>,
    bound_repository: Option<String>,
    expected_ath: Option<String>,
    require_request_integrity: bool,
    require_session_binding: bool,
    observed_nonce: std::sync::Mutex<Option<String>>,
}

struct DpopSignFailure {
    code: &'static str,
    message: String,
}

impl DeviceDpopSigner {
    pub fn new(key: DeviceKeyMaterial) -> Self {
        Self::from_arc(std::sync::Arc::new(key))
    }

    pub fn with_audience(key: DeviceKeyMaterial, audience: impl Into<String>) -> Self {
        Self::from_arc_with_audience(std::sync::Arc::new(key), audience)
    }

    pub fn from_arc(key: std::sync::Arc<DeviceKeyMaterial>) -> Self {
        Self {
            key,
            audience: None,
            bound_origin: None,
            bound_repository: None,
            expected_ath: None,
            require_request_integrity: false,
            require_session_binding: false,
            observed_nonce: std::sync::Mutex::new(None),
        }
    }

    pub fn from_arc_with_audience(
        key: std::sync::Arc<DeviceKeyMaterial>,
        audience: impl Into<String>,
    ) -> Self {
        let audience = audience.into();
        let audience = (!audience.trim().is_empty()).then_some(audience);
        Self {
            key,
            audience,
            bound_origin: None,
            bound_repository: None,
            expected_ath: None,
            require_request_integrity: false,
            require_session_binding: false,
            observed_nonce: std::sync::Mutex::new(None),
        }
    }

    /// Constrain this signer so it refuses to sign requests for any origin other
    /// than `origin` (`#2041` least-authority signer boundary).
    pub fn with_bound_origin(mut self, origin: impl Into<String>) -> Result<Self, DecapodError> {
        let normalized = canonical_origin(&origin.into())?;
        self.bound_origin = Some(normalized);
        Ok(self)
    }

    /// Bind an immutable repository/project scope into `decapod_req.scope` (`#2041`).
    pub fn with_repository_scope(
        mut self,
        repository: impl Into<String>,
    ) -> Result<Self, DecapodError> {
        self.bound_repository = Some(validate_dpop_scope(&repository.into())?);
        Ok(self)
    }

    /// Pin this signer to the SHA-256 `ath` digest of a single active session
    /// access token without retaining raw token bytes (`#2041`).
    pub fn with_expected_access_token(mut self, access_token: &str) -> Result<Self, DecapodError> {
        self.expected_ath = Some(dpop_access_token_hash(access_token)?);
        self.require_session_binding = true;
        Ok(self)
    }

    /// Pin this signer to an expected precomputed base64url SHA-256 `ath` digest.
    pub fn with_expected_ath(mut self, ath: impl Into<String>) -> Result<Self, DecapodError> {
        let value = ath.into();
        validate_base64url_sha256("expected_ath", &value)?;
        self.expected_ath = Some(value);
        self.require_session_binding = true;
        Ok(self)
    }

    /// Require finalized Dactyl [`dactyl_db::RequestProofIntegrity`] (`decapod_req`)
    /// on every signing request; fails closed when absent (`#2041`).
    pub fn with_strict_request_integrity(mut self, required: bool) -> Self {
        self.require_request_integrity = required;
        self
    }

    /// Require an `ath` access-token hash on every signing request; fails closed
    /// when absent (`#2041`).
    pub fn with_strict_session_binding(mut self, required: bool) -> Self {
        self.require_session_binding = required;
        self
    }

    pub fn jkt(&self) -> &str {
        &self.key.jkt
    }

    fn sign_dpop_jwt_typed(
        &self,
        input: &memoria_core::data_handler::RequestProofInput<'_>,
    ) -> Result<String, DpopSignFailure> {
        if let Some(bound_origin) = self.bound_origin.as_deref() {
            match url_matches_bound_origin(input.canonical_url(), bound_origin) {
                Ok(true) => {}
                Ok(false) => {
                    return Err(DpopSignFailure {
                        code: "dpop_origin_mismatch",
                        message: "DPoP signer refused request targeting an unbound Cloud origin"
                            .to_string(),
                    });
                }
                Err(err) => {
                    return Err(DpopSignFailure {
                        code: "invalid_dpop_proof",
                        message: err.to_string(),
                    });
                }
            }
        }

        let input_ath = input
            .access_token_sha256()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if self.require_session_binding && input_ath.is_none() {
            return Err(DpopSignFailure {
                code: "dpop_session_binding_required",
                message: "DPoP signer requires an active session access-token hash (ath)"
                    .to_string(),
            });
        }
        if let Some(expected_ath) = self.expected_ath.as_deref() {
            match input_ath {
                Some(actual) if ct_eq_bytes(actual.as_bytes(), expected_ath.as_bytes()) => {}
                _ => {
                    return Err(DpopSignFailure {
                        code: "dpop_ath_mismatch",
                        message: "DPoP signer refused request for a mismatched session token (ath)"
                            .to_string(),
                    });
                }
            }
        }

        let request_integrity = match input.request_integrity() {
            Some(dactyl_integrity) => {
                let mut integrity =
                    DpopRequestIntegrity::from_dactyl(dactyl_integrity).map_err(|err| {
                        DpopSignFailure {
                            code: "invalid_request_integrity",
                            message: err.to_string(),
                        }
                    })?;
                if let Some(scope) = self.bound_repository.as_deref() {
                    integrity = integrity.with_scope(scope).map_err(|err| DpopSignFailure {
                        code: "dpop_scope_mismatch",
                        message: err.to_string(),
                    })?;
                }
                Some(integrity)
            }
            None => {
                if self.require_request_integrity {
                    return Err(DpopSignFailure {
                        code: "dpop_request_integrity_required",
                        message: "DPoP signer requires finalized request target/body digests (decapod_req)"
                            .to_string(),
                    });
                }
                None
            }
        };

        let cached_nonce = self
            .observed_nonce
            .lock()
            .ok()
            .and_then(|guard| guard.clone());
        let nonce = input.nonce().or(cached_nonce.as_deref());
        self.key
            .sign_dpop_proof_with_integrity(&DpopSigningRequest {
                method: input.method(),
                url: input.canonical_url(),
                ath: input_ath,
                nonce,
                audience: self.audience.as_deref(),
                request_integrity: request_integrity.as_ref(),
                now_secs: None,
            })
            .map_err(|err| DpopSignFailure {
                code: "invalid_dpop_proof",
                message: err.to_string(),
            })
    }

    pub fn sign_dpop_jwt(
        &self,
        input: &memoria_core::data_handler::RequestProofInput<'_>,
    ) -> Result<String, DecapodError> {
        self.sign_dpop_jwt_typed(input)
            .map_err(|err| DecapodError::ValidationError(format!("{}: {}", err.code, err.message)))
    }
}

impl memoria_core::data_handler::RequestProofSigner for DeviceDpopSigner {
    fn sign_request(
        &self,
        input: &memoria_core::data_handler::RequestProofInput<'_>,
    ) -> Result<memoria_core::data_handler::RequestProof, memoria_core::data_handler::DactylError>
    {
        let jwt = self.sign_dpop_jwt_typed(input).map_err(|err| {
            memoria_core::data_handler::DactylError::Adapter {
                kind: memoria_core::data_handler::AdapterErrorKind::Authentication,
                code: Some(err.code.to_string()),
                message: err.message,
            }
        })?;
        memoria_core::data_handler::RequestProof::dpop(jwt)
    }

    fn observe_nonce(&self, _canonical_url: &str, nonce: &str) {
        let trimmed = nonce.trim();
        if !trimmed.is_empty()
            && trimmed.len() <= 256
            && trimmed.bytes().all(|b| b.is_ascii_graphic())
            && let Ok(mut guard) = self.observed_nonce.lock()
        {
            *guard = Some(trimmed.to_string());
        }
    }
}

/// Container-workspace `dactyl_db::RequestProofSigner` (`#1066`, `#2041`):
/// forwards finalized signing inputs (including `decapod_req` target/body
/// digests and session `ath`) over the bounded host-mounted Unix domain socket
/// so private keys never enter the container filesystem or environment.
pub struct ContainerBrokerDpopSigner {
    socket_path: PathBuf,
    repository: String,
    agent_id: String,
    bound_origin: Option<String>,
    expected_ath: Option<String>,
    require_request_integrity: bool,
    require_session_binding: bool,
    observed_nonce: std::sync::Mutex<Option<String>>,
}

impl ContainerBrokerDpopSigner {
    pub fn new(socket_path: PathBuf, repository: String, agent_id: String) -> Self {
        Self {
            socket_path,
            repository,
            agent_id,
            bound_origin: None,
            expected_ath: None,
            require_request_integrity: false,
            require_session_binding: false,
            observed_nonce: std::sync::Mutex::new(None),
        }
    }

    pub fn with_bound_origin(mut self, origin: impl Into<String>) -> Result<Self, DecapodError> {
        self.bound_origin = Some(canonical_origin(&origin.into())?);
        Ok(self)
    }

    pub fn with_expected_access_token(mut self, access_token: &str) -> Result<Self, DecapodError> {
        self.expected_ath = Some(dpop_access_token_hash(access_token)?);
        self.require_session_binding = true;
        Ok(self)
    }

    pub fn with_strict_request_integrity(mut self, required: bool) -> Self {
        self.require_request_integrity = required;
        self
    }

    pub fn with_strict_session_binding(mut self, required: bool) -> Self {
        self.require_session_binding = required;
        self
    }
}

impl memoria_core::data_handler::RequestProofSigner for ContainerBrokerDpopSigner {
    fn sign_request(
        &self,
        input: &memoria_core::data_handler::RequestProofInput<'_>,
    ) -> Result<memoria_core::data_handler::RequestProof, memoria_core::data_handler::DactylError>
    {
        if let Some(bound_origin) = self.bound_origin.as_deref() {
            let matched =
                url_matches_bound_origin(input.canonical_url(), bound_origin).map_err(|err| {
                    memoria_core::data_handler::DactylError::Adapter {
                        kind: memoria_core::data_handler::AdapterErrorKind::Authentication,
                        code: Some("invalid_dpop_proof".to_string()),
                        message: err.to_string(),
                    }
                })?;
            if !matched {
                return Err(memoria_core::data_handler::DactylError::Adapter {
                    kind: memoria_core::data_handler::AdapterErrorKind::Authorization,
                    code: Some("dpop_origin_mismatch".to_string()),
                    message: "container signer client refused request targeting an unbound origin"
                        .to_string(),
                });
            }
        }

        let input_ath = input
            .access_token_sha256()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if self.require_session_binding && input_ath.is_none() {
            return Err(memoria_core::data_handler::DactylError::Adapter {
                kind: memoria_core::data_handler::AdapterErrorKind::Authentication,
                code: Some("dpop_session_binding_required".to_string()),
                message: "container signer requires an active session access-token hash (ath)"
                    .to_string(),
            });
        }
        if let Some(expected_ath) = self.expected_ath.as_deref() {
            match input_ath {
                Some(actual) if ct_eq_bytes(actual.as_bytes(), expected_ath.as_bytes()) => {}
                _ => {
                    return Err(memoria_core::data_handler::DactylError::Adapter {
                        kind: memoria_core::data_handler::AdapterErrorKind::Authentication,
                        code: Some("dpop_ath_mismatch".to_string()),
                        message: "container signer refused request for a mismatched session token"
                            .to_string(),
                    });
                }
            }
        }

        let request_integrity = match input.request_integrity() {
            Some(dactyl_integrity) => {
                let integrity = DpopRequestIntegrity::from_dactyl(dactyl_integrity)
                    .and_then(|i| i.with_scope(&self.repository))
                    .map_err(|err| memoria_core::data_handler::DactylError::Adapter {
                        kind: memoria_core::data_handler::AdapterErrorKind::Authentication,
                        code: Some("invalid_request_integrity".to_string()),
                        message: err.to_string(),
                    })?;
                Some(integrity)
            }
            None => {
                if self.require_request_integrity {
                    return Err(memoria_core::data_handler::DactylError::Adapter {
                        kind: memoria_core::data_handler::AdapterErrorKind::Authentication,
                        code: Some("dpop_request_integrity_required".to_string()),
                        message:
                            "container signer requires finalized request target/body digests (decapod_req)"
                                .to_string(),
                    });
                }
                None
            }
        };

        let cached_nonce = self
            .observed_nonce
            .lock()
            .ok()
            .and_then(|guard| guard.clone());
        let nonce = input.nonce().map(str::to_string).or(cached_nonce);
        let req = crate::core::container_signer::ContainerSignRequest {
            capability: crate::core::container_signer::SignerCapabilityKind::PropodusCloud,
            repository: self.repository.clone(),
            agent_id: self.agent_id.clone(),
            method: input.method().to_string(),
            url: input.canonical_url().to_string(),
            nonce,
            aud: None,
            access_token_sha256: input_ath.map(str::to_string),
            request_integrity,
        };
        let resp =
            crate::core::container_signer::request_signature_via_socket(&self.socket_path, &req)
                .map_err(|err| memoria_core::data_handler::DactylError::Adapter {
                    kind: memoria_core::data_handler::AdapterErrorKind::Authentication,
                    code: Some("container_signer_unavailable".to_string()),
                    message: err.to_string(),
                })?;
        if !resp.ok {
            return Err(memoria_core::data_handler::DactylError::Adapter {
                kind: memoria_core::data_handler::AdapterErrorKind::Authorization,
                code: Some(
                    resp.code
                        .unwrap_or_else(|| "container_signer_denied".to_string()),
                ),
                message: resp
                    .message
                    .unwrap_or_else(|| "host container signer denied request".to_string()),
            });
        }
        let proof =
            resp.dpop_proof
                .ok_or_else(|| memoria_core::data_handler::DactylError::Adapter {
                    kind: memoria_core::data_handler::AdapterErrorKind::Authentication,
                    code: Some("invalid_dpop_proof".to_string()),
                    message: "host container signer returned no DPoP proof".to_string(),
                })?;
        memoria_core::data_handler::RequestProof::dpop(proof)
    }

    fn observe_nonce(&self, _canonical_url: &str, nonce: &str) {
        let trimmed = nonce.trim();
        if !trimmed.is_empty()
            && trimmed.len() <= 256
            && trimmed.bytes().all(|b| b.is_ascii_graphic())
            && let Ok(mut guard) = self.observed_nonce.lock()
        {
            *guard = Some(trimmed.to_string());
        }
    }
}

pub fn is_dpop_access_token(token: &str) -> bool {
    token.trim().starts_with("dpc_at_")
}

pub fn is_dpop_refresh_token(token: &str) -> bool {
    token.trim().starts_with("dpc_rt_")
}

pub fn cloud_auth_scheme_override() -> Option<&'static str> {
    match std::env::var("DECAPOD_CLOUD_AUTH_SCHEME")
        .ok()
        .as_deref()
        .map(str::trim)
    {
        Some(v) if v.eq_ignore_ascii_case("dpop") => Some("dpop"),
        Some(v) if v.eq_ignore_ascii_case("bearer") => Some("bearer"),
        _ => None,
    }
}

/// Whether effective endpoint/token policy requires a full-payload, session-bound
/// DPoP request proof with zero downgrade (`#2041`).
pub fn requires_strict_request_proof(origin: &str, bearer: &str) -> bool {
    is_first_party_cloud_origin(origin)
        || cloud_auth_scheme_override() == Some("dpop")
        || is_dpop_access_token(bearer)
}

/// Build a least-authority [`DeviceDpopSigner`] scoped to exact Cloud `origin`,
/// immutable `canonical_repo`, and active `bearer` access-token hash (`#2041`).
pub fn scoped_device_dpop_signer(
    key: std::sync::Arc<DeviceKeyMaterial>,
    origin: &str,
    canonical_repo: &str,
    bearer: &str,
    audience: Option<&str>,
) -> Result<DeviceDpopSigner, DecapodError> {
    let signer = match audience {
        Some(aud) if !aud.trim().is_empty() => DeviceDpopSigner::from_arc_with_audience(key, aud),
        _ => DeviceDpopSigner::from_arc(key),
    };
    signer
        .with_bound_origin(origin)?
        .with_repository_scope(canonical_repo)?
        .with_expected_access_token(bearer)?
        .with_strict_request_integrity(true)
        .with_strict_session_binding(true)
        .pipe_ok()
}

trait PipeOk: Sized {
    fn pipe_ok<E>(self) -> Result<Self, E> {
        Ok(self)
    }
}

impl PipeOk for DeviceDpopSigner {}

/// Fail-closed resolver for the active `RequestProofSigner` at the Decapod→Dactyl
/// request boundary (`#2041`).
///
/// Refuses bearer-only downgrade when `strict_policy` is true, when targeting
/// [`FIRST_PARTY_CLOUD_ORIGIN`], or when the active credential is a DPoP token
/// (`dpc_at_...`), and returns a typed actionable `DecapodError::CloudAuth`
/// diagnostic if no device key / container signer is available before Dactyl
/// transmits any bytes.
pub fn resolve_request_proof_signer_for_bearer(
    origin: &str,
    canonical_repo: &str,
    project_root: &Path,
    bearer: &str,
    strict_policy: bool,
) -> Result<Option<std::sync::Arc<dyn memoria_core::data_handler::RequestProofSigner>>, DecapodError>
{
    let enforce_strict = strict_policy || requires_strict_request_proof(origin, bearer);
    if (strict_policy || is_first_party_cloud_origin(origin) || is_dpop_access_token(bearer))
        && cloud_auth_scheme_override() == Some("bearer")
    {
        return Err(DecapodError::CloudAuth(
            CloudAuthDiagnostic::new(
                CloudAuthStatus::Unauthorized,
                "Cannot downgrade a signed Cloud API origin or DPoP device session to Bearer-only authentication.",
                "Unset `DECAPOD_CLOUD_AUTH_SCHEME=bearer` and ensure an enrolled device signing key is present (`decapod cloud login`).",
            )
            .with_error_code(CloudAuthErrorCode::DeviceProofRequired),
        ));
    }
    if let Ok(socket) = std::env::var("DECAPOD_CONTAINER_SIGNER_SOCKET") {
        let trimmed = socket.trim();
        if !trimmed.is_empty() {
            let repo = std::env::var("DECAPOD_CONTAINER_SIGNER_REPO")
                .ok()
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| canonical_repo.to_string());
            let agent_id = std::env::var("DECAPOD_AGENT_ID")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "container".to_string());
            let signer = ContainerBrokerDpopSigner::new(PathBuf::from(trimmed), repo, agent_id)
                .with_bound_origin(origin)?
                .with_expected_access_token(bearer)?
                .with_strict_request_integrity(true)
                .with_strict_session_binding(true);
            return Ok(Some(std::sync::Arc::new(signer)));
        }
    }
    if !enforce_strict {
        return Ok(None);
    }
    let store = DeviceKeyStore::for_project(origin, canonical_repo, project_root)?;
    let Some(key) = store.load()? else {
        return Err(DecapodError::CloudAuth(
            CloudAuthDiagnostic::new(
                CloudAuthStatus::KeyLost,
                "Signed Cloud API requests require an enrolled local device signing key; refusing unsigned fallback.",
                "Run `decapod cloud revoke --local-only`, then `decapod cloud login --restart`.",
            )
            .with_error_code(CloudAuthErrorCode::DeviceProofRequired),
        ));
    };
    let signer = scoped_device_dpop_signer(
        std::sync::Arc::new(key),
        origin,
        canonical_repo,
        bearer,
        None,
    )?;
    Ok(Some(std::sync::Arc::new(signer)))
}

/// Resolve the active `RequestProofSigner` for a cloud connector using the
/// resolved bearer/DPoP access token alongside environment/key availability.
pub fn request_proof_signer_for_bearer(
    origin: &str,
    canonical_repo: &str,
    project_root: &Path,
    bearer: &str,
) -> Option<std::sync::Arc<dyn memoria_core::data_handler::RequestProofSigner>> {
    resolve_request_proof_signer_for_bearer(origin, canonical_repo, project_root, bearer, false)
        .ok()
        .flatten()
}

/// Resolve the active `RequestProofSigner` for a cloud connector if running
/// inside a container signer broker workspace (`DECAPOD_CONTAINER_SIGNER_SOCKET`),
/// targeting [`FIRST_PARTY_CLOUD_ORIGIN`], or when DPoP auth scheme is explicitly
/// active with an enrolled device key.
pub fn active_request_proof_signer(
    origin: &str,
    canonical_repo: &str,
    project_root: &Path,
) -> Option<std::sync::Arc<dyn memoria_core::data_handler::RequestProofSigner>> {
    if let Ok(socket) = std::env::var("DECAPOD_CONTAINER_SIGNER_SOCKET") {
        let trimmed = socket.trim();
        if !trimmed.is_empty() {
            let repo = std::env::var("DECAPOD_CONTAINER_SIGNER_REPO")
                .ok()
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| canonical_repo.to_string());
            let agent_id = std::env::var("DECAPOD_AGENT_ID")
                .ok()
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| "container-agent".to_string());
            let signer = ContainerBrokerDpopSigner::new(PathBuf::from(trimmed), repo, agent_id)
                .with_bound_origin(origin)
                .ok()?
                .with_strict_request_integrity(true);
            return Some(std::sync::Arc::new(signer));
        }
    }
    let force_dpop = is_first_party_cloud_origin(origin)
        || std::env::var("DECAPOD_CLOUD_AUTH_SCHEME")
            .ok()
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("dpop"));
    if !force_dpop {
        return None;
    }
    let store = DeviceKeyStore::for_project(origin, canonical_repo, project_root).ok()?;
    let key = store.load().ok().flatten()?;
    let signer = DeviceDpopSigner::new(key)
        .with_bound_origin(origin)
        .ok()?
        .with_repository_scope(canonical_repo)
        .ok()?
        .with_strict_request_integrity(true);
    Some(std::sync::Arc::new(signer))
}

#[cfg(test)]
#[path = "../../../tests/unit/core/cloud_dpop_tests.rs"]
mod tests;
