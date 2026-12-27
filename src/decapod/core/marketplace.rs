//! Decapod Public Marketplace Client & Verified Binary Installer
//! (`DecapodLabs/decapod#2768`).
//!
//! Security & custody boundaries:
//! - Downloaded and installed binaries are stored STRICTLY outside the source
//!   repository and STRICTLY outside `<project>.decapod` sidecar repositories
//!   (defaulting to `$XDG_DATA_HOME/decapod/marketplace` or
//!   `$HOME/.local/share/decapod/marketplace`, overrideable via
//!   `DECAPOD_MARKETPLACE_HOME` for isolated deterministic tests).
//! - Staging transfers are byte-bounded, non-executable (`0600`), never
//!   executed during download/install/update/restore/rollback, and verified for
//!   exact length, SHA-256 digest, manifest conformance, monotonic
//!   `policy_epoch` / `listing_revision`, single-use challenge consumption, and
//!   dual-root `extension_sdk::marketplace::admit_with_pins` BEFORE atomic
//!   promotion.
//! - Corrupt, truncated, revoked, or unauthorized updates abort in staging and
//!   preserve the prior admissible version intact.
//! - Independent offline verification receipts persist across `remove` so
//!   historical verified installs remain replayable completely offline.
//! - Public-repository neutrality: zero hardcoded pricing or private billing
//!   internals; only neutral technical reason codes and endpoint-supplied URLs.

use crate::core::crypto_agility::{decode_hex, encode_hex_lower};
use crate::core::extension_sdk::{
    ExtensionManifest, MarketplaceAdmissionDecision,
    marketplace::{self, AdmissionPolicy, Operation, PlatformPins, Proof, Request},
    validate_extension_egress_host,
};
use crate::core::host_identity::current_host_target_triple;
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const MARKETPLACE_HOME_ENV: &str = "DECAPOD_MARKETPLACE_HOME";
pub const MARKETPLACE_ENDPOINT_ENV: &str = "DECAPOD_MARKETPLACE_ENDPOINT";
pub const MARKETPLACE_ALLOW_LOOPBACK_ENV: &str = "DECAPOD_MARKETPLACE_ALLOW_LOOPBACK_HTTP";

pub const MARKETPLACE_RECEIPT_SCHEMA: &str = "decapod.marketplace-install-receipt.v1";
pub const MARKETPLACE_STATUS_SCHEMA: &str = "decapod.marketplace-status.v1";
pub const DEFAULT_MAX_ARTIFACT_BYTES: u64 = 64 * 1024 * 1024;
pub const DEFAULT_MAX_JSON_BYTES: usize = 2 * 1024 * 1024;
const DEFAULT_HTTP_TIMEOUT_SECS: u64 = 15;

/// Runtime configuration for `MarketplaceClient`.
#[derive(Debug, Clone)]
pub struct MarketplaceConfig {
    pub store_root: PathBuf,
    pub endpoint: Option<String>,
    pub allow_loopback_http: bool,
    pub max_artifact_bytes: u64,
    pub host_api: String,
    pub pins: Option<PlatformPins>,
}

impl MarketplaceConfig {
    /// Build default production config from environment variables.
    /// Production trust roots come strictly from `marketplace::platform_pins()`
    /// (unprovisioned `None` by default; NEVER read from CLI or server).
    pub fn from_env(
        current_repo_root: Option<&Path>,
        sidecar_root: Option<&Path>,
    ) -> Result<Self, String> {
        let store_root = resolve_marketplace_home(current_repo_root, sidecar_root)?;
        let endpoint = std::env::var(MARKETPLACE_ENDPOINT_ENV)
            .ok()
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty());
        let allow_loopback_http = std::env::var(MARKETPLACE_ALLOW_LOOPBACK_ENV)
            .ok()
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
        Ok(Self {
            store_root,
            endpoint,
            allow_loopback_http,
            max_artifact_bytes: DEFAULT_MAX_ARTIFACT_BYTES,
            host_api: "v1".to_string(),
            pins: marketplace::platform_pins(),
        })
    }

    /// Construct a deterministic test config with an explicit store directory,
    /// loopback registry endpoint, and explicitly injected test platform pins.
    pub fn for_local_registry(
        store_root: PathBuf,
        endpoint: String,
        pins: Option<PlatformPins>,
    ) -> Result<Self, String> {
        validate_store_outside_repo_and_sidecar(&store_root, None, None)?;
        Ok(Self {
            store_root,
            endpoint: Some(endpoint.trim_end_matches('/').to_string()),
            allow_loopback_http: true,
            max_artifact_bytes: DEFAULT_MAX_ARTIFACT_BYTES,
            host_api: "v1".to_string(),
            pins,
        })
    }
}

/// Resolve the marketplace binary/data home directory strictly outside the
/// source repository and strictly outside `<project>.decapod` sidecars.
pub fn resolve_marketplace_home(
    current_repo_root: Option<&Path>,
    sidecar_root: Option<&Path>,
) -> Result<PathBuf, String> {
    let raw = if let Ok(explicit) = std::env::var(MARKETPLACE_HOME_ENV) {
        let trimmed = explicit.trim();
        if trimmed.is_empty() {
            return Err("MARKET_STORE_PATH_EMPTY".to_string());
        }
        PathBuf::from(trimmed)
    } else if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
        && !xdg.trim().is_empty()
    {
        PathBuf::from(xdg.trim())
            .join("decapod")
            .join("marketplace")
    } else if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        PathBuf::from(home.trim())
            .join(".local")
            .join("share")
            .join("decapod")
            .join("marketplace")
    } else {
        std::env::temp_dir().join("decapod").join("marketplace")
    };
    validate_store_outside_repo_and_sidecar(&raw, current_repo_root, sidecar_root)?;
    Ok(raw)
}

fn canonicalize_or_normalize(path: &Path) -> PathBuf {
    if let Ok(canon) = path.canonicalize() {
        return canon;
    }
    let mut parts = Vec::new();
    let mut cur = path;
    loop {
        if let Ok(canon) = cur.canonicalize() {
            let mut out = canon;
            for p in parts.into_iter().rev() {
                out.push(p);
            }
            return out;
        }
        match (cur.file_name(), cur.parent()) {
            (Some(name), Some(parent)) => {
                parts.push(name.to_os_string());
                cur = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// Fail closed if `store_root` is inside `repo_root`, inside `sidecar_root`, or
/// contains any path component ending in `.decapod` (either `.decapod/` or
/// `<project>.decapod/`).
pub fn validate_store_outside_repo_and_sidecar(
    store_root: &Path,
    repo_root: Option<&Path>,
    sidecar_root: Option<&Path>,
) -> Result<(), String> {
    let norm_store = canonicalize_or_normalize(store_root);
    for comp in norm_store.components() {
        let seg = comp.as_os_str().to_string_lossy();
        if seg == ".decapod" || seg.ends_with(".decapod") {
            return Err(format!(
                "MARKET_STORE_INSIDE_REPO_FORBIDDEN: marketplace store `{}` cannot live inside `.decapod` or `<project>.decapod` sidecar",
                store_root.display()
            ));
        }
    }
    if let Some(repo) = repo_root {
        let norm_repo = canonicalize_or_normalize(repo);
        if norm_store == norm_repo || norm_store.starts_with(&norm_repo) {
            return Err(format!(
                "MARKET_STORE_INSIDE_REPO_FORBIDDEN: marketplace store `{}` must stay outside source repository `{}`",
                store_root.display(),
                repo.display()
            ));
        }
    }
    if let Some(sidecar) = sidecar_root {
        let norm_sidecar = canonicalize_or_normalize(sidecar);
        if norm_store == norm_sidecar || norm_store.starts_with(&norm_sidecar) {
            return Err(format!(
                "MARKET_STORE_INSIDE_REPO_FORBIDDEN: marketplace store `{}` must stay outside sidecar `{}`",
                store_root.display(),
                sidecar.display()
            ));
        }
    }
    Ok(())
}

// ============================================================================
// Wire & Local State Data Models
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogListingSummary {
    pub listing_id: String,
    pub extension_id: String,
    pub publisher_id: String,
    pub display_name: String,
    pub summary: String,
    pub latest_version: String,
    pub listing_revision: u64,
    pub carriers: Vec<String>,
    pub targets: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listing_url: Option<String>,
    #[serde(default)]
    pub withdrawn: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogSearchResponse {
    pub listings: Vec<CatalogListingSummary>,
    pub policy_epoch: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetArtifactDescriptor {
    pub target: String,
    pub arch: String,
    pub abi: String,
    pub carrier: String,
    pub min_runtime: String,
    pub api_range: String,
    pub size: u64,
    pub artifact_sha256: String,
    pub download_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogInspectResponse {
    pub listing_id: String,
    pub extension_id: String,
    pub publisher_id: String,
    pub display_name: String,
    pub summary: String,
    pub version: String,
    pub listing_revision: u64,
    pub policy_epoch: u64,
    pub policy_expires_at: u64,
    pub host_api: String,
    pub dependencies_sha256_hex: String,
    pub manifest: ExtensionManifest,
    pub targets: Vec<TargetArtifactDescriptor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listing_url: Option<String>,
    #[serde(default)]
    pub withdrawn: bool,
    #[serde(default)]
    pub revoked_digests: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceLoginStartResponse {
    pub device_code: String,
    pub user_code: String,
    pub verification_url: String,
    pub expires_in_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceLoginExchangeResponse {
    pub github_user_id: u64,
    pub github_login: String,
    pub access_token: String,
    pub expires_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalMarketplaceSession {
    pub github_user_id: u64,
    pub github_login: String,
    pub access_token: String,
    pub expires_at: u64,
    pub device_public_key_hex: String,
    pub device_key_sha256_hex: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryEntry {
    pub listing_id: String,
    pub extension_id: String,
    pub version: String,
    pub listing_revision: u64,
    pub restorable: bool,
    #[serde(default)]
    pub withdrawn: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listing_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryResponse {
    pub github_user_id: u64,
    pub entries: Vec<LibraryEntry>,
    pub policy_epoch: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrantAcquireResponse {
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_signature_hex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grant_signature_hex: Option<String>,
    #[serde(default)]
    pub issued_at: u64,
    #[serde(default)]
    pub expires_at: u64,
    #[serde(default)]
    pub policy_epoch: u64,
    #[serde(default)]
    pub policy_expires_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledReleaseRecord {
    pub listing_id: String,
    pub extension_id: String,
    pub publisher_id: String,
    pub version: String,
    pub listing_revision: u64,
    pub target: String,
    pub carrier: String,
    pub host_api: String,
    pub size: u64,
    pub artifact_sha256: String,
    pub manifest_digest_sha256: String,
    pub dependencies_sha256_hex: String,
    pub policy_epoch: u64,
    pub installed_at: u64,
    pub installed_for_github_user_id: u64,
    pub device_key_sha256_hex: String,
    pub receipt_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledPluginState {
    pub listing_id: String,
    pub extension_id: String,
    pub active_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_version: Option<String>,
    pub active_listing_revision: u64,
    pub installed_for_github_user_id: u64,
    pub device_key_sha256_hex: String,
    pub revoked: bool,
    pub versions: BTreeMap<String, InstalledReleaseRecord>,
}

/// Independent append-only offline receipt persisted across `remove` so
/// historical verified installs can be replayed offline without network access.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfflineInstallReceipt {
    pub schema: String,
    pub receipt_id: String,
    pub recorded_at: u64,
    pub listing_id: String,
    pub extension_id: String,
    pub publisher_id: String,
    pub version: String,
    pub listing_revision: u64,
    pub target: String,
    pub carrier: String,
    pub artifact_size: u64,
    pub artifact_sha256: String,
    pub manifest_digest_sha256: String,
    pub github_user_id: u64,
    pub device_key_sha256_hex: String,
    pub policy_epoch: u64,
    pub decision: MarketplaceAdmissionDecision,
    pub receipt_digest_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LocalPolicyState {
    pub high_water_policy_epoch: u64,
    #[serde(default)]
    pub listing_revisions: BTreeMap<String, u64>,
    #[serde(default)]
    pub revoked_listings: BTreeSet<String>,
    #[serde(default)]
    pub revoked_digests: BTreeSet<String>,
    #[serde(default)]
    pub consumed_challenges: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketplaceStatusReport {
    pub schema: String,
    pub store_root: String,
    pub endpoint_configured: bool,
    pub trust_roots_provisioned: bool,
    pub authenticated_github_user_id: Option<u64>,
    pub authenticated_github_login: Option<String>,
    pub device_key_sha256_hex: Option<String>,
    pub high_water_policy_epoch: u64,
    pub installed_plugins: Vec<InstalledPluginState>,
    pub receipts_count: usize,
    pub grants_readiness: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallOperationResult {
    pub listing_id: String,
    pub extension_id: String,
    pub version: String,
    pub target: String,
    pub carrier: String,
    pub artifact_sha256: String,
    pub receipt_id: String,
    pub restored_from_library: bool,
    pub decision: MarketplaceAdmissionDecision,
    pub grants_readiness: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceiptReplayReport {
    pub receipt_id: String,
    pub valid: bool,
    pub offline_verified: bool,
    pub binary_still_installed: bool,
    pub reason: String,
    pub listing_id: String,
    pub version: String,
    pub artifact_sha256: String,
    pub grants_readiness: bool,
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn sanitize_path_id(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 160
        || trimmed.contains("..")
        || trimmed.starts_with('/')
        || trimmed.contains('\\')
    {
        return Err(format!("MARKET_INVALID_IDENTIFIER: `{raw}`"));
    }
    let slug: String = trimmed
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if slug.is_empty() || slug == "." || slug == ".." {
        return Err(format!("MARKET_INVALID_IDENTIFIER: `{raw}`"));
    }
    Ok(slug)
}

fn atomic_write_bytes(path: &Path, bytes: &[u8], mode_0600: bool) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("MARKET_IO_MKDIR: {e}"))?;
    }
    let tmp = path.with_extension(format!("tmp-{}-{}", std::process::id(), now_unix_secs()));
    {
        let mut f = fs::File::create(&tmp).map_err(|e| format!("MARKET_IO_CREATE: {e}"))?;
        f.write_all(bytes)
            .map_err(|e| format!("MARKET_IO_WRITE: {e}"))?;
        let _ = f.sync_all();
    }
    #[cfg(unix)]
    if mode_0600 {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp, path).map_err(|e| format!("MARKET_IO_RENAME: {e}"))?;
    Ok(())
}

fn generate_random_32() -> Result<[u8; 32], String> {
    let mut buf = [0u8; 32];
    SystemRandom::new()
        .fill(&mut buf)
        .map_err(|_| "MARKET_RNG_FAILED".to_string())?;
    Ok(buf)
}

// ============================================================================
// Bounded HTTP Transport (Loopback pure-Rust TCP + HTTPS-only curl)
// ============================================================================

pub(crate) struct HttpClientResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

pub(crate) fn validate_endpoint_url(url: &str, allow_loopback_http: bool) -> Result<bool, String> {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.contains('#') || trimmed.chars().any(|c| c.is_control()) {
        return Err("MARKET_ENDPOINT_INVALID_URL".to_string());
    }
    if let Some(rest) = trimmed.strip_prefix("http://") {
        if !allow_loopback_http {
            return Err("MARKET_ENDPOINT_HTTPS_REQUIRED".to_string());
        }
        let authority = rest.split(['/', '?']).next().unwrap_or("");
        if authority.starts_with("127.0.0.1:")
            || authority == "127.0.0.1"
            || authority.starts_with("[::1]:")
            || authority == "[::1]"
        {
            return Ok(true);
        }
        return Err("MARKET_ENDPOINT_LOOPBACK_ONLY_FOR_HTTP".to_string());
    }
    let Some(rest) = trimmed.strip_prefix("https://") else {
        return Err("MARKET_ENDPOINT_HTTPS_REQUIRED".to_string());
    };
    let authority = rest.split(['/', '?']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') || authority.starts_with('[') {
        return Err("MARKET_ENDPOINT_AUTHORITY_INVALID".to_string());
    }
    let host = match authority.split_once(':') {
        Some((h, "443")) => h,
        Some(_) => return Err("MARKET_ENDPOINT_NON_443_PORT_FORBIDDEN".to_string()),
        None => authority,
    };
    validate_extension_egress_host(host)?;
    Ok(false)
}

pub(crate) fn http_request_bounded(
    method: &str,
    url: &str,
    bearer_token: Option<&str>,
    json_body: Option<&[u8]>,
    allow_loopback_http: bool,
    max_response_bytes: usize,
) -> Result<HttpClientResponse, String> {
    let is_loopback = validate_endpoint_url(url, allow_loopback_http)?;
    if is_loopback {
        return loopback_tcp_http_request(method, url, bearer_token, json_body, max_response_bytes);
    }
    https_curl_request(method, url, bearer_token, json_body, max_response_bytes)
}

fn loopback_tcp_http_request(
    method: &str,
    url: &str,
    bearer_token: Option<&str>,
    json_body: Option<&[u8]>,
    max_response_bytes: usize,
) -> Result<HttpClientResponse, String> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| "MARKET_HTTP_LOOPBACK_PREFIX".to_string())?;
    let (authority, path_and_query) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    let authority = authority.to_string();
    let timeout = Duration::from_secs(DEFAULT_HTTP_TIMEOUT_SECS);
    let body = json_body.unwrap_or(&[]);
    let mut req = format!(
        "{method} {path_and_query} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\nAccept: application/json, application/octet-stream\r\n"
    );
    if let Some(tok) = bearer_token
        && !tok.trim().is_empty()
    {
        req.push_str(&format!("Authorization: Bearer {}\r\n", tok.trim()));
    }
    if json_body.is_some() {
        req.push_str("Content-Type: application/json\r\n");
    }
    req.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));

    let hard_cap = (max_response_bytes as u64).saturating_add(64 * 1024);
    let run_async = || -> Result<Vec<u8>, String> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("MARKET_HTTP_RUNTIME_FAILED: {e}"))?;
        rt.block_on(async {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let mut stream =
                tokio::time::timeout(timeout, tokio::net::TcpStream::connect(&authority))
                    .await
                    .map_err(|_| "MARKET_HTTP_CONNECT_TIMEOUT".to_string())?
                    .map_err(|e| format!("MARKET_HTTP_CONNECT_FAILED: {e}"))?;

            tokio::time::timeout(timeout, async {
                stream
                    .write_all(req.as_bytes())
                    .await
                    .map_err(|e| format!("MARKET_HTTP_WRITE_FAILED: {e}"))?;
                if !body.is_empty() {
                    stream
                        .write_all(body)
                        .await
                        .map_err(|e| format!("MARKET_HTTP_WRITE_BODY_FAILED: {e}"))?;
                }
                stream
                    .flush()
                    .await
                    .map_err(|e| format!("MARKET_HTTP_FLUSH_FAILED: {e}"))?;

                let mut raw = Vec::new();
                stream
                    .take(hard_cap.saturating_add(1))
                    .read_to_end(&mut raw)
                    .await
                    .map_err(|e| format!("MARKET_HTTP_READ_FAILED: {e}"))?;
                Ok::<Vec<u8>, String>(raw)
            })
            .await
            .map_err(|_| "MARKET_HTTP_IO_TIMEOUT".to_string())?
        })
    };
    let raw = if tokio::runtime::Handle::try_current().is_ok() {
        std::thread::scope(|s| s.spawn(run_async).join())
            .map_err(|_| "MARKET_HTTP_THREAD_PANIC".to_string())??
    } else {
        run_async()?
    };

    let header_end = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| "MARKET_HTTP_MALFORMED_RESPONSE".to_string())?;
    let header_str = std::str::from_utf8(&raw[..header_end])
        .map_err(|_| "MARKET_HTTP_INVALID_HEADER_UTF8".to_string())?;
    let mut lines = header_str.lines();
    let status_line = lines
        .next()
        .ok_or_else(|| "MARKET_HTTP_MISSING_STATUS".to_string())?;
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "MARKET_HTTP_INVALID_STATUS".to_string())?;

    // Explicitly reject redirects (fail closed).
    if (300..400).contains(&status) {
        return Err("MARKET_HTTP_REDIRECT_FORBIDDEN".to_string());
    }

    let mut declared_content_len: Option<usize> = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
            && let Ok(n) = v.trim().parse::<usize>()
        {
            declared_content_len = Some(n);
        }
    }

    let body_slice = &raw[header_end + 4..];
    if body_slice.len() > max_response_bytes {
        return Err("MARKET_DOWNLOAD_EXCEEDS_MAX_BYTES".to_string());
    }
    if let Some(expected) = declared_content_len
        && body_slice.len() != expected
    {
        return Err(format!(
            "MARKET_DOWNLOAD_TRUNCATED: expected {expected} bytes from Content-Length, got {}",
            body_slice.len()
        ));
    }

    Ok(HttpClientResponse {
        status,
        body: body_slice.to_vec(),
    })
}

fn https_curl_request(
    method: &str,
    url: &str,
    bearer_token: Option<&str>,
    json_body: Option<&[u8]>,
    max_response_bytes: usize,
) -> Result<HttpClientResponse, String> {
    let mut cmd = Command::new("curl");
    cmd.arg("--disable").args([
        "--silent",
        "--show-error",
        "--proto",
        "=https",
        "--tlsv1.2",
        "--max-redirs",
        "0",
        "--connect-timeout",
        &DEFAULT_HTTP_TIMEOUT_SECS.to_string(),
        "--max-time",
        &(DEFAULT_HTTP_TIMEOUT_SECS * 2).to_string(),
        "--max-filesize",
        &max_response_bytes.to_string(),
        "--request",
        method,
        "--write-out",
        "\n%{http_code}",
    ]);
    if json_body.is_some() {
        cmd.args(["--header", "Content-Type: application/json"]);
    }
    cmd.arg(url);

    let mut config_stdin = String::new();
    if let Some(tok) = bearer_token
        && !tok.trim().is_empty()
    {
        config_stdin.push_str(&format!(
            "header = \"Authorization: Bearer {}\"\n",
            tok.trim()
        ));
    }
    if let Some(body) = json_body {
        cmd.args(["--data-binary", "@-"]);
        // When both bearer and body are needed, pass bearer via --config file
        if !config_stdin.is_empty() {
            let cfg_file = tempfile::NamedTempFile::new()
                .map_err(|e| format!("MARKET_CURL_TMP_FAILED: {e}"))?;
            fs::write(cfg_file.path(), &config_stdin)
                .map_err(|e| format!("MARKET_CURL_CFG_WRITE: {e}"))?;
            cmd.arg("--config").arg(cfg_file.path());
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            let mut child = cmd
                .spawn()
                .map_err(|e| format!("MARKET_CURL_SPAWN_FAILED: {e}"))?;
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(body);
            }
            let out = child
                .wait_with_output()
                .map_err(|e| format!("MARKET_CURL_WAIT_FAILED: {e}"))?;
            return parse_curl_output(&out, max_response_bytes);
        }
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("MARKET_CURL_SPAWN_FAILED: {e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(body);
        }
        let out = child
            .wait_with_output()
            .map_err(|e| format!("MARKET_CURL_WAIT_FAILED: {e}"))?;
        return parse_curl_output(&out, max_response_bytes);
    }

    if !config_stdin.is_empty() {
        cmd.args(["--config", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("MARKET_CURL_SPAWN_FAILED: {e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(config_stdin.as_bytes());
        }
        let out = child
            .wait_with_output()
            .map_err(|e| format!("MARKET_CURL_WAIT_FAILED: {e}"))?;
        return parse_curl_output(&out, max_response_bytes);
    }

    let out = cmd
        .output()
        .map_err(|e| format!("MARKET_CURL_EXEC_FAILED: {e}"))?;
    parse_curl_output(&out, max_response_bytes)
}

fn parse_curl_output(
    out: &std::process::Output,
    max_response_bytes: usize,
) -> Result<HttpClientResponse, String> {
    if !out.status.success() {
        return Err(format!(
            "MARKET_HTTP_TRANSPORT_FAILED: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let split_idx = out
        .stdout
        .iter()
        .rposition(|&b| b == b'\n')
        .ok_or_else(|| "MARKET_HTTP_MISSING_STATUS_DELIMITER".to_string())?;
    let body = &out.stdout[..split_idx];
    if body.len() > max_response_bytes {
        return Err("MARKET_DOWNLOAD_EXCEEDS_MAX_BYTES".to_string());
    }
    let status_str = std::str::from_utf8(&out.stdout[split_idx + 1..])
        .unwrap_or("")
        .trim();
    let status: u16 = status_str
        .parse()
        .map_err(|_| "MARKET_HTTP_INVALID_STATUS".to_string())?;
    if (300..400).contains(&status) {
        return Err("MARKET_HTTP_REDIRECT_FORBIDDEN".to_string());
    }
    Ok(HttpClientResponse {
        status,
        body: body.to_vec(),
    })
}

// ============================================================================
// MarketplaceClient Implementation
// ============================================================================

pub struct MarketplaceClient {
    config: MarketplaceConfig,
}

impl MarketplaceClient {
    pub fn new(config: MarketplaceConfig) -> Result<Self, String> {
        validate_store_outside_repo_and_sidecar(&config.store_root, None, None)?;
        Ok(Self { config })
    }

    pub fn config(&self) -> &MarketplaceConfig {
        &self.config
    }

    fn session_path(&self) -> PathBuf {
        self.config.store_root.join("session.json")
    }

    fn device_key_path(&self) -> PathBuf {
        self.config.store_root.join("device-key.pkcs8")
    }

    fn policy_state_path(&self) -> PathBuf {
        self.config.store_root.join("policy_state.json")
    }

    fn plugins_dir(&self) -> PathBuf {
        self.config.store_root.join("plugins")
    }

    fn receipts_dir(&self) -> PathBuf {
        self.config.store_root.join("receipts")
    }

    fn staging_dir(&self) -> PathBuf {
        self.config.store_root.join("staging")
    }

    fn plugin_dir(&self, listing_id: &str) -> Result<PathBuf, String> {
        Ok(self.plugins_dir().join(sanitize_path_id(listing_id)?))
    }

    fn plugin_state_path(&self, listing_id: &str) -> Result<PathBuf, String> {
        Ok(self.plugin_dir(listing_id)?.join("state.json"))
    }

    fn release_dir(&self, listing_id: &str, version: &str) -> Result<PathBuf, String> {
        Ok(self
            .plugin_dir(listing_id)?
            .join("releases")
            .join(sanitize_path_id(version)?))
    }

    fn require_endpoint(&self) -> Result<&str, String> {
        self.config
            .endpoint
            .as_deref()
            .ok_or_else(|| "MARKET_ENDPOINT_NOT_CONFIGURED".to_string())
    }

    /// Ensure a persistent Ed25519 device identity exists inside the outside-repo store.
    pub fn ensure_device_identity(&self) -> Result<(String, [u8; 32]), String> {
        let key_path = self.device_key_path();
        let kp = if key_path.is_file() {
            let pkcs8 = fs::read(&key_path).map_err(|e| format!("MARKET_DEVICE_KEY_READ: {e}"))?;
            Ed25519KeyPair::from_pkcs8(&pkcs8)
                .map_err(|_| "MARKET_DEVICE_KEY_CORRUPT".to_string())?
        } else {
            let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
                .map_err(|_| "MARKET_DEVICE_KEY_GEN_FAILED".to_string())?;
            atomic_write_bytes(&key_path, pkcs8.as_ref(), true)?;
            Ed25519KeyPair::from_pkcs8(pkcs8.as_ref())
                .map_err(|_| "MARKET_DEVICE_KEY_PARSE_FAILED".to_string())?
        };
        let pub_bytes = kp.public_key().as_ref();
        let pub_hex = encode_hex_lower(pub_bytes);
        let sha: [u8; 32] = Sha256::digest(pub_bytes).into();
        Ok((pub_hex, sha))
    }

    pub fn load_session(&self) -> Option<LocalMarketplaceSession> {
        let bytes = fs::read(self.session_path()).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    pub fn load_policy_state(&self) -> LocalPolicyState {
        fs::read(self.policy_state_path())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn save_policy_state(&self, state: &LocalPolicyState) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(state)
            .map_err(|e| format!("MARKET_POLICY_SERIALIZE: {e}"))?;
        atomic_write_bytes(&self.policy_state_path(), &bytes, true)
    }

    pub fn load_installed_plugins(&self) -> Vec<InstalledPluginState> {
        let mut out = Vec::new();
        let Ok(entries) = fs::read_dir(self.plugins_dir()) else {
            return out;
        };
        for entry in entries.flatten() {
            let st_path = entry.path().join("state.json");
            if let Ok(bytes) = fs::read(&st_path)
                && let Ok(state) = serde_json::from_slice::<InstalledPluginState>(&bytes)
            {
                out.push(state);
            }
        }
        out.sort_by(|a, b| a.listing_id.cmp(&b.listing_id));
        out
    }

    pub fn load_installed_plugin(&self, listing_id: &str) -> Option<InstalledPluginState> {
        let path = self.plugin_state_path(listing_id).ok()?;
        let bytes = fs::read(path).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    // ------------------------------------------------------------------------
    // Public Operations (12 CLI / RPC commands)
    // ------------------------------------------------------------------------

    /// `marketplace.search`
    pub fn search(
        &self,
        query: Option<&str>,
        carrier: Option<&str>,
        limit: usize,
    ) -> Result<CatalogSearchResponse, String> {
        let ep = self.require_endpoint()?;
        let mut url = format!("{ep}/v1/marketplace/search?limit={}", limit.clamp(1, 50));
        if let Some(q) = query.filter(|s| !s.trim().is_empty()) {
            url.push_str(&format!("&q={}", url_encode_simple(q.trim())));
        }
        if let Some(c) = carrier.filter(|s| !s.trim().is_empty()) {
            url.push_str(&format!("&carrier={}", url_encode_simple(c.trim())));
        }
        let token = self.load_session().map(|s| s.access_token);
        let resp = http_request_bounded(
            "GET",
            &url,
            token.as_deref(),
            None,
            self.config.allow_loopback_http,
            DEFAULT_MAX_JSON_BYTES,
        )?;
        if resp.status != 200 {
            return Err(format!("MARKET_SEARCH_FAILED: HTTP {}", resp.status));
        }
        serde_json::from_slice(&resp.body).map_err(|e| format!("MARKET_SEARCH_PARSE: {e}"))
    }

    /// `marketplace.inspect`
    pub fn inspect(
        &self,
        listing_id: &str,
        version: Option<&str>,
    ) -> Result<CatalogInspectResponse, String> {
        let ep = self.require_endpoint()?;
        let mut url = format!(
            "{ep}/v1/marketplace/listings/{}",
            url_encode_simple(listing_id.trim())
        );
        if let Some(v) = version.filter(|s| !s.trim().is_empty()) {
            url.push_str(&format!("?version={}", url_encode_simple(v.trim())));
        }
        let token = self.load_session().map(|s| s.access_token);
        let resp = http_request_bounded(
            "GET",
            &url,
            token.as_deref(),
            None,
            self.config.allow_loopback_http,
            DEFAULT_MAX_JSON_BYTES,
        )?;
        if resp.status != 200 {
            return Err(format!("MARKET_INSPECT_FAILED: HTTP {}", resp.status));
        }
        serde_json::from_slice(&resp.body).map_err(|e| format!("MARKET_INSPECT_PARSE: {e}"))
    }

    /// `marketplace.login` (browser/device code exchange flow)
    pub fn login_start(&self) -> Result<DeviceLoginStartResponse, String> {
        let ep = self.require_endpoint()?;
        let (device_pub_hex, device_sha) = self.ensure_device_identity()?;
        let payload = serde_json::to_vec(&serde_json::json!({
            "device_public_key_hex": device_pub_hex,
            "device_key_sha256_hex": encode_hex_lower(&device_sha),
        }))
        .map_err(|e| format!("MARKET_LOGIN_ENCODE: {e}"))?;
        let resp = http_request_bounded(
            "POST",
            &format!("{ep}/v1/marketplace/auth/device/start"),
            None,
            Some(&payload),
            self.config.allow_loopback_http,
            DEFAULT_MAX_JSON_BYTES,
        )?;
        if resp.status != 200 {
            return Err(format!("MARKET_LOGIN_START_FAILED: HTTP {}", resp.status));
        }
        serde_json::from_slice(&resp.body).map_err(|e| format!("MARKET_LOGIN_START_PARSE: {e}"))
    }

    /// Complete browser/device exchange using `device_code` and persist session (`0600`).
    pub fn login_exchange(&self, device_code: &str) -> Result<LocalMarketplaceSession, String> {
        let ep = self.require_endpoint()?;
        let (device_pub_hex, device_sha) = self.ensure_device_identity()?;
        let device_sha_hex = encode_hex_lower(&device_sha);
        let payload = serde_json::to_vec(&serde_json::json!({
            "device_code": device_code.trim(),
            "device_public_key_hex": device_pub_hex,
            "device_key_sha256_hex": device_sha_hex,
        }))
        .map_err(|e| format!("MARKET_LOGIN_ENCODE: {e}"))?;
        let resp = http_request_bounded(
            "POST",
            &format!("{ep}/v1/marketplace/auth/device/exchange"),
            None,
            Some(&payload),
            self.config.allow_loopback_http,
            DEFAULT_MAX_JSON_BYTES,
        )?;
        if resp.status != 200 {
            return Err(format!(
                "MARKET_LOGIN_EXCHANGE_FAILED: HTTP {}",
                resp.status
            ));
        }
        let ex: DeviceLoginExchangeResponse = serde_json::from_slice(&resp.body)
            .map_err(|e| format!("MARKET_LOGIN_EXCHANGE_PARSE: {e}"))?;
        if ex.github_user_id == 0 || ex.access_token.trim().is_empty() {
            return Err("MARKET_LOGIN_INVALID_SESSION_RESPONSE".to_string());
        }
        let session = LocalMarketplaceSession {
            github_user_id: ex.github_user_id,
            github_login: ex.github_login,
            access_token: ex.access_token,
            expires_at: ex.expires_at,
            device_public_key_hex: device_pub_hex,
            device_key_sha256_hex: device_sha_hex,
        };
        let bytes = serde_json::to_vec_pretty(&session)
            .map_err(|e| format!("MARKET_SESSION_SERIALIZE: {e}"))?;
        atomic_write_bytes(&self.session_path(), &bytes, true)?;
        Ok(session)
    }

    /// `marketplace.logout` — deletes active session credentials.
    pub fn logout(&self) -> Result<bool, String> {
        let path = self.session_path();
        if path.exists() {
            fs::remove_file(&path).map_err(|e| format!("MARKET_LOGOUT_FAILED: {e}"))?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// `marketplace.library` — lists previously acquired/entitled plugins for the active account.
    pub fn library(&self) -> Result<LibraryResponse, String> {
        let ep = self.require_endpoint()?;
        let session = self.load_session().ok_or_else(|| {
            "MARKET_AUTH_REQUIRED: run `decapod marketplace login` first".to_string()
        })?;
        let resp = http_request_bounded(
            "GET",
            &format!("{ep}/v1/marketplace/library"),
            Some(&session.access_token),
            None,
            self.config.allow_loopback_http,
            DEFAULT_MAX_JSON_BYTES,
        )?;
        if resp.status != 200 {
            return Err(format!("MARKET_LIBRARY_FAILED: HTTP {}", resp.status));
        }
        let lib: LibraryResponse =
            serde_json::from_slice(&resp.body).map_err(|e| format!("MARKET_LIBRARY_PARSE: {e}"))?;
        if lib.github_user_id != session.github_user_id {
            return Err("MARKET_ACCOUNT_MISMATCH".to_string());
        }
        Ok(lib)
    }

    /// `marketplace.install` — resolves target/carrier, stages artifact with zero execution,
    /// verifies length + SHA-256 + `marketplace::admit_with_pins`, and atomically promotes.
    pub fn install(
        &self,
        listing_id: &str,
        version: Option<&str>,
        target_override: Option<&str>,
    ) -> Result<InstallOperationResult, String> {
        self.install_internal(listing_id, version, target_override, false, None)
    }

    /// `marketplace.restore` — restores previously acquired plugins onto this device
    /// without re-acquisition, verifying a fresh device-bound grant for every release.
    pub fn restore(
        &self,
        listing_id: Option<&str>,
        target_override: Option<&str>,
    ) -> Result<Vec<InstallOperationResult>, String> {
        let lib = self.library()?;
        let mut results = Vec::new();
        for entry in lib.entries {
            if let Some(filter) = listing_id
                && entry.listing_id != filter
            {
                continue;
            }
            if !entry.restorable || entry.withdrawn {
                continue;
            }
            let res = self.install_internal(
                &entry.listing_id,
                Some(&entry.version),
                target_override,
                true,
                None,
            )?;
            results.push(res);
        }
        if let Some(filter) = listing_id
            && results.is_empty()
        {
            return Err(format!(
                "MARKET_RESTORE_NOT_IN_LIBRARY: `{filter}` is not restorable for the active account"
            ));
        }
        Ok(results)
    }

    /// `marketplace.update` — stages and verifies newer releases; respects pins;
    /// on corrupt/truncated/unauthorized/revoked update, aborts staging and preserves
    /// prior admissible version untouched!
    pub fn update(
        &self,
        listing_id: Option<&str>,
        target_override: Option<&str>,
    ) -> Result<Vec<InstallOperationResult>, String> {
        let installed = self.load_installed_plugins();
        let targets: Vec<InstalledPluginState> = match listing_id {
            Some(id) => installed
                .into_iter()
                .filter(|p| p.listing_id == id)
                .collect(),
            None => installed,
        };
        if targets.is_empty() {
            return Err("MARKET_UPDATE_NO_MATCHING_PLUGIN".to_string());
        }
        let mut results = Vec::new();
        for plugin in targets {
            if let Some(ref pinned) = plugin.pinned_version {
                return Err(format!(
                    "MARKET_PLUGIN_PINNED: `{}` is pinned at `{pinned}`; unpin before updating",
                    plugin.listing_id
                ));
            }
            let res = self.install_internal(
                &plugin.listing_id,
                None,
                target_override,
                false,
                Some(plugin.active_version.clone()),
            )?;
            results.push(res);
        }
        Ok(results)
    }

    fn install_internal(
        &self,
        listing_id: &str,
        version: Option<&str>,
        target_override: Option<&str>,
        restored_from_library: bool,
        prior_version_for_update: Option<String>,
    ) -> Result<InstallOperationResult, String> {
        let ep = self.require_endpoint()?;
        let session = self.load_session().ok_or_else(|| {
            "MARKET_AUTH_REQUIRED: run `decapod marketplace login` first".to_string()
        })?;
        let now = now_unix_secs();
        if session.expires_at > 0 && now >= session.expires_at {
            return Err("MARKET_SESSION_EXPIRED".to_string());
        }

        let inspect = self.inspect(listing_id, version)?;
        let mut policy_state = self.load_policy_state();

        // Enforce monotonic policy_epoch (anti-rollback).
        if inspect.policy_epoch < policy_state.high_water_policy_epoch {
            return Err("MARKET_POLICY_EPOCH_ROLLBACK_DENIED".to_string());
        }
        if inspect.withdrawn {
            policy_state.high_water_policy_epoch = policy_state
                .high_water_policy_epoch
                .max(inspect.policy_epoch);
            policy_state
                .revoked_listings
                .insert(inspect.listing_id.clone());
            let _ = self.save_policy_state(&policy_state);
            self.mark_plugin_revoked_if_installed(&inspect.listing_id);
            return Err("MARKET_LISTING_WITHDRAWN".to_string());
        }
        for rev_digest in &inspect.revoked_digests {
            policy_state.revoked_digests.insert(rev_digest.clone());
        }
        if let Some(&prev_rev) = policy_state.listing_revisions.get(&inspect.listing_id)
            && inspect.listing_revision < prev_rev
        {
            return Err("MARKET_LISTING_REVISION_ROLLBACK_DENIED".to_string());
        }

        // Resolve target / arch / ABI / carrier cleanly.
        let selected_target = select_target_artifact(&inspect, target_override)?.clone();
        if selected_target.size == 0 || selected_target.size > self.config.max_artifact_bytes {
            return Err(format!(
                "MARKET_ARTIFACT_SIZE_OUT_OF_BOUNDS: declared size {} exceeds limit {}",
                selected_target.size, self.config.max_artifact_bytes
            ));
        }
        // Cross-check manifest carrier vs selected target immediately.
        inspect
            .manifest
            .carrier
            .validate_target_compatibility(&selected_target.target)
            .map_err(|code| code.to_string())?;

        // Generate fresh single-use 32-byte challenge.
        let challenge = generate_random_32()?;
        let challenge_hex = encode_hex_lower(&challenge);
        if policy_state.consumed_challenges.contains(&challenge_hex) {
            return Err("MARKET_CHALLENGE_REPLAY_DETECTED".to_string());
        }

        let device_sha_vec = decode_hex(&session.device_key_sha256_hex)
            .map_err(|_| "MARKET_DEVICE_KEY_INVALID".to_string())?;
        let device_sha: [u8; 32] = device_sha_vec
            .try_into()
            .map_err(|_| "MARKET_DEVICE_KEY_INVALID".to_string())?;

        let deps_vec = decode_hex(&inspect.dependencies_sha256_hex)
            .map_err(|_| "MARKET_DEPENDENCIES_DIGEST_INVALID".to_string())?;
        let dependencies_sha256: [u8; 32] = deps_vec
            .try_into()
            .map_err(|_| "MARKET_DEPENDENCIES_DIGEST_INVALID".to_string())?;

        // Request platform-signed release & account/device-bound grant proof.
        let grant_req_body = serde_json::to_vec(&serde_json::json!({
            "listing_id": inspect.listing_id,
            "version": inspect.version,
            "listing_revision": inspect.listing_revision,
            "target": selected_target.target,
            "host_api": self.config.host_api,
            "device_key_sha256_hex": session.device_key_sha256_hex,
            "challenge_hex": challenge_hex,
            "operation": "install",
            "restore": restored_from_library,
        }))
        .map_err(|e| format!("MARKET_GRANT_REQ_ENCODE: {e}"))?;
        let grant_resp_raw = http_request_bounded(
            "POST",
            &format!("{ep}/v1/marketplace/grants"),
            Some(&session.access_token),
            Some(&grant_req_body),
            self.config.allow_loopback_http,
            DEFAULT_MAX_JSON_BYTES,
        )?;
        if grant_resp_raw.status == 401 || grant_resp_raw.status == 403 {
            let parsed: Option<GrantAcquireResponse> =
                serde_json::from_slice(&grant_resp_raw.body).ok();
            let code = parsed
                .as_ref()
                .and_then(|p| p.reason_code.clone())
                .unwrap_or_else(|| "authorization_required".to_string());
            let action = parsed
                .as_ref()
                .and_then(|p| p.action_url.clone())
                .map(|u| format!(" (action_url={u})"))
                .unwrap_or_default();
            return Err(format!("MARKET_AUTHORIZATION_DENIED:{code}{action}"));
        }
        if grant_resp_raw.status != 200 {
            return Err(format!(
                "MARKET_GRANT_REQUEST_FAILED: HTTP {}",
                grant_resp_raw.status
            ));
        }
        let grant_resp: GrantAcquireResponse = serde_json::from_slice(&grant_resp_raw.body)
            .map_err(|e| format!("MARKET_GRANT_PARSE: {e}"))?;
        if grant_resp.status != "authorized" {
            let code = grant_resp
                .reason_code
                .unwrap_or_else(|| "authorization_required".to_string());
            return Err(format!("MARKET_AUTHORIZATION_DENIED:{code}"));
        }

        // Bounded staging transfer (ZERO code execution; non-executable file!).
        let tx_id = format!("tx-{}-{}", std::process::id(), &challenge_hex[..12]);
        let tx_stage_dir = self.staging_dir().join(&tx_id);
        fs::create_dir_all(&tx_stage_dir).map_err(|e| format!("MARKET_STAGE_MKDIR: {e}"))?;

        let stage_res = (|| -> Result<InstallOperationResult, String> {
            let dl_url = if selected_target.download_url.starts_with('/') {
                format!("{ep}{}", selected_target.download_url)
            } else {
                selected_target.download_url.clone()
            };
            let dl = http_request_bounded(
                "GET",
                &dl_url,
                Some(&session.access_token),
                None,
                self.config.allow_loopback_http,
                self.config.max_artifact_bytes as usize,
            )?;
            if dl.status != 200 {
                return Err(format!("MARKET_DOWNLOAD_FAILED: HTTP {}", dl.status));
            }
            let staged_path = tx_stage_dir.join("artifact.bin");
            atomic_write_bytes(&staged_path, &dl.body, true)?;

            // Exact byte length check BEFORE cryptographic admission.
            if dl.body.len() as u64 != selected_target.size {
                return Err(format!(
                    "MARKET_STAGED_LENGTH_MISMATCH: expected {} bytes, downloaded {}",
                    selected_target.size,
                    dl.body.len()
                ));
            }
            // Exact SHA-256 check BEFORE cryptographic admission.
            let actual_sha = encode_hex_lower(&Sha256::digest(&dl.body));
            if actual_sha != selected_target.artifact_sha256
                || actual_sha != inspect.manifest.artifact_sha256
            {
                return Err("MARKET_STAGED_SHA256_MISMATCH".to_string());
            }

            let release_sig_vec = decode_hex(
                grant_resp
                    .release_signature_hex
                    .as_deref()
                    .ok_or_else(|| "MARKET_RELEASE_SIGNATURE_MISSING".to_string())?,
            )
            .map_err(|_| "MARKET_RELEASE_SIGNATURE".to_string())?;
            let grant_sig_vec = decode_hex(
                grant_resp
                    .grant_signature_hex
                    .as_deref()
                    .ok_or_else(|| "MARKET_GRANT_SIGNATURE_MISSING".to_string())?,
            )
            .map_err(|_| "MARKET_GRANT_SIGNATURE".to_string())?;
            let proof = Proof {
                release_signature: release_sig_vec
                    .try_into()
                    .map_err(|_| "MARKET_RELEASE_SIGNATURE".to_string())?,
                grant_signature: grant_sig_vec
                    .try_into()
                    .map_err(|_| "MARKET_GRANT_SIGNATURE".to_string())?,
                issued_at: grant_resp.issued_at,
                expires_at: grant_resp.expires_at,
            };

            let manifest_digest = inspect.manifest.manifest_digest_sha256()?;
            let effective_epoch = grant_resp.policy_epoch.max(inspect.policy_epoch);
            let effective_policy_exp = if grant_resp.policy_expires_at > 0 {
                grant_resp.policy_expires_at
            } else {
                inspect.policy_expires_at
            };
            let req = Request {
                listing_revision: inspect.listing_revision,
                publisher_id: &inspect.publisher_id,
                host_api: &self.config.host_api,
                dependencies_sha256,
                active_listing: Some(&inspect.listing_id),
                selected_manifest_sha256: &manifest_digest,
                target: &selected_target.target,
                policy_epoch: effective_epoch,
                policy_expires_at: effective_policy_exp,
                now,
                github_user_id: session.github_user_id,
                device_key_sha256: device_sha,
                challenge,
                operation: Operation::Install,
            };

            let mut policy = AdmissionPolicy {
                min_policy_epoch: policy_state.high_water_policy_epoch,
                revoked_release_digests: policy_state.revoked_digests.clone(),
                revoked_listings: policy_state.revoked_listings.clone(),
                expected_github_user_id: Some(session.github_user_id),
                ..AdmissionPolicy::default()
            };
            if !policy
                .supported_host_apis
                .iter()
                .any(|a| a == &self.config.host_api)
            {
                policy
                    .supported_host_apis
                    .push(self.config.host_api.clone());
            }

            // Runtime admission check (fails closed if trust roots unprovisioned!).
            let decision = match self.config.pins.as_ref() {
                Some(pins) => marketplace::admit_with_pins(
                    pins,
                    &req,
                    &inspect.manifest,
                    &dl.body,
                    &proof,
                    &policy,
                ),
                None => marketplace::admit(&req, &inspect.manifest, &dl.body, &proof, &policy),
            };
            if !decision.admitted {
                return Err(format!(
                    "MARKET_ADMISSION_DENIED:{}:{}",
                    decision.reason_code, decision.detail
                ));
            }

            // Consume single-use challenge & advance monotonic watermarks.
            policy_state
                .consumed_challenges
                .insert(challenge_hex.clone());
            policy_state.high_water_policy_epoch =
                policy_state.high_water_policy_epoch.max(effective_epoch);
            policy_state
                .listing_revisions
                .insert(inspect.listing_id.clone(), inspect.listing_revision);
            self.save_policy_state(&policy_state)?;

            // Atomic promotion into versioned release directory outside repo & sidecar.
            let rel_dir = self.release_dir(&inspect.listing_id, &inspect.version)?;
            fs::create_dir_all(&rel_dir).map_err(|e| format!("MARKET_PROMOTE_MKDIR: {e}"))?;
            let final_bin = rel_dir.join("artifact.bin");
            atomic_write_bytes(&final_bin, &dl.body, true)?;
            let manifest_bytes = serde_json::to_vec_pretty(&inspect.manifest)
                .map_err(|e| format!("MARKET_MANIFEST_SERIALIZE: {e}"))?;
            atomic_write_bytes(&rel_dir.join("manifest.json"), &manifest_bytes, true)?;

            // Persist independent append-only offline receipt.
            let receipt_id = format!(
                "rcpt-{}-{}",
                sanitize_path_id(&inspect.listing_id)?,
                &encode_hex_lower(&Sha256::digest(format!(
                    "{}:{}:{}:{}",
                    inspect.listing_id, inspect.version, actual_sha, challenge_hex
                )))[..16]
            );
            let mut receipt = OfflineInstallReceipt {
                schema: MARKETPLACE_RECEIPT_SCHEMA.to_string(),
                receipt_id: receipt_id.clone(),
                recorded_at: now,
                listing_id: inspect.listing_id.clone(),
                extension_id: inspect.extension_id.clone(),
                publisher_id: inspect.publisher_id.clone(),
                version: inspect.version.clone(),
                listing_revision: inspect.listing_revision,
                target: selected_target.target.clone(),
                carrier: inspect.manifest.carrier.kind_str().to_string(),
                artifact_size: selected_target.size,
                artifact_sha256: actual_sha.clone(),
                manifest_digest_sha256: manifest_digest.clone(),
                github_user_id: session.github_user_id,
                device_key_sha256_hex: session.device_key_sha256_hex.clone(),
                policy_epoch: effective_epoch,
                decision: decision.clone(),
                receipt_digest_sha256: String::new(),
            };
            receipt.receipt_digest_sha256 = compute_receipt_digest(&receipt)?;
            let receipt_bytes = serde_json::to_vec_pretty(&receipt)
                .map_err(|e| format!("MARKET_RECEIPT_SERIALIZE: {e}"))?;
            atomic_write_bytes(
                &self.receipts_dir().join(format!("{receipt_id}.json")),
                &receipt_bytes,
                true,
            )?;

            // Atomically update plugin state pointer (preserving previous_version for rollback!).
            let existing = self.load_installed_plugin(&inspect.listing_id);
            let mut versions = existing
                .as_ref()
                .map(|s| s.versions.clone())
                .unwrap_or_default();
            let previous_version = prior_version_for_update
                .or_else(|| existing.as_ref().map(|s| s.active_version.clone()))
                .filter(|prev| prev != &inspect.version);
            let pinned_version = existing.as_ref().and_then(|s| s.pinned_version.clone());

            versions.insert(
                inspect.version.clone(),
                InstalledReleaseRecord {
                    listing_id: inspect.listing_id.clone(),
                    extension_id: inspect.extension_id.clone(),
                    publisher_id: inspect.publisher_id.clone(),
                    version: inspect.version.clone(),
                    listing_revision: inspect.listing_revision,
                    target: selected_target.target.clone(),
                    carrier: inspect.manifest.carrier.kind_str().to_string(),
                    host_api: self.config.host_api.clone(),
                    size: selected_target.size,
                    artifact_sha256: actual_sha.clone(),
                    manifest_digest_sha256: manifest_digest,
                    dependencies_sha256_hex: inspect.dependencies_sha256_hex.clone(),
                    policy_epoch: effective_epoch,
                    installed_at: now,
                    installed_for_github_user_id: session.github_user_id,
                    device_key_sha256_hex: session.device_key_sha256_hex.clone(),
                    receipt_id: receipt_id.clone(),
                },
            );

            let state = InstalledPluginState {
                listing_id: inspect.listing_id.clone(),
                extension_id: inspect.extension_id.clone(),
                active_version: inspect.version.clone(),
                previous_version,
                pinned_version,
                active_listing_revision: inspect.listing_revision,
                installed_for_github_user_id: session.github_user_id,
                device_key_sha256_hex: session.device_key_sha256_hex.clone(),
                revoked: false,
                versions,
            };
            let state_bytes = serde_json::to_vec_pretty(&state)
                .map_err(|e| format!("MARKET_STATE_SERIALIZE: {e}"))?;
            atomic_write_bytes(
                &self.plugin_state_path(&inspect.listing_id)?,
                &state_bytes,
                true,
            )?;

            Ok(InstallOperationResult {
                listing_id: inspect.listing_id.clone(),
                extension_id: inspect.extension_id.clone(),
                version: inspect.version.clone(),
                target: selected_target.target.clone(),
                carrier: inspect.manifest.carrier.kind_str().to_string(),
                artifact_sha256: actual_sha,
                receipt_id,
                restored_from_library,
                decision,
                grants_readiness: false,
            })
        })();

        // Always clean up staging dir whether promotion succeeded or failed!
        let _ = fs::remove_dir_all(&tx_stage_dir);
        stage_res
    }

    fn mark_plugin_revoked_if_installed(&self, listing_id: &str) {
        if let Some(mut state) = self.load_installed_plugin(listing_id) {
            state.revoked = true;
            if let Ok(path) = self.plugin_state_path(listing_id)
                && let Ok(bytes) = serde_json::to_vec_pretty(&state)
            {
                let _ = atomic_write_bytes(&path, &bytes, true);
            }
        }
    }

    /// Verify that an already-installed plugin is admissible to run under the
    /// currently authenticated account and fresh runtime grant.
    /// Denies cross-account use after account switch!
    pub fn verify_installed_for_run(
        &self,
        listing_id: &str,
        fresh_challenge: [u8; 32],
        proof: &Proof,
        policy_epoch: u64,
        policy_expires_at: u64,
        now: u64,
    ) -> Result<MarketplaceAdmissionDecision, String> {
        let session = self
            .load_session()
            .ok_or_else(|| "MARKET_AUTH_REQUIRED".to_string())?;
        let state = self
            .load_installed_plugin(listing_id)
            .ok_or_else(|| format!("MARKET_PLUGIN_NOT_INSTALLED: `{listing_id}`"))?;
        if state.revoked {
            return Err("MARKET_RELEASE_REVOKED".to_string());
        }
        let rec = state
            .versions
            .get(&state.active_version)
            .ok_or_else(|| "MARKET_ACTIVE_RELEASE_RECORD_MISSING".to_string())?;
        if session.github_user_id != state.installed_for_github_user_id {
            return Err("MARKET_ACCOUNT_MISMATCH".to_string());
        }
        let rel_dir = self.release_dir(listing_id, &state.active_version)?;
        let manifest: ExtensionManifest = serde_json::from_slice(
            &fs::read(rel_dir.join("manifest.json"))
                .map_err(|e| format!("MARKET_MANIFEST_READ: {e}"))?,
        )
        .map_err(|e| format!("MARKET_MANIFEST_PARSE: {e}"))?;
        let artifact = fs::read(rel_dir.join("artifact.bin"))
            .map_err(|e| format!("MARKET_ARTIFACT_READ: {e}"))?;

        let device_sha: [u8; 32] = decode_hex(&session.device_key_sha256_hex)
            .map_err(|_| "MARKET_DEVICE_KEY_INVALID".to_string())?
            .try_into()
            .map_err(|_| "MARKET_DEVICE_KEY_INVALID".to_string())?;
        let deps: [u8; 32] = decode_hex(&rec.dependencies_sha256_hex)
            .map_err(|_| "MARKET_DEPENDENCIES_DIGEST_INVALID".to_string())?
            .try_into()
            .map_err(|_| "MARKET_DEPENDENCIES_DIGEST_INVALID".to_string())?;
        let policy_state = self.load_policy_state();
        let req = Request {
            listing_revision: rec.listing_revision,
            publisher_id: &rec.publisher_id,
            host_api: &rec.host_api,
            dependencies_sha256: deps,
            active_listing: Some(&rec.listing_id),
            selected_manifest_sha256: &rec.manifest_digest_sha256,
            target: &rec.target,
            policy_epoch,
            policy_expires_at,
            now,
            github_user_id: session.github_user_id,
            device_key_sha256: device_sha,
            challenge: fresh_challenge,
            operation: Operation::Run,
        };
        let policy = AdmissionPolicy {
            min_policy_epoch: policy_state.high_water_policy_epoch,
            revoked_release_digests: policy_state.revoked_digests,
            revoked_listings: policy_state.revoked_listings,
            expected_github_user_id: Some(session.github_user_id),
            ..AdmissionPolicy::default()
        };
        let decision = match self.config.pins.as_ref() {
            Some(pins) => {
                marketplace::admit_with_pins(pins, &req, &manifest, &artifact, proof, &policy)
            }
            None => marketplace::admit(&req, &manifest, &artifact, proof, &policy),
        };
        Ok(decision)
    }

    /// `marketplace.pin` — pin or unpin an installed plugin version.
    pub fn pin(
        &self,
        listing_id: &str,
        version: Option<&str>,
        unpin: bool,
    ) -> Result<InstalledPluginState, String> {
        let mut state = self
            .load_installed_plugin(listing_id)
            .ok_or_else(|| format!("MARKET_PLUGIN_NOT_INSTALLED: `{listing_id}`"))?;
        if unpin {
            state.pinned_version = None;
        } else {
            let target_ver = version
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|| state.active_version.clone());
            if !state.versions.contains_key(&target_ver) {
                return Err(format!(
                    "MARKET_PIN_VERSION_NOT_INSTALLED: `{target_ver}` is not installed for `{listing_id}`"
                ));
            }
            state.pinned_version = Some(target_ver);
        }
        let bytes = serde_json::to_vec_pretty(&state)
            .map_err(|e| format!("MARKET_STATE_SERIALIZE: {e}"))?;
        atomic_write_bytes(&self.plugin_state_path(listing_id)?, &bytes, true)?;
        Ok(state)
    }

    /// `marketplace.rollback` — atomically switches active version back to `previous_version`
    /// after reverifying stored artifact SHA-256 and non-revoked status.
    pub fn rollback(&self, listing_id: &str) -> Result<InstalledPluginState, String> {
        let mut state = self
            .load_installed_plugin(listing_id)
            .ok_or_else(|| format!("MARKET_PLUGIN_NOT_INSTALLED: `{listing_id}`"))?;
        let prev = state.previous_version.clone().ok_or_else(|| {
            format!("MARKET_ROLLBACK_UNAVAILABLE: no previous version for `{listing_id}`")
        })?;
        let rec = state
            .versions
            .get(&prev)
            .ok_or_else(|| "MARKET_ROLLBACK_RECORD_MISSING".to_string())?
            .clone();
        let policy_state = self.load_policy_state();
        if policy_state.revoked_listings.contains(listing_id)
            || policy_state.revoked_digests.contains(&rec.artifact_sha256)
        {
            return Err("MARKET_ROLLBACK_TARGET_REVOKED".to_string());
        }
        let rel_dir = self.release_dir(listing_id, &prev)?;
        let artifact = fs::read(rel_dir.join("artifact.bin"))
            .map_err(|e| format!("MARKET_ROLLBACK_ARTIFACT_MISSING: {e}"))?;
        let actual_sha = encode_hex_lower(&Sha256::digest(&artifact));
        if actual_sha != rec.artifact_sha256 {
            return Err("MARKET_ROLLBACK_ARTIFACT_CORRUPT".to_string());
        }
        let old_active = state.active_version.clone();
        state.active_version = prev;
        state.previous_version = Some(old_active);
        state.active_listing_revision = rec.listing_revision;
        let bytes = serde_json::to_vec_pretty(&state)
            .map_err(|e| format!("MARKET_STATE_SERIALIZE: {e}"))?;
        atomic_write_bytes(&self.plugin_state_path(listing_id)?, &bytes, true)?;
        Ok(state)
    }

    /// `marketplace.remove` — deletes installed plugin binaries & state while
    /// preserving append-only offline verification receipts in `receipts/`.
    pub fn remove(&self, listing_id: &str) -> Result<bool, String> {
        let dir = self.plugin_dir(listing_id)?;
        if !dir.exists() {
            return Ok(false);
        }
        fs::remove_dir_all(&dir).map_err(|e| format!("MARKET_REMOVE_FAILED: {e}"))?;
        Ok(true)
    }

    /// `marketplace.status` — inspects local store, installed versions, pins,
    /// active session, policy high-water mark, and receipt count.
    pub fn status(&self) -> MarketplaceStatusReport {
        let session = self.load_session();
        let policy = self.load_policy_state();
        let installed = self.load_installed_plugins();
        let receipts_count = fs::read_dir(self.receipts_dir())
            .map(|rd| {
                rd.flatten()
                    .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("json"))
                    .count()
            })
            .unwrap_or(0);
        MarketplaceStatusReport {
            schema: MARKETPLACE_STATUS_SCHEMA.to_string(),
            store_root: self.config.store_root.display().to_string(),
            endpoint_configured: self.config.endpoint.is_some(),
            trust_roots_provisioned: self.config.pins.is_some(),
            authenticated_github_user_id: session.as_ref().map(|s| s.github_user_id),
            authenticated_github_login: session.as_ref().map(|s| s.github_login.clone()),
            device_key_sha256_hex: session.as_ref().map(|s| s.device_key_sha256_hex.clone()),
            high_water_policy_epoch: policy.high_water_policy_epoch,
            installed_plugins: installed,
            receipts_count,
            grants_readiness: false,
        }
    }

    /// Replay an independent offline install receipt with ZERO network access,
    /// succeeding even after `remove()` has deleted the installed binary.
    pub fn replay_offline_receipt(&self, receipt_id: &str) -> Result<ReceiptReplayReport, String> {
        replay_offline_receipt_in_store(&self.config.store_root, receipt_id)
    }
}

pub fn compute_receipt_digest(receipt: &OfflineInstallReceipt) -> Result<String, String> {
    #[derive(Serialize)]
    struct ReceiptDigestPayload<'a> {
        schema: &'a str,
        receipt_id: &'a str,
        recorded_at: u64,
        listing_id: &'a str,
        extension_id: &'a str,
        publisher_id: &'a str,
        version: &'a str,
        listing_revision: u64,
        target: &'a str,
        carrier: &'a str,
        artifact_size: u64,
        artifact_sha256: &'a str,
        manifest_digest_sha256: &'a str,
        github_user_id: u64,
        device_key_sha256_hex: &'a str,
        policy_epoch: u64,
        decision: &'a MarketplaceAdmissionDecision,
    }
    let payload = serde_json::to_vec(&ReceiptDigestPayload {
        schema: &receipt.schema,
        receipt_id: &receipt.receipt_id,
        recorded_at: receipt.recorded_at,
        listing_id: &receipt.listing_id,
        extension_id: &receipt.extension_id,
        publisher_id: &receipt.publisher_id,
        version: &receipt.version,
        listing_revision: receipt.listing_revision,
        target: &receipt.target,
        carrier: &receipt.carrier,
        artifact_size: receipt.artifact_size,
        artifact_sha256: &receipt.artifact_sha256,
        manifest_digest_sha256: &receipt.manifest_digest_sha256,
        github_user_id: receipt.github_user_id,
        device_key_sha256_hex: &receipt.device_key_sha256_hex,
        policy_epoch: receipt.policy_epoch,
        decision: &receipt.decision,
    })
    .map_err(|e| format!("MARKET_RECEIPT_DIGEST_ENCODE: {e}"))?;
    Ok(encode_hex_lower(&Sha256::digest(&payload)))
}

/// Independently replay and verify an offline install receipt in `store_root`
/// with zero network access (works even after the installed plugin is removed).
pub fn replay_offline_receipt_in_store(
    store_root: &Path,
    receipt_id: &str,
) -> Result<ReceiptReplayReport, String> {
    let safe_id = sanitize_path_id(receipt_id)?;
    let path = store_root.join("receipts").join(format!("{safe_id}.json"));
    let raw = fs::read(&path).map_err(|e| format!("MARKET_RECEIPT_NOT_FOUND: {e}"))?;
    let receipt: OfflineInstallReceipt =
        serde_json::from_slice(&raw).map_err(|e| format!("MARKET_RECEIPT_PARSE: {e}"))?;
    let expected_digest = compute_receipt_digest(&receipt)?;
    let digest_ok = receipt.receipt_digest_sha256 == expected_digest;
    let invariants_ok = receipt.schema == MARKETPLACE_RECEIPT_SCHEMA
        && receipt.decision.admitted
        && !receipt.decision.grants_readiness
        && receipt.decision.artifact_sha256 == receipt.artifact_sha256
        && receipt.decision.manifest_digest_sha256 == receipt.manifest_digest_sha256;
    let valid = digest_ok && invariants_ok;
    let plugin_dir = store_root
        .join("plugins")
        .join(sanitize_path_id(&receipt.listing_id)?);
    let binary_still_installed = plugin_dir
        .join("releases")
        .join(sanitize_path_id(&receipt.version)?)
        .join("artifact.bin")
        .is_file();
    Ok(ReceiptReplayReport {
        receipt_id: receipt.receipt_id,
        valid,
        offline_verified: true,
        binary_still_installed,
        reason: if valid {
            "offline receipt digest and embedded admission invariants verified".to_string()
        } else {
            "MARKET_RECEIPT_TAMPERED_OR_INVALID".to_string()
        },
        listing_id: receipt.listing_id,
        version: receipt.version,
        artifact_sha256: receipt.artifact_sha256,
        grants_readiness: false,
    })
}

fn select_target_artifact<'a>(
    inspect: &'a CatalogInspectResponse,
    target_override: Option<&str>,
) -> Result<&'a TargetArtifactDescriptor, String> {
    if let Some(explicit) = target_override.filter(|s| !s.trim().is_empty()) {
        return inspect
            .targets
            .iter()
            .find(|t| t.target == explicit.trim())
            .ok_or_else(|| format!("MARKET_TARGET_UNSUPPORTED: `{}`", explicit.trim()));
    }
    // Prefer portable wasm32-wasip2 when manifest carrier is WASM; otherwise host triple.
    if inspect.manifest.carrier.kind_str() == "wasm_component_wasip2"
        && let Some(wasm) = inspect.targets.iter().find(|t| t.target == "wasm32-wasip2")
    {
        return Ok(wasm);
    }
    let host_triple = current_host_target_triple();
    if let Some(native) = inspect.targets.iter().find(|t| t.target == host_triple) {
        return Ok(native);
    }
    inspect
        .targets
        .iter()
        .find(|t| t.target == "wasm32-wasip2")
        .ok_or_else(|| format!("MARKET_TARGET_UNSUPPORTED: no release for `{host_triple}`"))
}

fn url_encode_simple(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            use std::fmt::Write;
            let _ = write!(&mut out, "%{b:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_marketplace_store_inside_repo_or_sidecar() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("my-repo");
        let sidecar = tmp.path().join("my-repo.decapod");
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir_all(&sidecar).unwrap();

        assert!(
            validate_store_outside_repo_and_sidecar(
                &repo.join("plugins"),
                Some(&repo),
                Some(&sidecar)
            )
            .is_err()
        );
        assert!(
            validate_store_outside_repo_and_sidecar(
                &repo.join(".decapod/marketplace"),
                Some(&repo),
                Some(&sidecar)
            )
            .is_err()
        );
        assert!(
            validate_store_outside_repo_and_sidecar(
                &sidecar.join("plugins"),
                Some(&repo),
                Some(&sidecar)
            )
            .is_err()
        );

        let clean = tmp.path().join("xdg-data/decapod/marketplace");
        assert!(
            validate_store_outside_repo_and_sidecar(&clean, Some(&repo), Some(&sidecar)).is_ok()
        );
    }
}
