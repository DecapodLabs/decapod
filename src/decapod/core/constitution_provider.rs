//! Versioned Constitution Content Provider interface (`DecapodLabs/decapod#2767`).
//!
//! Decouples the full optional Constitution doctrine corpus from the slim local
//! Decapod kernel binary. Projects with zero plugins run completely offline
//! using `core/KERNEL_ORIENTATION` + embedded `docs/agent/*.md`.
//!
//! When an optional Constitution content provider is installed, it MUST be a
//! precompiled, Ed25519-signed executable speaking scrubbed stdio JSON-RPC 2.0
//! (`decapod.plugin.rpc.v1`). Returned guidance is validated strictly as data
//! (`grants_readiness: false`, zero authority elevation, zero ambient tool
//! access, strict schema/scope/reference/size bounds). Loose JSON/Markdown
//! documents cannot register as providers.

use crate::core::assets;
use crate::core::atomic::write_atomic;
use crate::core::crypto_agility::{decode_hex, encode_hex_lower};
use crate::core::error::DecapodError;
use crate::core::extension_sdk::{
    ExtensionCarrier, ExtensionExecutionMode, ExtensionManifest, MAX_PLUGIN_RPC_PAYLOAD_BYTES,
    PLUGIN_RPC_SCHEMA, PluginRpcRequest, PluginRpcResponse, verify_extension_manifest,
};
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const CONSTITUTION_PROVIDER_SCHEMA: &str = "decapod.constitution.provider.v1";
pub const CONSTITUTION_PROVIDER_REGISTRY_SCHEMA: &str = "decapod.constitution.provider-registry.v1";
pub const CONSTITUTION_PROVIDER_REGISTRY_REL_PATH: &str =
    ".decapod/managed/providers/constitution_registry.json";

pub const CONSTITUTION_RPC_METHOD_METADATA: &str = "constitution.metadata";
pub const CONSTITUTION_RPC_METHOD_LIST: &str = "constitution.list";
pub const CONSTITUTION_RPC_METHOD_GET: &str = "constitution.get";
pub const CONSTITUTION_RPC_METHOD_SEARCH: &str = "constitution.search";
pub const CONSTITUTION_RPC_METHOD_LINKS: &str = "constitution.links";

pub const MAX_PROVIDER_NODES: usize = 2048;
pub const MAX_PROVIDER_NODE_BYTES: usize = 256 * 1024;
pub const MAX_PROVIDER_SEARCH_RESULTS: usize = 32;
pub const MAX_PROVIDER_RPC_TIMEOUT_MS: u64 = 5_000;

/// Per-project Constitution provider pin stored under `[constitution]` in `.decapod/config.toml`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct ConstitutionProviderConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_content_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub store_id: Option<String>,
    #[serde(default)]
    pub required: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub declared_scopes: Vec<String>,
}

impl ConstitutionProviderConfig {
    pub fn is_default(&self) -> bool {
        self.provider_id.is_none()
            && self.pinned_version.is_none()
            && self.pinned_revision.is_none()
            && self.pinned_content_digest.is_none()
            && self.store_id.is_none()
            && !self.required
            && self.declared_scopes.is_empty()
    }

    pub fn has_pin(&self) -> bool {
        self.provider_id.is_some()
            || self.pinned_version.is_some()
            || self.pinned_revision.is_some()
            || self.pinned_content_digest.is_some()
            || self.store_id.is_some()
    }

    pub fn validate(&self) -> Result<(), String> {
        if let Some(ref id) = self.provider_id
            && (id.trim().is_empty() || id.contains("..") || id.contains('/'))
        {
            return Err(
                "[constitution].provider_id must be a valid non-empty provider identifier"
                    .to_string(),
            );
        }
        if let Some(ref rev) = self.pinned_revision {
            let trimmed = rev.trim();
            if !matches!(trimmed.len(), 40 | 64)
                || !trimmed
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            {
                return Err(
                    "[constitution].pinned_revision must be a lowercase 40- or 64-hex Git commit OID"
                        .to_string(),
                );
            }
        }
        if let Some(ref sid) = self.store_id
            && (sid.trim().is_empty() || sid.contains("..") || sid.contains('/'))
        {
            return Err(
                "[constitution].store_id must be a valid non-empty store identifier".to_string(),
            );
        }
        if let Some(ref digest) = self.pinned_content_digest {
            let hex = digest.strip_prefix("sha256:").unwrap_or(digest);
            if hex.len() != 64
                || !hex
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            {
                return Err(
                    "[constitution].pinned_content_digest must be a lowercase sha256:<64-hex> digest"
                        .to_string(),
                );
            }
        }
        if self.required && self.provider_id.is_none() {
            return Err(
                "[constitution].required = true requires [constitution].provider_id to be explicitly pinned"
                    .to_string(),
            );
        }
        Ok(())
    }
}

/// Source classification for a resolved Constitution or orientation document.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConstitutionContentSource {
    KernelMinimumOrientation,
    EmbeddedAgentDocs,
    BundledLegacyCorpus,
    AdmittedProvider,
    MemoriaConstitutionStore,
}

/// Explicit provenance record attached to every resolved Constitution node.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConstitutionProvenance {
    pub source: ConstitutionContentSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
    pub release_version: String,
    pub content_digest: String,
    pub node_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canonical_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub store_id: Option<String>,
    /// Unconditional invariant: returned guidance is declarative data only.
    pub data_only: bool,
    /// Unconditional invariant: guidance never grants validation/publication readiness.
    pub grants_readiness: bool,
}

/// Metadata returned by `constitution.metadata` RPC on an admitted provider.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProviderMetadataResponse {
    pub schema: String,
    pub provider_id: String,
    pub release_version: String,
    pub content_digest: String,
    pub declared_scopes: Vec<String>,
    pub node_count: usize,
    pub data_only: bool,
    pub grants_readiness: bool,
}

/// Admitted compiled Constitution provider record persisted in the local registry.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdmittedConstitutionProvider {
    pub provider_id: String,
    pub release_version: String,
    pub content_digest: String,
    pub binary_path: String,
    pub binary_sha256: String,
    pub manifest: ExtensionManifest,
    pub declared_scopes: Vec<String>,
    pub schema_version: String,
    pub node_ids: Vec<String>,
    pub installed_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_release: Option<Box<AdmittedConstitutionProvider>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RevokedReleaseRecord {
    pub provider_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_sha256: Option<String>,
    pub reason: String,
    pub revoked_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConstitutionProviderRegistry {
    pub schema: String,
    pub cache_epoch: u64,
    #[serde(default)]
    pub providers: BTreeMap<String, AdmittedConstitutionProvider>,
    #[serde(default)]
    pub revocations: Vec<RevokedReleaseRecord>,
}

impl Default for ConstitutionProviderRegistry {
    fn default() -> Self {
        Self {
            schema: CONSTITUTION_PROVIDER_REGISTRY_SCHEMA.to_string(),
            cache_epoch: 0,
            providers: BTreeMap::new(),
            revocations: Vec::new(),
        }
    }
}

/// Status of the active Constitution content provider relative to `.decapod/config.toml`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConstitutionProviderState {
    KernelOnly,
    ActivePinned,
    ActiveUnpinned,
    BlockedMissingPin,
    BlockedRevoked,
    BlockedVersionMismatch,
    BlockedDigestMismatch,
    BlockedBinaryIntegrity,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConstitutionProviderStatus {
    pub state: ConstitutionProviderState,
    pub kernel_orientation_id: String,
    pub kernel_orientation_version: String,
    pub kernel_orientation_sha256: String,
    pub bundled_constitution_included: bool,
    pub required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canonical_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub store_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub store_path: Option<String>,
    pub cache_epoch: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocker_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedConstitutionDoc {
    pub id: String,
    pub raw_json: String,
    pub value: serde_json::Value,
    pub provenance: ConstitutionProvenance,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProviderSearchHit {
    pub id: String,
    pub title: String,
    pub category: String,
    pub excerpt: String,
    pub node_sha256: String,
}

fn registry_path(repo_root: &Path) -> PathBuf {
    repo_root.join(CONSTITUTION_PROVIDER_REGISTRY_REL_PATH)
}

pub fn load_registry(repo_root: &Path) -> Result<ConstitutionProviderRegistry, DecapodError> {
    let path = registry_path(repo_root);
    if !path.exists() {
        return Ok(ConstitutionProviderRegistry::default());
    }
    let raw = fs::read_to_string(&path).map_err(DecapodError::IoError)?;
    let reg: ConstitutionProviderRegistry = serde_json::from_str(&raw).map_err(|e| {
        DecapodError::ValidationError(format!(
            "CONSTITUTION_PROVIDER_REGISTRY_CORRUPT: failed to parse {}: {e}",
            path.display()
        ))
    })?;
    if reg.schema != CONSTITUTION_PROVIDER_REGISTRY_SCHEMA {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_PROVIDER_REGISTRY_SCHEMA_INVALID: expected `{CONSTITUTION_PROVIDER_REGISTRY_SCHEMA}`, got `{}`",
            reg.schema
        )));
    }
    Ok(reg)
}

pub fn save_registry(
    repo_root: &Path,
    registry: &ConstitutionProviderRegistry,
) -> Result<(), DecapodError> {
    let path = registry_path(repo_root);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(DecapodError::IoError)?;
    }
    let bytes = serde_json::to_vec_pretty(registry).map_err(|e| {
        DecapodError::ValidationError(format!("CONSTITUTION_PROVIDER_REGISTRY_ENCODE: {e}"))
    })?;
    write_atomic(&path, &bytes).map_err(DecapodError::IoError)
}

fn normalize_digest(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.starts_with("sha256:") {
        trimmed
    } else {
        format!("sha256:{trimmed}")
    }
}

fn is_loose_document_path(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "json"
            | "md"
            | "markdown"
            | "txt"
            | "yaml"
            | "yml"
            | "toml"
            | "xml"
            | "csv"
            | "sh"
            | "py"
            | "js"
            | "rb"
    )
}

fn verify_compiled_binary_file(binary_path: &Path) -> Result<Vec<u8>, DecapodError> {
    if is_loose_document_path(binary_path) {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_PROVIDER_LOOSE_FILE_REJECTED: `{}` is a loose document or script, not a compiled provider executable. Acquire a signed compiled plugin binary instead.",
            binary_path.display()
        )));
    }
    let meta = fs::symlink_metadata(binary_path).map_err(|e| {
        DecapodError::ValidationError(format!(
            "CONSTITUTION_PROVIDER_BINARY_MISSING: cannot stat `{}`: {e}",
            binary_path.display()
        ))
    })?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_PROVIDER_BINARY_INVALID_TYPE: `{}` must be a regular executable file (symlinks rejected)",
            binary_path.display()
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return Err(DecapodError::ValidationError(format!(
                "CONSTITUTION_PROVIDER_NOT_EXECUTABLE: `{}` does not have executable permissions",
                binary_path.display()
            )));
        }
    }
    let bytes = fs::read(binary_path).map_err(DecapodError::IoError)?;
    // Reject loose JSON/Markdown/shebang scripts disguised without extensions.
    let trimmed = bytes
        .iter()
        .copied()
        .skip_while(|b| b.is_ascii_whitespace())
        .take(2)
        .collect::<Vec<_>>();
    if trimmed.starts_with(b"{")
        || trimmed.starts_with(b"[")
        || trimmed.starts_with(b"#!")
        || trimmed.starts_with(b"# ")
    {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_PROVIDER_LOOSE_FILE_REJECTED: `{}` appears to be a text document or script rather than a compiled binary executable",
            binary_path.display()
        )));
    }
    Ok(bytes)
}

fn is_revoked<'a>(
    registry: &'a ConstitutionProviderRegistry,
    provider_id: &str,
    version: &str,
    content_digest: &str,
    artifact_sha256: &str,
) -> Option<&'a RevokedReleaseRecord> {
    let norm_digest = normalize_digest(content_digest);
    registry.revocations.iter().find(|r| {
        if r.provider_id != provider_id {
            return false;
        }
        let version_match = r.version.as_deref().is_some_and(|v| v == version);
        let digest_match = r
            .content_digest
            .as_deref()
            .is_some_and(|d| normalize_digest(d) == norm_digest);
        let artifact_match = r
            .artifact_sha256
            .as_deref()
            .is_some_and(|a| a.eq_ignore_ascii_case(artifact_sha256));
        let wildcard_provider =
            r.version.is_none() && r.content_digest.is_none() && r.artifact_sha256.is_none();
        version_match || digest_match || artifact_match || wildcard_provider
    })
}

/// Strictly validate a single node returned by a Constitution content provider.
/// Enforces data-only contract, schema fields, category/ID agreement, declared
/// scope membership, and byte size bounds.
pub fn validate_provider_node(
    expected_id: &str,
    node: &serde_json::Value,
    declared_scopes: &[String],
) -> Result<String, DecapodError> {
    let encoded = serde_json::to_vec(node).map_err(|e| {
        DecapodError::ValidationError(format!("CONSTITUTION_PROVIDER_NODE_SERIALIZE: {e}"))
    })?;
    if encoded.len() > MAX_PROVIDER_NODE_BYTES {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_PROVIDER_SIZE_LIMIT_EXCEEDED: node `{expected_id}` is {} bytes (max {MAX_PROVIDER_NODE_BYTES})",
            encoded.len()
        )));
    }
    let Some(obj) = node.as_object() else {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_PROVIDER_SCHEMA_INVALID: node `{expected_id}` must be a JSON object"
        )));
    };
    // Returned guidance is strictly data — reject any attempt to assert enforcement,
    // readiness, or ambient authority.
    for forbidden in [
        "enforcement",
        "claims",
        "grants_readiness",
        "authority_elevation",
        "ambient_tools",
    ] {
        if obj.contains_key(forbidden) {
            return Err(DecapodError::ValidationError(format!(
                "CONSTITUTION_PROVIDER_AUTHORITY_ELEVATION_DENIED: node `{expected_id}` contains forbidden field `{forbidden}`"
            )));
        }
    }
    if let Some(secs) = obj.get("sections").and_then(|v| v.as_object())
        && (secs.contains_key("enforcement") || secs.contains_key("claims"))
    {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_PROVIDER_AUTHORITY_ELEVATION_DENIED: node `{expected_id}` sections cannot assert `enforcement` or `claims`"
        )));
    }
    let node_id = obj
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or(expected_id);
    if node_id != expected_id {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_PROVIDER_ID_MISMATCH: expected `{expected_id}`, provider returned `{node_id}`"
        )));
    }
    let Some((ns, _rest)) = node_id.split_once('/') else {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_PROVIDER_INVALID_NODE_ID: `{node_id}` must be `<category>/<NAME>`"
        )));
    };
    let category = obj.get("category").and_then(|v| v.as_str()).unwrap_or("");
    if category != ns {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_PROVIDER_CATEGORY_MISMATCH: node `{node_id}` has category `{category}` != `{ns}`"
        )));
    }
    if !declared_scopes.is_empty() && !declared_scopes.iter().any(|s| s == category) {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_PROVIDER_SCOPE_VIOLATION: node `{node_id}` category `{category}` is outside declared scopes {declared_scopes:?}"
        )));
    }
    let title = obj.get("title").and_then(|v| v.as_str()).unwrap_or("");
    if title.trim().is_empty() {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_PROVIDER_SCHEMA_INVALID: node `{node_id}` missing non-empty `title`"
        )));
    }
    Ok(encode_hex_lower(&Sha256::digest(&encoded)))
}

/// Invoke an admitted compiled Constitution content provider via scrubbed stdio
/// JSON-RPC 2.0 (`decapod.plugin.rpc.v1`) with strict timeout, output cap, and
/// pre-exec binary SHA-256 verification.
pub fn invoke_stdio_constitution_provider(
    binary_path: &Path,
    expected_binary_sha256: &str,
    method: &str,
    params: serde_json::Value,
    timeout_ms: u64,
) -> Result<serde_json::Value, DecapodError> {
    let bytes = verify_compiled_binary_file(binary_path)?;
    let actual_sha = encode_hex_lower(&Sha256::digest(&bytes));
    if !actual_sha.eq_ignore_ascii_case(expected_binary_sha256) {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_PROVIDER_BINARY_TAMPERED: expected sha256:{expected_binary_sha256}, observed sha256:{actual_sha}"
        )));
    }

    let request = PluginRpcRequest {
        jsonrpc: "2.0".to_string(),
        protocol_schema: PLUGIN_RPC_SCHEMA.to_string(),
        id: format!("req-{}", crate::core::ulid::new_ulid()),
        method: method.to_string(),
        params,
    };
    request.validate().map_err(DecapodError::ValidationError)?;
    let req_bytes = serde_json::to_vec(&request)
        .map_err(|e| DecapodError::ValidationError(format!("PLUGIN_RPC_ENCODE: {e}")))?;

    let mut child = Command::new(binary_path)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            DecapodError::ValidationError(format!(
                "CONSTITUTION_PROVIDER_SPAWN_FAILED: failed to launch `{}`: {e}",
                binary_path.display()
            ))
        })?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(&req_bytes).map_err(DecapodError::IoError)?;
        stdin.write_all(b"\n").map_err(DecapodError::IoError)?;
    }

    let deadline =
        Instant::now() + Duration::from_millis(timeout_ms.clamp(100, MAX_PROVIDER_RPC_TIMEOUT_MS));
    loop {
        match child.try_wait().map_err(DecapodError::IoError)? {
            Some(status) => {
                let mut stdout_buf = Vec::new();
                if let Some(stdout) = child.stdout.take() {
                    stdout
                        .take((MAX_PLUGIN_RPC_PAYLOAD_BYTES + 1) as u64)
                        .read_to_end(&mut stdout_buf)
                        .map_err(DecapodError::IoError)?;
                }
                if stdout_buf.len() > MAX_PLUGIN_RPC_PAYLOAD_BYTES {
                    return Err(DecapodError::ValidationError(
                        "CONSTITUTION_PROVIDER_OUTPUT_TOO_LARGE: response exceeded bounded RPC limit"
                            .to_string(),
                    ));
                }
                if !status.success() {
                    let mut stderr_buf = Vec::new();
                    if let Some(stderr) = child.stderr.take() {
                        let _ = stderr.take(4096).read_to_end(&mut stderr_buf);
                    }
                    return Err(DecapodError::ValidationError(format!(
                        "CONSTITUTION_PROVIDER_EXIT_ERROR: provider exited with {status}: {}",
                        String::from_utf8_lossy(&stderr_buf).trim()
                    )));
                }
                let resp: PluginRpcResponse = serde_json::from_slice(&stdout_buf).map_err(|e| {
                    DecapodError::ValidationError(format!(
                        "CONSTITUTION_PROVIDER_MALFORMED_RESPONSE: {e}"
                    ))
                })?;
                if resp.jsonrpc != "2.0" || resp.protocol_schema != PLUGIN_RPC_SCHEMA {
                    return Err(DecapodError::ValidationError(
                        "CONSTITUTION_PROVIDER_PROTOCOL_MISMATCH".to_string(),
                    ));
                }
                if resp.id != request.id {
                    return Err(DecapodError::ValidationError(
                        "CONSTITUTION_PROVIDER_ID_MISMATCH: response correlation id mismatch"
                            .to_string(),
                    ));
                }
                if resp.grants_readiness {
                    return Err(DecapodError::ValidationError(
                        "CONSTITUTION_PROVIDER_READINESS_VIOLATION: provider attempted grants_readiness=true"
                            .to_string(),
                    ));
                }
                if let Some(err) = resp.error {
                    return Err(DecapodError::ValidationError(format!(
                        "CONSTITUTION_PROVIDER_RPC_ERROR: {err}"
                    )));
                }
                return resp.result.ok_or_else(|| {
                    DecapodError::ValidationError("CONSTITUTION_PROVIDER_EMPTY_RESULT".to_string())
                });
            }
            None => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(DecapodError::ValidationError(format!(
                        "CONSTITUTION_PROVIDER_TIMEOUT: provider exceeded {}ms wall-clock bound",
                        timeout_ms
                    )));
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

/// Verify signature, manifest conformance, compiled binary integrity, schema,
/// scopes, references, and revocation status, then atomically admit and install
/// (or upgrade) the Constitution content provider.
///
/// Any failure leaves the previously admitted provider untouched.
pub fn admit_and_install_provider(
    repo_root: &Path,
    binary_path: &Path,
    manifest: &ExtensionManifest,
    trusted_signer_pubkeys_hex: &[String],
) -> Result<AdmittedConstitutionProvider, DecapodError> {
    // 1. Reject loose files / scripts / symlinks and read compiled binary bytes.
    let binary_bytes = verify_compiled_binary_file(binary_path)?;
    let binary_sha256 = encode_hex_lower(&Sha256::digest(&binary_bytes));

    // 2. Require read-only observation mode and zero egress for content providers.
    if manifest.execution_mode != ExtensionExecutionMode::ReadOnlyObservation {
        return Err(DecapodError::ValidationError(
            "CONSTITUTION_PROVIDER_MUST_BE_READ_ONLY".to_string(),
        ));
    }
    if !manifest.egress_policy.allowed_https_hosts.is_empty()
        || !manifest.egress_policy.default_deny
    {
        return Err(DecapodError::ValidationError(
            "CONSTITUTION_PROVIDER_EGRESS_FORBIDDEN: content providers must have zero outbound egress"
                .to_string(),
        ));
    }
    let timeout_ms = match &manifest.carrier {
        ExtensionCarrier::ScrubbedStdioJsonRpc { timeout_ms, .. } => *timeout_ms,
        ExtensionCarrier::WasmComponentWasip2 { .. } => manifest.resource_bounds.max_wall_ms,
    };

    // 3. Require valid Ed25519 signature from a trusted key (unsigned manifests rejected).
    let (Some(pk_hex), Some(sig_hex)) = (&manifest.signer_public_key_hex, &manifest.signature_hex)
    else {
        return Err(DecapodError::ValidationError(
            "CONSTITUTION_PROVIDER_UNSIGNED_REJECTED: compiled Constitution provider requires an Ed25519 signature"
                .to_string(),
        ));
    };
    if !trusted_signer_pubkeys_hex
        .iter()
        .any(|k| k.eq_ignore_ascii_case(pk_hex))
    {
        return Err(DecapodError::ValidationError(
            "CONSTITUTION_PROVIDER_UNTRUSTED_SIGNER: signer public key is not in trusted admission keys"
                .to_string(),
        ));
    }
    let pk_bytes = decode_hex(pk_hex).map_err(DecapodError::ValidationError)?;
    let sig_bytes = decode_hex(sig_hex).map_err(DecapodError::ValidationError)?;
    let canonical_payload = manifest
        .canonical_payload_bytes()
        .map_err(DecapodError::ValidationError)?;
    UnparsedPublicKey::new(&ED25519, &pk_bytes)
        .verify(&canonical_payload, &sig_bytes)
        .map_err(|_| {
            DecapodError::ValidationError(
                "CONSTITUTION_PROVIDER_SIGNATURE_INVALID: Ed25519 signature verification failed"
                    .to_string(),
            )
        })?;

    // 4. Run full adversarial `ext verify` conformance checks against manifest + binary bytes.
    let report = verify_extension_manifest(manifest, Some(&binary_bytes));
    if !report.passed {
        let failed: Vec<String> = report
            .checks
            .iter()
            .filter(|c| !c.passed)
            .map(|c| format!("{}: {}", c.check_id, c.detail))
            .collect();
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_PROVIDER_ADMISSION_FAILED: {}",
            failed.join("; ")
        )));
    }

    // 5. Probe provider over scrubbed stdio JSON-RPC to validate metadata, node list,
    //    schema, references, scopes, and size bounds BEFORE promotion.
    let meta_val = invoke_stdio_constitution_provider(
        binary_path,
        &binary_sha256,
        CONSTITUTION_RPC_METHOD_METADATA,
        serde_json::json!({}),
        timeout_ms,
    )?;
    let metadata: ProviderMetadataResponse = serde_json::from_value(meta_val).map_err(|e| {
        DecapodError::ValidationError(format!("CONSTITUTION_PROVIDER_METADATA_INVALID: {e}"))
    })?;
    if metadata.schema != CONSTITUTION_PROVIDER_SCHEMA {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_PROVIDER_SCHEMA_INCOMPATIBLE: expected `{CONSTITUTION_PROVIDER_SCHEMA}`, got `{}`",
            metadata.schema
        )));
    }
    if metadata.provider_id != manifest.extension_id || metadata.release_version != manifest.version
    {
        return Err(DecapodError::ValidationError(
            "CONSTITUTION_PROVIDER_IDENTITY_MISMATCH: provider metadata does not match signed manifest"
                .to_string(),
        ));
    }
    if !metadata.data_only || metadata.grants_readiness {
        return Err(DecapodError::ValidationError(
            "CONSTITUTION_PROVIDER_DATA_ONLY_VIOLATION".to_string(),
        ));
    }
    if metadata.node_count > MAX_PROVIDER_NODES {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_PROVIDER_TOO_MANY_NODES: {} exceeds limit {MAX_PROVIDER_NODES}",
            metadata.node_count
        )));
    }

    let mut registry = load_registry(repo_root)?;
    if let Some(rev) = is_revoked(
        &registry,
        &metadata.provider_id,
        &metadata.release_version,
        &metadata.content_digest,
        &binary_sha256,
    ) {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_PROVIDER_REVOKED: release `{}` ({}) was revoked: {}",
            metadata.provider_id, metadata.release_version, rev.reason
        )));
    }

    let list_val = invoke_stdio_constitution_provider(
        binary_path,
        &binary_sha256,
        CONSTITUTION_RPC_METHOD_LIST,
        serde_json::json!({}),
        timeout_ms,
    )?;
    let mut node_ids: Vec<String> = list_val
        .get("ids")
        .and_then(|v| v.as_array())
        .ok_or_else(|| {
            DecapodError::ValidationError(
                "CONSTITUTION_PROVIDER_LIST_INVALID: missing `ids` array".to_string(),
            )
        })?
        .iter()
        .map(|v| {
            v.as_str().map(ToString::to_string).ok_or_else(|| {
                DecapodError::ValidationError(
                    "CONSTITUTION_PROVIDER_LIST_INVALID: non-string node id".to_string(),
                )
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    node_ids.sort();
    node_ids.dedup();
    if node_ids.len() > MAX_PROVIDER_NODES || node_ids.len() != metadata.node_count {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_PROVIDER_NODE_COUNT_MISMATCH: metadata declared {}, list returned {}",
            metadata.node_count,
            node_ids.len()
        )));
    }

    let id_set: BTreeSet<&str> = node_ids.iter().map(String::as_str).collect();
    let mut content_hasher = Sha256::new();
    for id in &node_ids {
        let node_val = invoke_stdio_constitution_provider(
            binary_path,
            &binary_sha256,
            CONSTITUTION_RPC_METHOD_GET,
            serde_json::json!({ "id": id }),
            timeout_ms,
        )?;
        let node_digest = validate_provider_node(id, &node_val, &metadata.declared_scopes)?;
        // Validate internal reference integrity.
        if let Some(links) = node_val.get("links") {
            for field in ["references", "referenced_by"] {
                if let Some(refs) = links.get(field).and_then(|v| v.as_array()) {
                    for r in refs {
                        let ref_id = r.as_str().ok_or_else(|| {
                            DecapodError::ValidationError(format!(
                                "CONSTITUTION_PROVIDER_LINK_INVALID: non-string ref in `{id}`"
                            ))
                        })?;
                        if !id_set.contains(ref_id) {
                            return Err(DecapodError::ValidationError(format!(
                                "CONSTITUTION_PROVIDER_BROKEN_REFERENCE: `{id}` references unknown node `{ref_id}`"
                            )));
                        }
                    }
                }
            }
        }
        content_hasher.update(id.as_bytes());
        content_hasher.update(b":");
        content_hasher.update(node_digest.as_bytes());
        content_hasher.update(b"\n");
    }

    let computed_content_digest =
        format!("sha256:{}", encode_hex_lower(&content_hasher.finalize()));
    if normalize_digest(&metadata.content_digest) != computed_content_digest {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_PROVIDER_DIGEST_MISMATCH: metadata claimed {}, computed {}",
            metadata.content_digest, computed_content_digest
        )));
    }

    // 6. Atomic promotion: keep previous admissible release for rollback.
    let previous_release = registry
        .providers
        .remove(&metadata.provider_id)
        .map(Box::new);
    let record = AdmittedConstitutionProvider {
        provider_id: metadata.provider_id.clone(),
        release_version: metadata.release_version,
        content_digest: computed_content_digest,
        binary_path: binary_path.to_string_lossy().to_string(),
        binary_sha256,
        manifest: manifest.clone(),
        declared_scopes: metadata.declared_scopes,
        schema_version: metadata.schema,
        node_ids,
        installed_at: crate::core::time::now_epoch_z(),
        previous_release,
    };

    registry.cache_epoch = registry.cache_epoch.saturating_add(1);
    registry
        .providers
        .insert(record.provider_id.clone(), record.clone());
    save_registry(repo_root, &registry)?;
    Ok(record)
}

/// Explicitly roll back a provider to its previously admitted release.
/// Fails closed if the previous release was revoked or its binary was tampered with.
pub fn rollback_provider(
    repo_root: &Path,
    provider_id: &str,
) -> Result<AdmittedConstitutionProvider, DecapodError> {
    let mut registry = load_registry(repo_root)?;
    let Some(current) = registry.providers.get(provider_id).cloned() else {
        return Err(DecapodError::NotFound(format!(
            "CONSTITUTION_PROVIDER_NOT_INSTALLED: provider `{provider_id}` is not installed"
        )));
    };
    let Some(prev) = current.previous_release else {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_PROVIDER_NO_ROLLBACK_TARGET: provider `{provider_id}` has no recorded previous release"
        )));
    };
    if let Some(rev) = is_revoked(
        &registry,
        &prev.provider_id,
        &prev.release_version,
        &prev.content_digest,
        &prev.binary_sha256,
    ) {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_PROVIDER_ROLLBACK_REVOKED: previous release `{}` ({}) is revoked ({}) and cannot be re-admitted",
            prev.provider_id, prev.release_version, rev.reason
        )));
    }
    let prev_bytes = verify_compiled_binary_file(Path::new(&prev.binary_path))?;
    let prev_sha = encode_hex_lower(&Sha256::digest(&prev_bytes));
    if !prev_sha.eq_ignore_ascii_case(&prev.binary_sha256) {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_PROVIDER_BINARY_TAMPERED: rollback target `{}` digest mismatch",
            prev.binary_path
        )));
    }

    let restored = *prev;
    registry.cache_epoch = registry.cache_epoch.saturating_add(1);
    registry
        .providers
        .insert(restored.provider_id.clone(), restored.clone());
    save_registry(repo_root, &registry)?;
    Ok(restored)
}

/// Record a release revocation and immediately bump `cache_epoch`.
pub fn revoke_provider_release(
    repo_root: &Path,
    revocation: RevokedReleaseRecord,
) -> Result<(), DecapodError> {
    let mut registry = load_registry(repo_root)?;
    registry.revocations.push(revocation);
    registry.cache_epoch = registry.cache_epoch.saturating_add(1);
    save_registry(repo_root, &registry)
}

/// Uninstall a provider while preserving historical receipts and project overrides.
pub fn uninstall_provider(repo_root: &Path, provider_id: &str) -> Result<bool, DecapodError> {
    let mut registry = load_registry(repo_root)?;
    let removed = registry.providers.remove(provider_id).is_some();
    if removed {
        registry.cache_epoch = registry.cache_epoch.saturating_add(1);
        save_registry(repo_root, &registry)?;
    }
    Ok(removed)
}

/// Inspect provider status relative to the repository's `.decapod/config.toml` pin.
pub fn inspect_provider_status(
    repo_root: &Path,
    config: &ConstitutionProviderConfig,
) -> Result<ConstitutionProviderStatus, DecapodError> {
    let registry = load_registry(repo_root)?;
    let base = |state: ConstitutionProviderState| ConstitutionProviderStatus {
        state,
        kernel_orientation_id: assets::KERNEL_ORIENTATION_ID.to_string(),
        kernel_orientation_version: assets::kernel_orientation_version().to_string(),
        kernel_orientation_sha256: assets::kernel_orientation_sha256().to_string(),
        bundled_constitution_included: assets::is_bundled_constitution_enabled(),
        required: config.required,
        provider_id: config.provider_id.clone(),
        release_version: config.pinned_version.clone(),
        content_digest: config.pinned_content_digest.clone(),
        canonical_revision: config.pinned_revision.clone(),
        store_id: config.store_id.clone(),
        store_path: None,
        cache_epoch: registry.cache_epoch,
        blocker_code: None,
        recovery: None,
    };

    // Check host-local read-only Memoria Constitution store first when present or pinned.
    if let Ok(store_home) =
        crate::core::constitution_memoria::resolve_constitution_store_home(Some(repo_root), None)
    {
        let state_exists =
            crate::core::constitution_memoria::store_state_path(&store_home).exists();
        let memoria_pinned = config.pinned_revision.is_some() || config.store_id.is_some();
        if state_exists || memoria_pinned {
            let store_state = crate::core::constitution_memoria::load_store_state(&store_home).ok();
            let has_active_or_revoked = store_state
                .as_ref()
                .is_some_and(|st| st.active_revision.is_some() || !st.revocations.is_empty());
            if has_active_or_revoked || memoria_pinned {
                match crate::core::constitution_memoria::admit_active_revision(
                    &store_home,
                    config,
                    &[],
                ) {
                    Ok(store) => {
                        let m = store.manifest();
                        let mut s = base(if config.has_pin() {
                            ConstitutionProviderState::ActivePinned
                        } else {
                            ConstitutionProviderState::ActiveUnpinned
                        });
                        s.provider_id = Some(m.provider_id.clone());
                        s.release_version = Some(m.release_version.clone());
                        s.content_digest = Some(m.content_digest_sha256.clone());
                        s.canonical_revision = Some(m.canonical_revision.clone());
                        s.store_id = Some(m.store_id.clone());
                        s.store_path = Some(store_home.to_string_lossy().to_string());
                        if let Some(st) = store_state {
                            s.cache_epoch = st.cache_epoch;
                        }
                        return Ok(s);
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        if !msg.contains("CONSTITUTION_STORE_NO_ACTIVE_REVISION")
                            || config.has_pin()
                        {
                            let state = if msg.contains("CONSTITUTION_CORPUS_REVOKED") {
                                ConstitutionProviderState::BlockedRevoked
                            } else if msg.contains("CONSTITUTION_PROVIDER_VERSION_MISMATCH") {
                                ConstitutionProviderState::BlockedVersionMismatch
                            } else if msg.contains("DIGEST_MISMATCH")
                                || msg.contains("REVISION_MISMATCH")
                                || msg.contains("STORE_ID_MISMATCH")
                            {
                                ConstitutionProviderState::BlockedDigestMismatch
                            } else if msg.contains("NO_ACTIVE_REVISION") {
                                ConstitutionProviderState::BlockedMissingPin
                            } else {
                                ConstitutionProviderState::BlockedBinaryIntegrity
                            };
                            let mut s = base(state);
                            s.store_path = Some(store_home.to_string_lossy().to_string());
                            s.blocker_code = Some(
                                msg.split(':')
                                    .next()
                                    .unwrap_or("CONSTITUTION_STORE_BLOCKED")
                                    .trim()
                                    .to_string(),
                            );
                            s.recovery = Some(msg);
                            return Ok(s);
                        }
                    }
                }
            }
        }
    }

    if let Some(ref pinned_id) = config.provider_id {
        let Some(provider) = registry.providers.get(pinned_id) else {
            let mut s = base(ConstitutionProviderState::BlockedMissingPin);
            s.blocker_code = Some("CONSTITUTION_PROVIDER_PIN_MISSING".to_string());
            s.recovery = Some(format!(
                "Install the pinned signed Constitution provider `{pinned_id}` (version={}, digest={}) or clear `[constitution]` in `.decapod/config.toml` to return to kernel-only mode.",
                config.pinned_version.as_deref().unwrap_or("any"),
                config.pinned_content_digest.as_deref().unwrap_or("any"),
            ));
            return Ok(s);
        };
        if let Some(rev) = is_revoked(
            &registry,
            &provider.provider_id,
            &provider.release_version,
            &provider.content_digest,
            &provider.binary_sha256,
        ) {
            let mut s = base(ConstitutionProviderState::BlockedRevoked);
            s.release_version = Some(provider.release_version.clone());
            s.content_digest = Some(provider.content_digest.clone());
            s.blocker_code = Some("CONSTITUTION_PROVIDER_REVOKED".to_string());
            s.recovery = Some(format!(
                "Pinned Constitution provider `{pinned_id}` version `{}` is revoked ({}). Upgrade to an unrevoked signed release and update `[constitution]` in `.decapod/config.toml`.",
                provider.release_version, rev.reason
            ));
            return Ok(s);
        }
        if let Some(ref expected_ver) = config.pinned_version
            && provider.release_version != *expected_ver
        {
            let mut s = base(ConstitutionProviderState::BlockedVersionMismatch);
            s.release_version = Some(provider.release_version.clone());
            s.content_digest = Some(provider.content_digest.clone());
            s.blocker_code = Some("CONSTITUTION_PROVIDER_VERSION_MISMATCH".to_string());
            s.recovery = Some(format!(
                "Project pins `{pinned_id}` version `{expected_ver}`, but installed version is `{}`. Never silently substituting another version; install exact version `{expected_ver}` or update `[constitution].pinned_version`.",
                provider.release_version
            ));
            return Ok(s);
        }
        if let Some(ref expected_dig) = config.pinned_content_digest
            && normalize_digest(&provider.content_digest) != normalize_digest(expected_dig)
        {
            let mut s = base(ConstitutionProviderState::BlockedDigestMismatch);
            s.release_version = Some(provider.release_version.clone());
            s.content_digest = Some(provider.content_digest.clone());
            s.blocker_code = Some("CONSTITUTION_PROVIDER_DIGEST_MISMATCH".to_string());
            s.recovery = Some(format!(
                "Project pins `{pinned_id}` content digest `{expected_dig}`, but installed digest is `{}`. Install the exact matching release or update `[constitution].pinned_content_digest`.",
                provider.content_digest
            ));
            return Ok(s);
        }
        match verify_compiled_binary_file(Path::new(&provider.binary_path)) {
            Ok(bytes)
                if encode_hex_lower(&Sha256::digest(&bytes))
                    .eq_ignore_ascii_case(&provider.binary_sha256) =>
            {
                let mut s = base(ConstitutionProviderState::ActivePinned);
                s.release_version = Some(provider.release_version.clone());
                s.content_digest = Some(provider.content_digest.clone());
                return Ok(s);
            }
            _ => {
                let mut s = base(ConstitutionProviderState::BlockedBinaryIntegrity);
                s.release_version = Some(provider.release_version.clone());
                s.content_digest = Some(provider.content_digest.clone());
                s.blocker_code = Some("CONSTITUTION_PROVIDER_BINARY_TAMPERED".to_string());
                s.recovery = Some(format!(
                    "Admitted binary `{}` for `{pinned_id}` failed pre-use SHA-256 verification. Reinstall the signed provider binary.",
                    provider.binary_path
                ));
                return Ok(s);
            }
        }
    }

    // No explicit project pin: check if an unpinned unrevoked provider is installed.
    if let Some(provider) = registry.providers.values().find(|p| {
        is_revoked(
            &registry,
            &p.provider_id,
            &p.release_version,
            &p.content_digest,
            &p.binary_sha256,
        )
        .is_none()
    }) {
        let mut s = base(ConstitutionProviderState::ActiveUnpinned);
        s.provider_id = Some(provider.provider_id.clone());
        s.release_version = Some(provider.release_version.clone());
        s.content_digest = Some(provider.content_digest.clone());
        return Ok(s);
    }

    Ok(base(ConstitutionProviderState::KernelOnly))
}

fn load_project_constitution_config(repo_root: &Path) -> ConstitutionProviderConfig {
    crate::cli::DecapodProjectConfig::load(repo_root)
        .map(|cfg| cfg.constitution)
        .unwrap_or_default()
}

fn select_active_provider(
    repo_root: &Path,
) -> Result<Option<AdmittedConstitutionProvider>, DecapodError> {
    let config = load_project_constitution_config(repo_root);
    let status = inspect_provider_status(repo_root, &config)?;
    match status.state {
        ConstitutionProviderState::KernelOnly => Ok(None),
        ConstitutionProviderState::ActivePinned | ConstitutionProviderState::ActiveUnpinned => {
            let registry = load_registry(repo_root)?;
            let id = status.provider_id.unwrap_or_default();
            Ok(registry.providers.get(&id).cloned())
        }
        ConstitutionProviderState::BlockedMissingPin
        | ConstitutionProviderState::BlockedRevoked
        | ConstitutionProviderState::BlockedVersionMismatch
        | ConstitutionProviderState::BlockedDigestMismatch
        | ConstitutionProviderState::BlockedBinaryIntegrity => {
            let code = status
                .blocker_code
                .unwrap_or_else(|| "CONSTITUTION_PROVIDER_BLOCKED".to_string());
            let recovery = status.recovery.unwrap_or_else(|| {
                "Restore or update the pinned Constitution provider.".to_string()
            });
            Err(DecapodError::ValidationError(format!("{code}: {recovery}")))
        }
    }
}

/// Enforce pinned Constitution provider readiness ONLY for actions that depend
/// on the pinned Constitution provider (never blocking kernel-only projects!).
pub fn enforce_required_provider_if_pinned(
    repo_root: &Path,
) -> Result<ConstitutionProviderStatus, DecapodError> {
    let config = load_project_constitution_config(repo_root);
    let status = inspect_provider_status(repo_root, &config)?;
    if config.required {
        match status.state {
            ConstitutionProviderState::ActivePinned => Ok(status),
            _ => {
                let code = status
                    .blocker_code
                    .unwrap_or_else(|| "CONSTITUTION_PROVIDER_REQUIRED".to_string());
                let recovery = status.recovery.unwrap_or_else(|| {
                    "Install the required pinned Constitution content provider plugin.".to_string()
                });
                Err(DecapodError::ValidationError(format!("{code}: {recovery}")))
            }
        }
    } else {
        Ok(status)
    }
}

fn try_open_active_memoria_store(
    repo_root: &Path,
) -> Result<Option<crate::core::constitution_memoria::ReadOnlyConstitutionStore>, DecapodError> {
    let config = load_project_constitution_config(repo_root);
    let Ok(store_home) =
        crate::core::constitution_memoria::resolve_constitution_store_home(Some(repo_root), None)
    else {
        return Ok(None);
    };
    let state_exists = crate::core::constitution_memoria::store_state_path(&store_home).exists();
    let memoria_pinned = config.pinned_revision.is_some() || config.store_id.is_some();
    if !state_exists && !memoria_pinned {
        return Ok(None);
    }
    let state = crate::core::constitution_memoria::load_store_state(&store_home)?;
    if state.active_revision.is_none() && !memoria_pinned {
        return Ok(None);
    }
    crate::core::constitution_memoria::admit_active_revision(&store_home, &config, &[]).map(Some)
}

/// Resolve a Constitution or orientation document for `repo_root` with full provenance.
///
/// Precedence:
/// 1. `core/KERNEL_ORIENTATION` and `docs/agent/*` ALWAYS resolve locally offline
///    (even if an optional pinned provider is missing or revoked).
/// 2. Active host-local read-only Memoria Constitution store (`~/.local/decapod/constitution`
///    or `$DECAPOD_CONSTITUTION_HOME`), strictly pinned and verified read-only.
/// 3. Admitted stdio Constitution content provider (respecting exact project pin; fails closed
///    without silent substitution when pinned version/digest is missing or revoked).
/// 4. Legacy bundled corpus when compiled with `--features bundled-constitution`.
pub fn resolve_doc_for_repo(
    repo_root: &Path,
    id: &str,
) -> Result<Option<ResolvedConstitutionDoc>, DecapodError> {
    let key = id.strip_prefix("embedded/").unwrap_or(id);

    // 1. Always serve Kernel Minimum Orientation and embedded docs/agent/* locally offline.
    if (key == assets::KERNEL_ORIENTATION_ID
        || key.starts_with("docs/agent/")
        || key.starts_with("core/KERNEL_ORIENTATION"))
        && let Some(raw) = assets::get_embedded_doc(key)
    {
        let value = serde_json::from_str::<serde_json::Value>(&raw)
            .unwrap_or_else(|_| serde_json::json!({ "text": raw }));
        let node_sha256 = encode_hex_lower(&Sha256::digest(raw.as_bytes()));
        let source = if key.starts_with("docs/agent/") {
            ConstitutionContentSource::EmbeddedAgentDocs
        } else {
            ConstitutionContentSource::KernelMinimumOrientation
        };
        return Ok(Some(ResolvedConstitutionDoc {
            id: key.to_string(),
            raw_json: raw,
            value,
            provenance: ConstitutionProvenance {
                source,
                provider_id: None,
                release_version: assets::kernel_orientation_version().to_string(),
                content_digest: format!("sha256:{}", assets::kernel_orientation_sha256()),
                node_sha256,
                canonical_revision: None,
                store_id: None,
                data_only: true,
                grants_readiness: false,
            },
        }));
    }

    // 2. Try active host-local read-only Memoria Constitution store.
    //    If an extension-only store does not contain `key`, fall through to
    //    admitted providers and the built-in Constitution rather than shadowing
    //    the mandatory base (#2767, #2803).
    if let Some(store) = try_open_active_memoria_store(repo_root)?
        && let Some(doc) = store.get_doc(key)
    {
        return Ok(Some(doc));
    }

    // 3. Try admitted stdio Constitution provider (fails closed on missing/revoked/mismatched pin!).
    if let Some(provider) = select_active_provider(repo_root)?
        && provider.node_ids.iter().any(|n| n == key)
    {
        let timeout_ms = match &provider.manifest.carrier {
            ExtensionCarrier::ScrubbedStdioJsonRpc { timeout_ms, .. } => *timeout_ms,
            ExtensionCarrier::WasmComponentWasip2 { .. } => {
                provider.manifest.resource_bounds.max_wall_ms
            }
        };
        let node_val = invoke_stdio_constitution_provider(
            Path::new(&provider.binary_path),
            &provider.binary_sha256,
            CONSTITUTION_RPC_METHOD_GET,
            serde_json::json!({ "id": key }),
            timeout_ms,
        )?;
        let node_sha256 = validate_provider_node(key, &node_val, &provider.declared_scopes)?;
        let raw_json = serde_json::to_string(&node_val).unwrap_or_default();
        return Ok(Some(ResolvedConstitutionDoc {
            id: key.to_string(),
            raw_json,
            value: node_val,
            provenance: ConstitutionProvenance {
                source: ConstitutionContentSource::AdmittedProvider,
                provider_id: Some(provider.provider_id),
                release_version: provider.release_version,
                content_digest: provider.content_digest,
                node_sha256,
                canonical_revision: None,
                store_id: None,
                data_only: true,
                grants_readiness: false,
            },
        }));
    }

    // 4. Fallback to embedded doc (e.g., when compiled with `--features bundled-constitution`).
    if let Some(raw) = assets::get_embedded_doc(key) {
        let value = serde_json::from_str::<serde_json::Value>(&raw)
            .unwrap_or_else(|_| serde_json::json!({ "text": raw }));
        let node_sha256 = encode_hex_lower(&Sha256::digest(raw.as_bytes()));
        return Ok(Some(ResolvedConstitutionDoc {
            id: key.to_string(),
            raw_json: raw,
            value,
            provenance: ConstitutionProvenance {
                source: ConstitutionContentSource::BundledLegacyCorpus,
                provider_id: None,
                release_version: env!("CARGO_PKG_VERSION").to_string(),
                content_digest: format!("sha256:{node_sha256}"),
                node_sha256,
                canonical_revision: None,
                store_id: None,
                data_only: true,
                grants_readiness: false,
            },
        }));
    }

    Ok(None)
}

/// List all constitution node IDs available to `repo_root` (embedded + Memoria store + admitted provider).
pub fn list_doc_ids_for_repo(repo_root: &Path) -> Result<Vec<String>, DecapodError> {
    let mut ids: BTreeSet<String> = assets::list_docs().into_iter().collect();
    if let Some(store) = try_open_active_memoria_store(repo_root)? {
        for id in store.list_ids() {
            ids.insert(id);
        }
        return Ok(ids.into_iter().collect());
    }
    if let Some(provider) = select_active_provider(repo_root)? {
        for id in provider.node_ids {
            ids.insert(id);
        }
    }
    Ok(ids.into_iter().collect())
}

/// Deterministically search the active Memoria Constitution store for `repo_root`, if installed.
pub fn search_memoria_store_for_repo(
    repo_root: &Path,
    query: &str,
    limit: usize,
) -> Result<Option<Vec<ProviderSearchHit>>, DecapodError> {
    if let Some(store) = try_open_active_memoria_store(repo_root)? {
        return Ok(Some(store.search(query, limit)));
    }
    Ok(None)
}

/// Query typed links from the active Memoria Constitution store for `repo_root`, if installed.
pub fn query_typed_links_for_repo(
    repo_root: &Path,
    id: &str,
    edge_kinds: Option<&[&str]>,
) -> Result<Option<Vec<crate::core::constitution_memoria::ConstitutionLinkRecord>>, DecapodError> {
    if let Some(store) = try_open_active_memoria_store(repo_root)? {
        return Ok(store.query_links(id, edge_kinds));
    }
    Ok(None)
}

/// Outgoing and incoming graph links (`references`, `referenced_by`) for a Constitution node.
pub type ConstitutionNodeLinks = (Vec<String>, Vec<String>);

/// Query graph links (`references`, `referenced_by`) for a node via provider or embedded docs.
pub fn query_links_for_repo(
    repo_root: &Path,
    id: &str,
) -> Result<Option<ConstitutionNodeLinks>, DecapodError> {
    let Some(doc) = resolve_doc_for_repo(repo_root, id)? else {
        return Ok(None);
    };
    let links = doc.value.get("links");
    let references = links
        .and_then(|l| l.get("references"))
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(ToString::to_string))
                .collect()
        })
        .unwrap_or_default();
    let referenced_by = links
        .and_then(|l| l.get("referenced_by"))
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(ToString::to_string))
                .collect()
        })
        .unwrap_or_default();
    Ok(Some((references, referenced_by)))
}

/// Typed, actionable not-found message explaining slim-kernel orientation vs
/// optional Constitution content providers.
pub fn missing_constitution_node_message(section: &str) -> String {
    format!(
        "CONSTITUTION_NODE_NOT_AVAILABLE: `{section}` is not bundled in the slim Decapod kernel. \
         Available locally offline: `{}` and `docs/agent/*` (`decapod docs ingest`). \
         Install a signed versioned Constitution content provider plugin (`decapod.plugin.rpc.v1`) \
         or build with `--features bundled-constitution` for legacy rollback.",
        assets::KERNEL_ORIENTATION_ID
    )
}
