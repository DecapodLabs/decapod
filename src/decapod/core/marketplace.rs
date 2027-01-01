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
    ExtensionCarrier, ExtensionManifest, MAX_PLUGIN_RPC_PAYLOAD_BYTES,
    MarketplaceAdmissionDecision, PLUGIN_RPC_SCHEMA, PluginRpcRequest, PluginRpcResponse,
    marketplace::{self, AdmissionPolicy, Operation, PlatformPins, Proof, Request},
    validate_continuation_observe_delta_exchange, validate_extension_egress_host,
};
use crate::core::host_identity::current_host_target_triple;
use crate::core::plugin_sdk::PluginArtifactState;
use crate::core::secret_registry::detect_plaintext_secret_violation;
use fs2::FileExt;
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const MARKETPLACE_HOME_ENV: &str = "DECAPOD_MARKETPLACE_HOME";
pub const MARKETPLACE_ENDPOINT_ENV: &str = "DECAPOD_MARKETPLACE_ENDPOINT";
pub const MARKETPLACE_ALLOW_LOOPBACK_ENV: &str = "DECAPOD_MARKETPLACE_ALLOW_LOOPBACK_HTTP";
pub const MARKETPLACE_TRUST_ROOTS_FILE_ENV: &str = "DECAPOD_MARKETPLACE_TRUST_ROOTS_FILE";

pub const MARKETPLACE_RECEIPT_SCHEMA: &str = "decapod.marketplace-install-receipt.v1";
pub const PLUGIN_RUN_RECEIPT_SCHEMA: &str = "decapod.plugin-run-receipt.v1";
pub const MARKETPLACE_SYNC_SCHEMA: &str = "decapod.marketplace-sync-report.v1";
pub const MARKETPLACE_STATUS_SCHEMA: &str = "decapod.marketplace-status.v1";
pub const MARKETPLACE_CHECKOUT_OFFER_SCHEMA: &str = "decapod.checkout-offer.v1";
pub const MARKETPLACE_CHECKOUT_OPERATION_SCHEMA: &str = "decapod.checkout-operation.v1";
pub const MARKETPLACE_CHECKOUT_STATUS_SCHEMA: &str = "decapod.checkout-status.v1";
pub const MAX_HEADLESS_HANDOFF_TTL_SECS: u64 = 3600;
pub const DEFAULT_MAX_ARTIFACT_BYTES: u64 = 64 * 1024 * 1024;
pub const DEFAULT_MAX_JSON_BYTES: usize = 2 * 1024 * 1024;
const DEFAULT_HTTP_TIMEOUT_SECS: u64 = 15;
const MAX_PLUGIN_STDERR_BYTES: usize = 64 * 1024;

static TMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(1);

fn default_admitted_artifact_state() -> PluginArtifactState {
    PluginArtifactState::AdmittedInstalledRelease
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct OperatorTrustRootsFile {
    release_public_key_hex: String,
    grant_public_key_hex: String,
}

fn load_operator_trust_roots_file(
    path: &Path,
    current_repo_root: Option<&Path>,
    sidecar_root: Option<&Path>,
) -> Result<PlatformPins, String> {
    validate_store_outside_repo_and_sidecar(path, current_repo_root, sidecar_root)?;
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("MARKET_TRUST_ROOTS_FILE_READ_FAILED: {e}"))?;
    let parsed: OperatorTrustRootsFile =
        serde_json::from_str(&raw).map_err(|e| format!("MARKET_TRUST_ROOTS_FILE_INVALID: {e}"))?;
    let rel_vec = decode_hex(parsed.release_public_key_hex.trim())
        .map_err(|_| "MARKET_INVALID_PINS".to_string())?;
    let grant_vec = decode_hex(parsed.grant_public_key_hex.trim())
        .map_err(|_| "MARKET_INVALID_PINS".to_string())?;
    let release: [u8; 32] = rel_vec
        .try_into()
        .map_err(|_| "MARKET_INVALID_PINS".to_string())?;
    let grant: [u8; 32] = grant_vec
        .try_into()
        .map_err(|_| "MARKET_INVALID_PINS".to_string())?;
    if release == [0u8; 32] || grant == [0u8; 32] || release == grant {
        return Err("MARKET_INVALID_PINS".to_string());
    }
    Ok(PlatformPins { release, grant })
}

/// Runtime configuration for `MarketplaceClient`.
#[derive(Clone)]
pub struct MarketplaceConfig {
    pub store_root: PathBuf,
    pub endpoint: Option<String>,
    pub allow_loopback_http: bool,
    pub max_artifact_bytes: u64,
    pub host_api: String,
    pub pins: Option<PlatformPins>,
    /// Optional clock override for deterministic time-at-admission tests.
    pub clock: Option<Arc<dyn Fn() -> u64 + Send + Sync>>,
}

impl std::fmt::Debug for MarketplaceConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MarketplaceConfig")
            .field("store_root", &self.store_root)
            .field("endpoint", &self.endpoint)
            .field("allow_loopback_http", &self.allow_loopback_http)
            .field("max_artifact_bytes", &self.max_artifact_bytes)
            .field("host_api", &self.host_api)
            .field("pins_provisioned", &self.pins.is_some())
            .field("custom_clock", &self.clock.is_some())
            .finish()
    }
}

impl MarketplaceConfig {
    /// Build default production config from environment variables.
    /// Production trust roots come strictly from `marketplace::platform_pins()`
    /// (unprovisioned `None` by default -> `MARKET_ROOTS_UNPROVISIONED`).
    /// An operator or clean-client verifier harness may optionally supply an
    /// explicit out-of-repo verifier file via `DECAPOD_MARKETPLACE_TRUST_ROOTS_FILE`
    /// (NEVER read from CLI flags, manifests, repo files, or server responses).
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
        let pins = if let Ok(roots_path) = std::env::var(MARKETPLACE_TRUST_ROOTS_FILE_ENV)
            && !roots_path.trim().is_empty()
        {
            Some(load_operator_trust_roots_file(
                Path::new(roots_path.trim()),
                current_repo_root,
                sidecar_root,
            )?)
        } else {
            marketplace::platform_pins()
        };
        Ok(Self {
            store_root,
            endpoint,
            allow_loopback_http,
            max_artifact_bytes: DEFAULT_MAX_ARTIFACT_BYTES,
            host_api: "v1".to_string(),
            pins,
            clock: None,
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
            clock: None,
        })
    }

    /// Attach a custom clock source (used by deterministic time-at-admission tests).
    pub fn with_clock(mut self, clock: Arc<dyn Fn() -> u64 + Send + Sync>) -> Self {
        self.clock = Some(clock);
        self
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
    #[serde(default)]
    pub held: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogSearchResponse {
    pub listings: Vec<CatalogListingSummary>,
    pub policy_epoch: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetResourceDescriptor {
    pub path: String,
    pub size: u64,
    pub sha256: String,
    pub download_url: String,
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resources: Vec<TargetResourceDescriptor>,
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
    pub held: bool,
    #[serde(default)]
    pub quarantined: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_reason: Option<String>,
    #[serde(default)]
    pub held_releases: Vec<String>,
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
    #[serde(default)]
    pub held: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_reason: Option<String>,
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
    #[serde(default)]
    pub held: bool,
    #[serde(default)]
    pub quarantined: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_reason: Option<String>,
    #[serde(default)]
    pub held_releases: Vec<String>,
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
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub resource_digests: BTreeMap<String, String>,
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
    #[serde(default)]
    pub held: bool,
    #[serde(default)]
    pub held_versions: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_reason: Option<String>,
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
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub resource_digests: BTreeMap<String, String>,
    pub github_user_id: u64,
    pub device_key_sha256_hex: String,
    pub policy_epoch: u64,
    #[serde(default = "default_admitted_artifact_state")]
    pub artifact_state: PluginArtifactState,
    pub decision: MarketplaceAdmissionDecision,
    pub receipt_digest_sha256: String,
}

/// Explicit honest disclosure of air-gapped / offline exposure limits.
/// Decapod NEVER claims instant recall of already-delivered bytes while air-gapped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfflineExposureDisclosure {
    pub instant_airgapped_recall_possible: bool,
    pub online_grant_required_for_execution: bool,
    pub local_cached_policy_epoch: u64,
    pub disclosure: String,
}

impl OfflineExposureDisclosure {
    pub fn for_policy_epoch(policy_epoch: u64) -> Self {
        Self {
            instant_airgapped_recall_possible: false,
            online_grant_required_for_execution: true,
            local_cached_policy_epoch: policy_epoch,
            disclosure: "Offline or air-gapped devices cannot receive remote emergency holds or revocations until reconnected; Decapod never claims instant recall of already-delivered bytes while air-gapped, and enforces fail-closed online grant admission plus pre-delivery hold/refund re-verification on every live execution.".to_string(),
        }
    }
}

impl Default for OfflineExposureDisclosure {
    fn default() -> Self {
        Self::for_policy_epoch(0)
    }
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
    /// Quarantined / emergency-held releases keyed as `<listing_id>@<version>` or `<listing_id>`.
    #[serde(default)]
    pub held_releases: BTreeSet<String>,
    /// Exact artifact or manifest SHA-256 digests subject to an emergency security hold.
    #[serde(default)]
    pub held_digests: BTreeSet<String>,
    #[serde(default)]
    pub hold_reasons: BTreeMap<String, String>,
    #[serde(default)]
    pub consumed_challenges: BTreeSet<String>,
}

impl LocalPolicyState {
    pub fn release_key(listing_id: &str, version: &str) -> String {
        format!("{listing_id}@{version}")
    }

    pub fn is_release_held(
        &self,
        listing_id: &str,
        version: &str,
        artifact_sha256: Option<&str>,
        manifest_digest_sha256: Option<&str>,
    ) -> bool {
        let rel_key = Self::release_key(listing_id, version);
        let wild_key = format!("{listing_id}@*");
        if self.held_releases.contains(&rel_key)
            || self.held_releases.contains(&wild_key)
            || self.held_releases.contains(listing_id)
        {
            return true;
        }
        if let Some(sha) = artifact_sha256
            && self.held_digests.contains(sha)
        {
            return true;
        }
        if let Some(md) = manifest_digest_sha256
            && self.held_digests.contains(md)
        {
            return true;
        }
        false
    }

    pub fn record_hold(
        &mut self,
        listing_id: &str,
        version: Option<&str>,
        artifact_sha256: Option<&str>,
        manifest_digest_sha256: Option<&str>,
        reason: Option<&str>,
    ) {
        let key = match version.filter(|v| !v.trim().is_empty()) {
            Some(v) => Self::release_key(listing_id, v.trim()),
            None => listing_id.to_string(),
        };
        self.held_releases.insert(key.clone());
        if let Some(r) = reason.filter(|s| !s.trim().is_empty()) {
            self.hold_reasons.insert(key, r.trim().to_string());
        }
        if let Some(sha) = artifact_sha256.filter(|s| !s.trim().is_empty()) {
            self.held_digests.insert(sha.trim().to_string());
            self.revoked_digests.insert(sha.trim().to_string());
        }
        if let Some(md) = manifest_digest_sha256.filter(|s| !s.trim().is_empty()) {
            self.held_digests.insert(md.trim().to_string());
            self.revoked_digests.insert(md.trim().to_string());
        }
    }
}

fn reason_indicates_hold(code: &str) -> bool {
    let lower = code.to_ascii_lowercase();
    lower.contains("hold") || lower.contains("held") || lower.contains("quarantin")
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
    #[serde(default)]
    pub held_releases_count: usize,
    #[serde(default)]
    pub held_digests_count: usize,
    pub installed_plugins: Vec<InstalledPluginState>,
    pub receipts_count: usize,
    #[serde(default)]
    pub run_receipts_count: usize,
    #[serde(default)]
    pub offline_exposure_disclosure: OfflineExposureDisclosure,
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
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub resource_digests: BTreeMap<String, String>,
    pub receipt_id: String,
    pub restored_from_library: bool,
    #[serde(default)]
    pub deduplicated: bool,
    #[serde(default = "default_admitted_artifact_state")]
    pub artifact_state: PluginArtifactState,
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

/// Independent append-only offline run receipt (`decapod.plugin-run-receipt.v1`, `#2816`).
/// Persisted outside plugin installation directories so verification succeeds
/// completely offline after plugin uninstall or revocation with zero execution,
/// zero network access, and zero state mutation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfflinePluginRunReceipt {
    pub schema: String,
    pub receipt_id: String,
    pub recorded_at: u64,
    pub listing_id: String,
    pub extension_id: String,
    pub version: String,
    pub target: String,
    pub carrier: String,
    pub artifact_sha256: String,
    pub launched_bytes_sha256: String,
    pub manifest_digest_sha256: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub resource_digests: BTreeMap<String, String>,
    pub worktree_path: String,
    pub method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<String>,
    pub request_digest_sha256: String,
    pub response_digest_sha256: String,
    pub github_user_id: u64,
    pub device_key_sha256_hex: String,
    pub policy_epoch: u64,
    pub artifact_state: PluginArtifactState,
    pub admission_decision: MarketplaceAdmissionDecision,
    pub post_exec_verified: bool,
    pub env_scrubbed: bool,
    pub egress_denied: bool,
    pub grants_readiness: bool,
    pub receipt_digest_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunReceiptVerificationReport {
    pub receipt_id: String,
    pub receipt_kind: String,
    pub valid: bool,
    pub offline_verified: bool,
    pub binary_still_installed: bool,
    pub plugin_currently_revoked: bool,
    #[serde(default)]
    pub plugin_currently_held: bool,
    /// Unconditional invariant: a prior completed receipt NEVER satisfies a subsequent
    /// or interrupted run.
    #[serde(default)]
    pub satisfies_other_runs: bool,
    pub executions_performed: usize,
    pub network_calls: usize,
    pub mutated_state: bool,
    pub reason: String,
    pub listing_id: String,
    pub version: String,
    pub artifact_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launched_bytes_sha256: Option<String>,
    pub artifact_state: PluginArtifactState,
    #[serde(default)]
    pub offline_exposure_disclosure: OfflineExposureDisclosure,
    pub grants_readiness: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginRunOutcome {
    pub schema: String,
    pub listing_id: String,
    pub extension_id: String,
    pub version: String,
    pub target: String,
    pub worktree_path: String,
    pub method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<String>,
    pub artifact_sha256: String,
    pub launched_bytes_sha256: String,
    pub receipt_id: String,
    pub artifact_state: PluginArtifactState,
    pub elapsed_ms: u64,
    pub response: PluginRpcResponse,
    pub grants_readiness: bool,
}

#[derive(Clone)]
pub struct PluginRunOptions {
    pub worktree_path: PathBuf,
    pub method: String,
    pub params: serde_json::Value,
    pub operation: Option<String>,
    pub timeout_ms: Option<u64>,
    pub cancel: Option<Arc<AtomicBool>>,
    /// Deterministic synchronization hook invoked immediately after spawning
    /// the verified child process (used by mid-run refund / concurrent update
    /// tests without timing flakiness).
    pub on_after_spawn: Option<Arc<dyn Fn() + Send + Sync>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectPluginSyncSpec {
    #[serde(default)]
    pub enabled: Vec<String>,
    #[serde(default)]
    pub pins: BTreeMap<String, String>,
    #[serde(default)]
    pub provider_overrides: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginSyncEntryReport {
    pub listing_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_version: Option<String>,
    pub status: String,
    pub downloaded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt_id: Option<String>,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketplaceSyncReport {
    pub schema: String,
    pub synced_ok: bool,
    pub downloads_performed: usize,
    pub project_config_mutated: bool,
    pub user_config_mutated: bool,
    pub purchases_initiated: usize,
    pub provider_overrides: BTreeMap<String, String>,
    pub entries: Vec<PluginSyncEntryReport>,
    pub state_digest_sha256: String,
    pub grants_readiness: bool,
}

// ============================================================================
// Agent-Initiated Authenticated Checkout & Durable Recovery Data Models
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckoutItemKind {
    Pro,
    PaidPlugin,
    ServiceQuote,
}

impl CheckoutItemKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pro => "pro",
            Self::PaidPlugin => "paid_plugin",
            Self::ServiceQuote => "service_quote",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "pro" => Ok(Self::Pro),
            "paid_plugin" | "paid-plugin" | "plugin" => Ok(Self::PaidPlugin),
            "service_quote" | "service-quote" | "service" => Ok(Self::ServiceQuote),
            other => Err(format!(
                "CHECKOUT_INVALID_ITEM_KIND: expected `pro`, `paid_plugin`, or `service_quote`, got `{other}`"
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckoutOfferRequest {
    pub item_kind: CheckoutItemKind,
    pub item_id: String,
    pub scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_seat_quantity: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckoutDiscount {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount_minor: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent_off: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckoutTaxDisclosure {
    pub determination: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_tax_minor: Option<i64>,
    #[serde(default)]
    pub tax_included: bool,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckoutQuoteApprovalState {
    NotApplicable,
    QualificationRequired,
    Approved,
    Expired,
    Revoked,
}

fn default_checkout_offer_schema() -> String {
    MARKETPLACE_CHECKOUT_OFFER_SCHEMA.to_string()
}

fn default_quote_approval_state() -> CheckoutQuoteApprovalState {
    CheckoutQuoteApprovalState::NotApplicable
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckoutOffer {
    #[serde(default = "default_checkout_offer_schema")]
    pub schema_version: String,
    pub offer_id: String,
    pub principal_user_id: u64,
    pub principal_login: String,
    pub item_kind: CheckoutItemKind,
    pub item_id: String,
    pub item_title: String,
    pub scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_seat_quantity: Option<u32>,
    pub currency: String,
    pub amount_minor: u64,
    pub recurrence: String,
    #[serde(default)]
    pub discounts: Vec<CheckoutDiscount>,
    pub tax_disclosure: CheckoutTaxDisclosure,
    #[serde(default = "default_quote_approval_state")]
    pub quote_state: CheckoutQuoteApprovalState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote_issuer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engagement_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invoice_id: Option<String>,
    pub expires_at: u64,
    #[serde(default)]
    pub offer_digest: String,
}

impl CheckoutOffer {
    /// Deterministic SHA-256 digest over principal, item, scope, seat quantity,
    /// pricing, recurrence, discounts, tax disclosure, and quote identity.
    pub fn compute_digest(&self) -> String {
        let canonical = serde_json::json!({
            "offer_id": self.offer_id,
            "principal_user_id": self.principal_user_id,
            "item_kind": self.item_kind.as_str(),
            "item_id": self.item_id,
            "scope": self.scope,
            "repository_seat_quantity": self.repository_seat_quantity,
            "currency": self.currency.to_ascii_uppercase(),
            "amount_minor": self.amount_minor,
            "recurrence": self.recurrence,
            "discounts": self.discounts,
            "tax_disclosure": self.tax_disclosure,
            "quote_state": self.quote_state,
            "engagement_id": self.engagement_id,
            "invoice_id": self.invoice_id,
        });
        let bytes = serde_json::to_vec(&canonical).unwrap_or_default();
        encode_hex_lower(&Sha256::digest(&bytes))
    }

    /// Render a human-readable confirmation disclosure covering item, scope,
    /// seat quantities, currency, amount, recurrence, discounts, and tax
    /// determination.
    pub fn render_confirmation_prompt(&self) -> String {
        let seats_line = match self.repository_seat_quantity {
            Some(seats) => format!("\nRepository seats: {seats}"),
            None => String::new(),
        };
        let discounts_line = if self.discounts.is_empty() {
            "none".to_string()
        } else {
            self.discounts
                .iter()
                .map(|d| match (&d.code, d.percent_off, d.amount_minor) {
                    (Some(code), Some(pct), _) => format!("{} ({code}, {pct}% off)", d.label),
                    (Some(code), None, Some(amt)) => {
                        format!("{} ({code}, {amt} minor off)", d.label)
                    }
                    (_, Some(pct), _) => format!("{} ({pct}% off)", d.label),
                    (_, None, Some(amt)) => format!("{} ({amt} minor off)", d.label),
                    _ => d.label.clone(),
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        format!(
            "Purchase Offer Confirmation ({})\nPrincipal: {} (uid={})\nItem: {} [{}]\nScope: {}{}\nAmount: {} {} ({})\nDiscounts: {}\nTax determination: {} ({})\nOffer digest: {}\nConfirm explicitly to initiate checkout; declining or remaining silent creates zero checkout and zero purchase.",
            self.offer_id,
            self.principal_login,
            self.principal_user_id,
            self.item_title,
            self.item_kind.as_str(),
            self.scope,
            seats_line,
            self.amount_minor,
            self.currency.to_ascii_uppercase(),
            self.recurrence,
            discounts_line,
            self.tax_disclosure.determination,
            self.tax_disclosure.note,
            self.offer_digest,
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HumanConfirmationDecision {
    Confirmed {
        confirmed_offer_id: String,
        confirmed_offer_digest: String,
        confirmed_principal_user_id: u64,
        confirmed_amount_minor: u64,
        confirmed_currency: String,
    },
    Declined,
    Silence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckoutOperationState {
    PendingPayment,
    Paid,
    Cancelled,
    Expired,
    Failed,
    QualificationRequired,
}

/// Locally persisted opaque checkout operation reference stored strictly outside
/// the source repository and `.decapod` sidecar (`0600`).
///
/// Security invariant: NEVER persists payment card details, auth bearer tokens,
/// or hosted Checkout bearer continuation URLs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalCheckoutOperationRecord {
    pub schema_version: String,
    pub operation_ref: String,
    pub idempotency_key: String,
    pub principal_user_id: u64,
    pub item_kind: CheckoutItemKind,
    pub item_id: String,
    pub scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_seat_quantity: Option<u32>,
    pub offer_id: String,
    pub offer_digest: String,
    pub currency: String,
    pub amount_minor: u64,
    pub recurrence: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engagement_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invoice_id: Option<String>,
    pub last_status: CheckoutOperationState,
    pub created_at: u64,
    pub updated_at: u64,
}

/// Telemetry- and model-context-safe summary of a checkout handoff.
/// Explicitly omits continuation bearer URLs, auth tokens, and card data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckoutHandoffTelemetrySummary {
    pub schema_version: String,
    pub operation_ref: String,
    pub idempotency_key: String,
    pub item_kind: CheckoutItemKind,
    pub item_id: String,
    pub scope: String,
    pub status: CheckoutOperationState,
    pub resumed_existing_operation: bool,
    pub headless: bool,
    pub handoff_expires_at: u64,
    pub continuation_url_redacted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum CheckoutInitiationOutcome {
    NotInitiated {
        reason: String,
        checkout_created: bool,
        purchase_created: bool,
    },
    QualificationRequired {
        quote_state: CheckoutQuoteApprovalState,
        checkout_created: bool,
        purchase_created: bool,
        message: String,
    },
    HandoffReady {
        schema_version: String,
        operation_ref: String,
        idempotency_key: String,
        principal_user_id: u64,
        item_kind: CheckoutItemKind,
        item_id: String,
        scope: String,
        status: CheckoutOperationState,
        resumed_existing_operation: bool,
        headless: bool,
        handoff_mode: String,
        handoff_expires_at: u64,
        /// Ephemeral human-only continuation URL; never persisted locally or emitted to telemetry.
        human_handoff_url: String,
        telemetry_summary: Box<CheckoutHandoffTelemetrySummary>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct CheckoutOperationStartResponse {
    pub operation_ref: String,
    pub principal_user_id: u64,
    pub status: CheckoutOperationState,
    pub continuation_url: String,
    pub handoff_expires_at: u64,
    #[serde(default)]
    pub resumed_existing_operation: bool,
    #[serde(default)]
    pub quote_issuer: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProAllocationEvidence {
    pub plan_tier: String,
    pub allocated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization_id: Option<String>,
    pub scope: String,
    pub repository_seat_quantity: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaidPluginEntitlementEvidence {
    pub listing_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub restorable: bool,
    pub project_activated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServicePaymentEvidence {
    pub engagement_id: String,
    pub invoice_id: String,
    pub quote_id: String,
    pub quote_approved: bool,
    pub paid: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct CheckoutOperationStatusWire {
    pub operation_ref: String,
    #[serde(default)]
    pub idempotency_key: Option<String>,
    pub principal_user_id: u64,
    pub item_kind: CheckoutItemKind,
    pub item_id: String,
    pub scope: String,
    pub status: CheckoutOperationState,
    #[serde(default)]
    pub provider_verified: bool,
    #[serde(default)]
    pub verification_source: String,
    #[serde(default)]
    pub pro_allocation: Option<ProAllocationEvidence>,
    #[serde(default)]
    pub plugin_entitlement: Option<PaidPluginEntitlementEvidence>,
    #[serde(default)]
    pub service_payment: Option<ServicePaymentEvidence>,
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckoutStatusReport {
    pub schema_version: String,
    pub operation_ref: String,
    pub idempotency_key: Option<String>,
    pub principal_user_id: u64,
    pub item_kind: CheckoutItemKind,
    pub item_id: String,
    pub scope: String,
    pub status: CheckoutOperationState,
    pub provider_verified: bool,
    pub verification_source: String,
    pub verified_complete: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pro_allocation: Option<ProAllocationEvidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_entitlement: Option<PaidPluginEntitlementEvidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_payment: Option<ServicePaymentEvidence>,
    pub message: String,
}

fn is_device_token_issuer(issuer: Option<&str>) -> bool {
    let Some(raw) = issuer else {
        return false;
    };
    let lower = raw.trim().to_ascii_lowercase();
    lower.contains("device_token")
        || lower.contains("device-token")
        || lower == "device"
        || lower == "device_key"
        || lower == "cli_device"
}

fn compute_checkout_idempotency_key(
    principal_user_id: u64,
    offer: &CheckoutOffer,
    offer_digest: &str,
) -> String {
    let payload = serde_json::json!({
        "v": 1,
        "principal_user_id": principal_user_id,
        "item_kind": offer.item_kind.as_str(),
        "item_id": offer.item_id,
        "scope": offer.scope,
        "offer_id": offer.offer_id,
        "offer_digest": offer_digest,
    });
    let bytes = serde_json::to_vec(&payload).unwrap_or_default();
    format!("chk_{}", encode_hex_lower(&Sha256::digest(&bytes)))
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
    let seq = TMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!(
        "tmp-{}-{}-{}",
        std::process::id(),
        now_unix_secs(),
        seq
    ));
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

fn sanitize_relative_resource_path(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
    {
        return Err(format!("MARKET_RESOURCE_PATH_INVALID: `{raw}`"));
    }
    let mut out = PathBuf::new();
    for comp in Path::new(trimmed).components() {
        match comp {
            std::path::Component::Normal(seg) => out.push(seg),
            _ => return Err(format!("MARKET_RESOURCE_PATH_TRAVERSAL: `{raw}`")),
        }
    }
    if out.as_os_str().is_empty() {
        return Err(format!("MARKET_RESOURCE_PATH_INVALID: `{raw}`"));
    }
    Ok(out)
}

fn check_cancelled(cancel: Option<&AtomicBool>) -> Result<(), String> {
    if cancel.is_some_and(|flag| flag.load(Ordering::SeqCst)) {
        return Err("MARKET_OPERATION_CANCELLED".to_string());
    }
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
    http_request_bounded_with_cancel(
        method,
        url,
        bearer_token,
        json_body,
        allow_loopback_http,
        max_response_bytes,
        None,
    )
}

pub(crate) fn http_request_bounded_with_cancel(
    method: &str,
    url: &str,
    bearer_token: Option<&str>,
    json_body: Option<&[u8]>,
    allow_loopback_http: bool,
    max_response_bytes: usize,
    cancel: Option<&AtomicBool>,
) -> Result<HttpClientResponse, String> {
    check_cancelled(cancel)?;
    let is_loopback = validate_endpoint_url(url, allow_loopback_http)?;
    if is_loopback {
        return loopback_tcp_http_request(
            method,
            url,
            bearer_token,
            json_body,
            max_response_bytes,
            cancel,
        );
    }
    https_curl_request(method, url, bearer_token, json_body, max_response_bytes)
}

fn loopback_tcp_http_request(
    method: &str,
    url: &str,
    bearer_token: Option<&str>,
    json_body: Option<&[u8]>,
    max_response_bytes: usize,
    cancel: Option<&AtomicBool>,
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
            check_cancelled(cancel)?;
            let mut stream =
                tokio::time::timeout(timeout, tokio::net::TcpStream::connect(&authority))
                    .await
                    .map_err(|_| "MARKET_HTTP_CONNECT_TIMEOUT".to_string())?
                    .map_err(|e| format!("MARKET_HTTP_CONNECT_FAILED: {e}"))?;

            let deadline = tokio::time::Instant::now() + timeout;
            tokio::time::timeout_at(deadline, async {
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
                let mut chunk = [0u8; 16 * 1024];
                loop {
                    check_cancelled(cancel)?;
                    match tokio::time::timeout(Duration::from_millis(25), stream.read(&mut chunk))
                        .await
                    {
                        Ok(Ok(0)) => break,
                        Ok(Ok(n)) => {
                            raw.extend_from_slice(&chunk[..n]);
                            if raw.len() as u64 > hard_cap {
                                return Err("MARKET_DOWNLOAD_EXCEEDS_MAX_BYTES".to_string());
                            }
                        }
                        Ok(Err(e)) => return Err(format!("MARKET_HTTP_READ_FAILED: {e}")),
                        Err(_) => {
                            if tokio::time::Instant::now() >= deadline {
                                return Err("MARKET_HTTP_IO_TIMEOUT".to_string());
                            }
                        }
                    }
                }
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

#[derive(Default)]
struct InstalledMatchExpectations<'a> {
    target: Option<&'a str>,
    artifact_sha256: Option<&'a str>,
    manifest_digest: Option<&'a str>,
    resources: Option<&'a BTreeMap<String, String>>,
}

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

    fn run_receipts_dir(&self) -> PathBuf {
        self.config.store_root.join("run-receipts")
    }

    fn locks_dir(&self) -> PathBuf {
        self.config.store_root.join("locks")
    }

    fn runtime_exec_dir(&self) -> PathBuf {
        self.config.store_root.join("runtime-exec")
    }

    fn staging_dir(&self) -> PathBuf {
        self.config.store_root.join("staging")
    }

    fn checkout_ops_dir(&self) -> PathBuf {
        self.config.store_root.join("checkout-operations")
    }

    fn checkout_op_path(&self, operation_ref: &str) -> Result<PathBuf, String> {
        Ok(self
            .checkout_ops_dir()
            .join(format!("{}.json", sanitize_path_id(operation_ref)?)))
    }

    /// List all locally persisted opaque checkout operation references.
    pub fn list_checkout_operations(&self) -> Vec<LocalCheckoutOperationRecord> {
        let mut out = Vec::new();
        let Ok(entries) = fs::read_dir(self.checkout_ops_dir()) else {
            return out;
        };
        for entry in entries.flatten() {
            if let Ok(bytes) = fs::read(entry.path())
                && let Ok(rec) = serde_json::from_slice::<LocalCheckoutOperationRecord>(&bytes)
            {
                out.push(rec);
            }
        }
        out.sort_by(|a, b| a.operation_ref.cmp(&b.operation_ref));
        out
    }

    /// Load a single locally persisted opaque checkout operation reference.
    pub fn load_checkout_operation(
        &self,
        operation_ref: &str,
    ) -> Option<LocalCheckoutOperationRecord> {
        let path = self.checkout_op_path(operation_ref).ok()?;
        let bytes = fs::read(path).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    fn save_checkout_operation(&self, rec: &LocalCheckoutOperationRecord) -> Result<(), String> {
        let path = self.checkout_op_path(&rec.operation_ref)?;
        let bytes =
            serde_json::to_vec_pretty(rec).map_err(|e| format!("CHECKOUT_OP_SERIALIZE: {e}"))?;
        atomic_write_bytes(&path, &bytes, true)
    }

    /// Request an authoritative server-issued offer for the current authenticated
    /// principal covering Pro, a paid plugin, or a payable service quote.
    pub fn request_checkout_offer(
        &self,
        req: &CheckoutOfferRequest,
    ) -> Result<CheckoutOffer, String> {
        let ep = self.require_endpoint()?;
        let session = self.load_session().ok_or_else(|| {
            "MARKET_AUTH_REQUIRED: run `decapod marketplace login` first".to_string()
        })?;
        if req.item_id.trim().is_empty() {
            return Err("CHECKOUT_ITEM_ID_EMPTY".to_string());
        }
        if req.scope.trim().is_empty() {
            return Err("CHECKOUT_SCOPE_EMPTY".to_string());
        }
        if req.item_kind == CheckoutItemKind::Pro && matches!(req.repository_seat_quantity, Some(0))
        {
            return Err("CHECKOUT_INVALID_SEAT_QUANTITY: must be >= 1".to_string());
        }
        let payload = serde_json::to_vec(req).map_err(|e| format!("CHECKOUT_OFFER_ENCODE: {e}"))?;
        let resp = http_request_bounded(
            "POST",
            &format!("{ep}/v1/marketplace/checkout/offers"),
            Some(&session.access_token),
            Some(&payload),
            self.config.allow_loopback_http,
            DEFAULT_MAX_JSON_BYTES,
        )?;
        if resp.status != 200 {
            return Err(format!("CHECKOUT_OFFER_FAILED: HTTP {}", resp.status));
        }
        let mut offer: CheckoutOffer =
            serde_json::from_slice(&resp.body).map_err(|e| format!("CHECKOUT_OFFER_PARSE: {e}"))?;
        if offer.principal_user_id != session.github_user_id {
            return Err("CHECKOUT_PRINCIPAL_MISMATCH".to_string());
        }
        if offer.offer_id.trim().is_empty() {
            return Err("CHECKOUT_OFFER_ID_MISSING".to_string());
        }
        if offer.currency.trim().is_empty() || offer.recurrence.trim().is_empty() {
            return Err("CHECKOUT_OFFER_TERMS_INCOMPLETE".to_string());
        }
        if offer.tax_disclosure.determination.trim().is_empty() {
            return Err("CHECKOUT_TAX_DISCLOSURE_MISSING".to_string());
        }
        if offer.item_kind == CheckoutItemKind::ServiceQuote
            && is_device_token_issuer(offer.quote_issuer.as_deref())
        {
            return Err("CHECKOUT_DEVICE_TOKEN_CANNOT_APPROVE_QUOTE".to_string());
        }
        offer.schema_version = MARKETPLACE_CHECKOUT_OFFER_SCHEMA.to_string();
        offer.offer_digest = offer.compute_digest();
        Ok(offer)
    }

    /// Initiate or idempotently resume ONE durable checkout operation after
    /// explicit human confirmation.
    ///
    /// - Decline or silence produces zero HTTP checkout calls and zero local records.
    /// - Account change or price/terms drift since quote fails closed with
    ///   `CHECKOUT_REQUOTE_REQUIRED:*` so the caller re-quotes and confirms again.
    /// - Unapproved service quotes remain in qualification with zero checkout.
    /// - Continuation URL is strictly validated (accepting verified HTTPS
    ///   provider URLs including Stripe `/g/pay/...` without hardcoding a single
    ///   prefix) and is NEVER persisted to disk, telemetry, or Git.
    pub fn initiate_checkout(
        &self,
        offer: &CheckoutOffer,
        decision: HumanConfirmationDecision,
        headless: bool,
    ) -> Result<CheckoutInitiationOutcome, String> {
        let (
            confirmed_offer_id,
            confirmed_offer_digest,
            confirmed_principal_user_id,
            confirmed_amount_minor,
            confirmed_currency,
        ) = match decision {
            HumanConfirmationDecision::Declined => {
                return Ok(CheckoutInitiationOutcome::NotInitiated {
                    reason: "human_declined".to_string(),
                    checkout_created: false,
                    purchase_created: false,
                });
            }
            HumanConfirmationDecision::Silence => {
                return Ok(CheckoutInitiationOutcome::NotInitiated {
                    reason: "human_silence_no_confirmation".to_string(),
                    checkout_created: false,
                    purchase_created: false,
                });
            }
            HumanConfirmationDecision::Confirmed {
                confirmed_offer_id,
                confirmed_offer_digest,
                confirmed_principal_user_id,
                confirmed_amount_minor,
                confirmed_currency,
            } => (
                confirmed_offer_id,
                confirmed_offer_digest,
                confirmed_principal_user_id,
                confirmed_amount_minor,
                confirmed_currency,
            ),
        };

        let ep = self.require_endpoint()?;
        let session = self.load_session().ok_or_else(|| {
            "MARKET_AUTH_REQUIRED: run `decapod marketplace login` first".to_string()
        })?;

        // Fail closed if sign-in changed the account after quoting.
        if session.github_user_id != confirmed_principal_user_id
            || session.github_user_id != offer.principal_user_id
        {
            return Err("CHECKOUT_REQUOTE_REQUIRED:account_changed".to_string());
        }

        // Fail closed if price, currency, seat count, or offer terms drifted.
        let expected_digest = offer.compute_digest();
        if confirmed_offer_id != offer.offer_id
            || confirmed_offer_digest != expected_digest
            || confirmed_amount_minor != offer.amount_minor
            || !confirmed_currency.eq_ignore_ascii_case(&offer.currency)
        {
            return Err("CHECKOUT_REQUOTE_REQUIRED:price_or_terms_changed".to_string());
        }

        // Enforce service quote approval & reject device-token-issued quotes.
        if offer.item_kind == CheckoutItemKind::ServiceQuote {
            if is_device_token_issuer(offer.quote_issuer.as_deref()) {
                return Err("CHECKOUT_DEVICE_TOKEN_CANNOT_APPROVE_QUOTE".to_string());
            }
            if offer.quote_state != CheckoutQuoteApprovalState::Approved {
                return Ok(CheckoutInitiationOutcome::QualificationRequired {
                    quote_state: offer.quote_state,
                    checkout_created: false,
                    purchase_created: false,
                    message: "Service request has no approved quote and remains in qualification; no checkout was initiated.".to_string(),
                });
            }
        }

        let idempotency_key =
            compute_checkout_idempotency_key(session.github_user_id, offer, &expected_digest);

        // Reuse existing local opaque operation reference on duplicate prompts,
        // cancellation retry, or offline retry to keep the same order.
        let existing_op = self.list_checkout_operations().into_iter().find(|rec| {
            rec.principal_user_id == session.github_user_id
                && (rec.idempotency_key == idempotency_key || rec.offer_id == offer.offer_id)
        });
        let resume_operation_ref = existing_op.as_ref().map(|r| r.operation_ref.clone());

        let body = serde_json::json!({
            "offer_id": offer.offer_id,
            "offer_digest": expected_digest,
            "idempotency_key": idempotency_key,
            "resume_operation_ref": resume_operation_ref,
            "item_kind": offer.item_kind.as_str(),
            "item_id": offer.item_id,
            "scope": offer.scope,
            "repository_seat_quantity": offer.repository_seat_quantity,
            "currency": offer.currency,
            "amount_minor": offer.amount_minor,
            "recurrence": offer.recurrence,
            "engagement_id": offer.engagement_id,
            "invoice_id": offer.invoice_id,
            "headless": headless,
            "human_confirmed": true,
        });
        let payload =
            serde_json::to_vec(&body).map_err(|e| format!("CHECKOUT_START_ENCODE: {e}"))?;
        let resp = http_request_bounded(
            "POST",
            &format!("{ep}/v1/marketplace/checkout/operations"),
            Some(&session.access_token),
            Some(&payload),
            self.config.allow_loopback_http,
            DEFAULT_MAX_JSON_BYTES,
        )?;
        if resp.status != 200 && resp.status != 201 {
            return Err(format!("CHECKOUT_START_FAILED: HTTP {}", resp.status));
        }
        let started: CheckoutOperationStartResponse =
            serde_json::from_slice(&resp.body).map_err(|e| format!("CHECKOUT_START_PARSE: {e}"))?;
        if started.principal_user_id != session.github_user_id {
            return Err("CHECKOUT_PRINCIPAL_MISMATCH".to_string());
        }
        if is_device_token_issuer(started.quote_issuer.as_deref()) {
            return Err("CHECKOUT_DEVICE_TOKEN_CANNOT_APPROVE_QUOTE".to_string());
        }
        let _ = sanitize_path_id(&started.operation_ref)?;
        let validated_url =
            crate::core::cloud_admin::validate_checkout_continuation_url(&started.continuation_url)
                .map_err(|e| format!("CHECKOUT_INVALID_CONTINUATION_URL: {e}"))?;

        let now = self.now_secs();
        if started.handoff_expires_at <= now
            || started.handoff_expires_at.saturating_sub(now) > MAX_HEADLESS_HANDOFF_TTL_SECS
        {
            return Err("CHECKOUT_HANDOFF_TTL_INVALID".to_string());
        }

        // Persist ONLY the opaque operation reference and non-secret metadata.
        // NEVER store continuation URLs, auth tokens, or card details.
        let created_at = existing_op.as_ref().map(|r| r.created_at).unwrap_or(now);
        let record = LocalCheckoutOperationRecord {
            schema_version: MARKETPLACE_CHECKOUT_OPERATION_SCHEMA.to_string(),
            operation_ref: started.operation_ref.clone(),
            idempotency_key: idempotency_key.clone(),
            principal_user_id: session.github_user_id,
            item_kind: offer.item_kind,
            item_id: offer.item_id.clone(),
            scope: offer.scope.clone(),
            repository_seat_quantity: offer.repository_seat_quantity,
            offer_id: offer.offer_id.clone(),
            offer_digest: expected_digest,
            currency: offer.currency.clone(),
            amount_minor: offer.amount_minor,
            recurrence: offer.recurrence.clone(),
            engagement_id: offer.engagement_id.clone(),
            invoice_id: offer.invoice_id.clone(),
            last_status: started.status,
            created_at,
            updated_at: now,
        };
        self.save_checkout_operation(&record)?;

        let resumed = started.resumed_existing_operation || existing_op.is_some();
        let telemetry_summary = CheckoutHandoffTelemetrySummary {
            schema_version: MARKETPLACE_CHECKOUT_OPERATION_SCHEMA.to_string(),
            operation_ref: started.operation_ref.clone(),
            idempotency_key: idempotency_key.clone(),
            item_kind: offer.item_kind,
            item_id: offer.item_id.clone(),
            scope: offer.scope.clone(),
            status: started.status,
            resumed_existing_operation: resumed,
            headless,
            handoff_expires_at: started.handoff_expires_at,
            continuation_url_redacted: true,
        };
        let handoff_mode = if headless {
            "headless_short_lived_browser_handoff".to_string()
        } else {
            "interactive_browser_handoff".to_string()
        };
        Ok(CheckoutInitiationOutcome::HandoffReady {
            schema_version: MARKETPLACE_CHECKOUT_OPERATION_SCHEMA.to_string(),
            operation_ref: started.operation_ref,
            idempotency_key,
            principal_user_id: session.github_user_id,
            item_kind: offer.item_kind,
            item_id: offer.item_id.clone(),
            scope: offer.scope.clone(),
            status: started.status,
            resumed_existing_operation: resumed,
            headless,
            handoff_mode,
            handoff_expires_at: started.handoff_expires_at,
            human_handoff_url: validated_url,
            telemetry_summary: Box::new(telemetry_summary),
        })
    }

    /// Resume and verify a durable checkout operation in a fresh process using
    /// its opaque `operation_ref` against authenticated provider-backed state.
    ///
    /// Never reports success on browser redirect alone. Verifies:
    /// - Pro: paid Pro plan allocation & seat quantity
    /// - PaidPlugin: restorable paid plugin WITHOUT project auto-activation
    /// - ServiceQuote: exact paid engagement/invoice backed by approved quote
    pub fn verify_checkout_operation(
        &self,
        operation_ref: &str,
    ) -> Result<CheckoutStatusReport, String> {
        let ep = self.require_endpoint()?;
        let session = self.load_session().ok_or_else(|| {
            "MARKET_AUTH_REQUIRED: run `decapod marketplace login` first".to_string()
        })?;
        let trimmed_ref = operation_ref.trim();
        let _ = sanitize_path_id(trimmed_ref)?;

        let local_record = self.load_checkout_operation(trimmed_ref);
        if let Some(ref local) = local_record
            && local.principal_user_id != session.github_user_id
        {
            return Err("CHECKOUT_PRINCIPAL_MISMATCH".to_string());
        }

        let url = format!(
            "{ep}/v1/marketplace/checkout/operations/{}",
            url_encode_simple(trimmed_ref)
        );
        let resp = http_request_bounded(
            "GET",
            &url,
            Some(&session.access_token),
            None,
            self.config.allow_loopback_http,
            DEFAULT_MAX_JSON_BYTES,
        )?;
        if resp.status != 200 {
            return Err(format!("CHECKOUT_STATUS_FAILED: HTTP {}", resp.status));
        }
        let wire: CheckoutOperationStatusWire = serde_json::from_slice(&resp.body)
            .map_err(|e| format!("CHECKOUT_STATUS_PARSE: {e}"))?;
        if wire.principal_user_id != session.github_user_id {
            return Err("CHECKOUT_PRINCIPAL_MISMATCH".to_string());
        }
        if wire.operation_ref != trimmed_ref {
            return Err("CHECKOUT_OPERATION_REF_MISMATCH".to_string());
        }

        let provider_backed = wire.provider_verified
            && !wire.verification_source.trim().is_empty()
            && !wire
                .verification_source
                .trim()
                .eq_ignore_ascii_case("browser_redirect");

        let mut verified_complete = false;
        let mut message = wire.message.unwrap_or_default();

        if wire.status == CheckoutOperationState::Paid {
            if !provider_backed {
                verified_complete = false;
                if message.is_empty() {
                    message = "Checkout redirect observed, awaiting authenticated provider-backed confirmation.".to_string();
                }
            } else {
                match wire.item_kind {
                    CheckoutItemKind::Pro => {
                        let Some(ref alloc) = wire.pro_allocation else {
                            return Err("CHECKOUT_PRO_ALLOCATION_EVIDENCE_MISSING".to_string());
                        };
                        let seats_ok = local_record
                            .as_ref()
                            .and_then(|l| l.repository_seat_quantity)
                            .is_none_or(|expected| alloc.repository_seat_quantity == expected);
                        if alloc.allocated
                            && alloc.plan_tier.eq_ignore_ascii_case("pro")
                            && alloc.repository_seat_quantity >= 1
                            && seats_ok
                        {
                            verified_complete = true;
                            if message.is_empty() {
                                message = format!(
                                    "Pro allocation verified ({} repository seat(s) for {}).",
                                    alloc.repository_seat_quantity, alloc.scope
                                );
                            }
                        } else {
                            return Err("CHECKOUT_PRO_ALLOCATION_MISMATCH".to_string());
                        }
                    }
                    CheckoutItemKind::PaidPlugin => {
                        let Some(ref ent) = wire.plugin_entitlement else {
                            return Err("CHECKOUT_PLUGIN_ENTITLEMENT_EVIDENCE_MISSING".to_string());
                        };
                        if ent.project_activated {
                            return Err("CHECKOUT_PLUGIN_AUTO_ACTIVATION_FORBIDDEN".to_string());
                        }
                        if ent.listing_id == wire.item_id && ent.restorable {
                            verified_complete = true;
                            if message.is_empty() {
                                message = format!(
                                    "Paid plugin `{}` verified as restorable without project activation.",
                                    ent.listing_id
                                );
                            }
                        } else {
                            return Err("CHECKOUT_PLUGIN_ENTITLEMENT_MISMATCH".to_string());
                        }
                    }
                    CheckoutItemKind::ServiceQuote => {
                        let Some(ref svc) = wire.service_payment else {
                            return Err("CHECKOUT_SERVICE_PAYMENT_EVIDENCE_MISSING".to_string());
                        };
                        let eng_ok = local_record
                            .as_ref()
                            .and_then(|l| l.engagement_id.as_deref())
                            .is_none_or(|expected| svc.engagement_id == expected);
                        let inv_ok = local_record
                            .as_ref()
                            .and_then(|l| l.invoice_id.as_deref())
                            .is_none_or(|expected| svc.invoice_id == expected);
                        if svc.paid
                            && svc.quote_approved
                            && !svc.engagement_id.trim().is_empty()
                            && !svc.invoice_id.trim().is_empty()
                            && eng_ok
                            && inv_ok
                        {
                            verified_complete = true;
                            if message.is_empty() {
                                message = format!(
                                    "Service payment verified for engagement `{}` / invoice `{}`.",
                                    svc.engagement_id, svc.invoice_id
                                );
                            }
                        } else {
                            return Err("CHECKOUT_SERVICE_PAYMENT_MISMATCH".to_string());
                        }
                    }
                }
            }
        } else if message.is_empty() {
            message = format!(
                "Checkout operation `{}` is `{:?}`.",
                wire.operation_ref, wire.status
            );
        }

        if let Some(mut local) = local_record {
            local.last_status = wire.status;
            local.updated_at = self.now_secs();
            let _ = self.save_checkout_operation(&local);
        }

        Ok(CheckoutStatusReport {
            schema_version: MARKETPLACE_CHECKOUT_STATUS_SCHEMA.to_string(),
            operation_ref: wire.operation_ref,
            idempotency_key: wire.idempotency_key,
            principal_user_id: wire.principal_user_id,
            item_kind: wire.item_kind,
            item_id: wire.item_id,
            scope: wire.scope,
            status: wire.status,
            provider_verified: wire.provider_verified,
            verification_source: wire.verification_source,
            verified_complete,
            pro_allocation: wire.pro_allocation,
            plugin_entitlement: wire.plugin_entitlement,
            service_payment: wire.service_payment,
            message,
        })
    }

    fn now_secs(&self) -> u64 {
        match self.config.clock.as_ref() {
            Some(clk) => clk(),
            None => now_unix_secs(),
        }
    }

    fn acquire_listing_lock(&self, listing_id: &str) -> Result<fs::File, String> {
        let dir = self.locks_dir();
        fs::create_dir_all(&dir).map_err(|e| format!("MARKET_LOCK_MKDIR: {e}"))?;
        let lock_path = dir.join(format!("{}.lock", sanitize_path_id(listing_id)?));
        let file = fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(|e| format!("MARKET_LOCK_OPEN: {e}"))?;
        file.lock_exclusive()
            .map_err(|e| format!("MARKET_LOCK_ACQUIRE: {e}"))?;
        Ok(file)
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
        self.install_internal(listing_id, version, target_override, false, None, None)
    }

    /// Cooperative-cancellation variant of `install` (`#2768`).
    pub fn install_with_cancel(
        &self,
        listing_id: &str,
        version: Option<&str>,
        target_override: Option<&str>,
        cancel: Option<Arc<AtomicBool>>,
    ) -> Result<InstallOperationResult, String> {
        self.install_internal(listing_id, version, target_override, false, None, cancel)
    }

    /// `marketplace.restore` — restores previously acquired plugins onto this device
    /// without re-acquisition, verifying a fresh device-bound grant for every release.
    pub fn restore(
        &self,
        listing_id: Option<&str>,
        target_override: Option<&str>,
    ) -> Result<Vec<InstallOperationResult>, String> {
        let lib = self.library()?;
        let mut policy_state = self.load_policy_state();
        let mut results = Vec::new();
        for entry in lib.entries {
            if let Some(filter) = listing_id
                && entry.listing_id != filter
            {
                continue;
            }
            if entry.held
                || policy_state.is_release_held(&entry.listing_id, &entry.version, None, None)
            {
                policy_state.high_water_policy_epoch =
                    policy_state.high_water_policy_epoch.max(lib.policy_epoch);
                policy_state.record_hold(
                    &entry.listing_id,
                    Some(&entry.version),
                    None,
                    None,
                    entry.hold_reason.as_deref(),
                );
                let _ = self.save_policy_state(&policy_state);
                self.mark_plugin_held_if_installed(
                    &entry.listing_id,
                    Some(&entry.version),
                    entry.hold_reason.as_deref(),
                );
                if listing_id.is_some() {
                    let reason = entry
                        .hold_reason
                        .as_deref()
                        .unwrap_or("emergency_security_hold");
                    return Err(format!("MARKET_RELEASE_HELD:{reason}"));
                }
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
                None,
            )?;
            results.push(res);
        }
        Ok(results)
    }

    fn verify_existing_installed_version(
        &self,
        listing_id: &str,
        expected_version: &str,
        expect: &InstalledMatchExpectations<'_>,
        session: &LocalMarketplaceSession,
        policy_state: &LocalPolicyState,
    ) -> Option<(InstalledReleaseRecord, OfflineInstallReceipt)> {
        let state = self.load_installed_plugin(listing_id)?;
        if state.revoked
            || state.held
            || state.held_versions.contains(expected_version)
            || policy_state.revoked_listings.contains(listing_id)
        {
            return None;
        }
        if state.active_version != expected_version {
            return None;
        }
        if state.installed_for_github_user_id != session.github_user_id
            || state.device_key_sha256_hex != session.device_key_sha256_hex
        {
            return None;
        }
        let rec = state.versions.get(expected_version)?.clone();
        if policy_state.revoked_digests.contains(&rec.artifact_sha256)
            || policy_state
                .revoked_digests
                .contains(&rec.manifest_digest_sha256)
            || policy_state.is_release_held(
                listing_id,
                expected_version,
                Some(&rec.artifact_sha256),
                Some(&rec.manifest_digest_sha256),
            )
        {
            return None;
        }
        if let Some(t) = expect.target
            && rec.target != t
        {
            return None;
        }
        if let Some(sha) = expect.artifact_sha256
            && rec.artifact_sha256 != sha
        {
            return None;
        }
        if let Some(md) = expect.manifest_digest
            && rec.manifest_digest_sha256 != md
        {
            return None;
        }
        if let Some(exp_res) = expect.resources
            && &rec.resource_digests != exp_res
        {
            return None;
        }
        // Re-verify exact artifact + manifest + resource bytes on disk.
        let rel_dir = self.release_dir(listing_id, expected_version).ok()?;
        let artifact_bytes = fs::read(rel_dir.join("artifact.bin")).ok()?;
        if encode_hex_lower(&Sha256::digest(&artifact_bytes)) != rec.artifact_sha256 {
            return None;
        }
        let manifest_raw = fs::read(rel_dir.join("manifest.json")).ok()?;
        let manifest: ExtensionManifest = serde_json::from_slice(&manifest_raw).ok()?;
        if manifest.manifest_digest_sha256().ok()? != rec.manifest_digest_sha256 {
            return None;
        }
        for (rel_path, expected_sha) in &rec.resource_digests {
            let clean = sanitize_relative_resource_path(rel_path).ok()?;
            let res_bytes = fs::read(rel_dir.join("resources").join(clean)).ok()?;
            if encode_hex_lower(&Sha256::digest(&res_bytes)) != *expected_sha {
                return None;
            }
        }
        let receipt_path = self
            .receipts_dir()
            .join(format!("{}.json", sanitize_path_id(&rec.receipt_id).ok()?));
        let receipt: OfflineInstallReceipt =
            serde_json::from_slice(&fs::read(receipt_path).ok()?).ok()?;
        if !receipt.decision.admitted || receipt.decision.grants_readiness {
            return None;
        }
        Some((rec, receipt))
    }

    fn install_internal(
        &self,
        listing_id: &str,
        version: Option<&str>,
        target_override: Option<&str>,
        restored_from_library: bool,
        prior_version_for_update: Option<String>,
        cancel: Option<Arc<AtomicBool>>,
    ) -> Result<InstallOperationResult, String> {
        check_cancelled(cancel.as_deref())?;
        // Per-listing single-flight exclusive file lock eliminates duplicate downloads
        // and partial activation across concurrent requests for the same plugin/version!
        let _listing_lock = self.acquire_listing_lock(listing_id)?;
        check_cancelled(cancel.as_deref())?;

        let ep = self.require_endpoint()?;
        let session = self.load_session().ok_or_else(|| {
            "MARKET_AUTH_REQUIRED: run `decapod marketplace login` first".to_string()
        })?;
        let start_now = self.now_secs();
        if session.expires_at > 0 && start_now >= session.expires_at {
            return Err("MARKET_SESSION_EXPIRED".to_string());
        }

        // Fast-path local hold refusal + single-flight deduplication before network transfer.
        let mut policy_state = self.load_policy_state();
        if let Some(req_ver) = version.filter(|v| !v.trim().is_empty())
            && policy_state.is_release_held(listing_id, req_ver.trim(), None, None)
        {
            return Err(format!(
                "MARKET_RELEASE_HELD: `{listing_id}@{}` is quarantined under an emergency security hold",
                req_ver.trim()
            ));
        }
        if prior_version_for_update.is_none()
            && !restored_from_library
            && let Some(req_ver) = version.filter(|v| !v.trim().is_empty())
            && let Some((rec, receipt)) = self.verify_existing_installed_version(
                listing_id,
                req_ver.trim(),
                &InstalledMatchExpectations {
                    target: target_override,
                    ..InstalledMatchExpectations::default()
                },
                &session,
                &policy_state,
            )
        {
            return Ok(InstallOperationResult {
                listing_id: rec.listing_id,
                extension_id: rec.extension_id,
                version: rec.version,
                target: rec.target,
                carrier: rec.carrier,
                artifact_sha256: rec.artifact_sha256,
                resource_digests: rec.resource_digests,
                receipt_id: rec.receipt_id,
                restored_from_library: false,
                deduplicated: true,
                artifact_state: PluginArtifactState::AdmittedInstalledRelease,
                decision: receipt.decision,
                grants_readiness: false,
            });
        }

        let inspect = self.inspect(listing_id, version)?;
        check_cancelled(cancel.as_deref())?;
        policy_state = self.load_policy_state();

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
        for held_rel in &inspect.held_releases {
            policy_state.held_releases.insert(held_rel.clone());
        }
        if inspect.held || inspect.quarantined {
            policy_state.high_water_policy_epoch = policy_state
                .high_water_policy_epoch
                .max(inspect.policy_epoch);
            let target_sha = select_target_artifact(&inspect, target_override)
                .ok()
                .map(|t| t.artifact_sha256.clone());
            let manifest_md = inspect.manifest.manifest_digest_sha256().ok();
            policy_state.record_hold(
                &inspect.listing_id,
                Some(&inspect.version),
                target_sha.as_deref(),
                manifest_md.as_deref(),
                inspect.hold_reason.as_deref(),
            );
            let _ = self.save_policy_state(&policy_state);
            self.mark_plugin_held_if_installed(
                &inspect.listing_id,
                Some(&inspect.version),
                inspect.hold_reason.as_deref(),
            );
            let reason = inspect
                .hold_reason
                .as_deref()
                .unwrap_or("emergency_security_hold");
            return Err(format!("MARKET_RELEASE_HELD:{reason}"));
        }
        if let Some(&prev_rev) = policy_state.listing_revisions.get(&inspect.listing_id)
            && inspect.listing_revision < prev_rev
        {
            return Err("MARKET_LISTING_REVISION_ROLLBACK_DENIED".to_string());
        }

        // Resolve target / arch / ABI / carrier cleanly.
        let selected_target = select_target_artifact(&inspect, target_override)?.clone();
        let manifest_digest_pre = inspect.manifest.manifest_digest_sha256()?;
        if policy_state.is_release_held(
            &inspect.listing_id,
            &inspect.version,
            Some(&selected_target.artifact_sha256),
            Some(&manifest_digest_pre),
        ) {
            policy_state.record_hold(
                &inspect.listing_id,
                Some(&inspect.version),
                Some(&selected_target.artifact_sha256),
                Some(&manifest_digest_pre),
                inspect.hold_reason.as_deref(),
            );
            let _ = self.save_policy_state(&policy_state);
            self.mark_plugin_held_if_installed(
                &inspect.listing_id,
                Some(&inspect.version),
                inspect.hold_reason.as_deref(),
            );
            return Err("MARKET_RELEASE_HELD:release_or_digest_quarantined".to_string());
        }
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

        // Secondary single-flight deduplication check after resolving latest version
        // and catalog fingerprints (handles concurrent unversioned installs without
        // a second binary download!).
        let expected_res_map: BTreeMap<String, String> = selected_target
            .resources
            .iter()
            .map(|r| (r.path.clone(), r.sha256.clone()))
            .collect();
        if prior_version_for_update.is_none()
            && !restored_from_library
            && let Some((rec, receipt)) = self.verify_existing_installed_version(
                &inspect.listing_id,
                &inspect.version,
                &InstalledMatchExpectations {
                    target: Some(&selected_target.target),
                    artifact_sha256: Some(&selected_target.artifact_sha256),
                    manifest_digest: Some(&manifest_digest_pre),
                    resources: Some(&expected_res_map),
                },
                &session,
                &policy_state,
            )
        {
            return Ok(InstallOperationResult {
                listing_id: rec.listing_id,
                extension_id: rec.extension_id,
                version: rec.version,
                target: rec.target,
                carrier: rec.carrier,
                artifact_sha256: rec.artifact_sha256,
                resource_digests: rec.resource_digests,
                receipt_id: rec.receipt_id,
                restored_from_library: false,
                deduplicated: true,
                artifact_state: PluginArtifactState::AdmittedInstalledRelease,
                decision: receipt.decision,
                grants_readiness: false,
            });
        }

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
        let grant_resp_raw = http_request_bounded_with_cancel(
            "POST",
            &format!("{ep}/v1/marketplace/grants"),
            Some(&session.access_token),
            Some(&grant_req_body),
            self.config.allow_loopback_http,
            DEFAULT_MAX_JSON_BYTES,
            cancel.as_deref(),
        )?;
        if grant_resp_raw.status == 401 || grant_resp_raw.status == 403 {
            let parsed: Option<GrantAcquireResponse> =
                serde_json::from_slice(&grant_resp_raw.body).ok();
            let code = parsed
                .as_ref()
                .and_then(|p| p.reason_code.clone())
                .unwrap_or_else(|| "authorization_required".to_string());
            let is_hold = parsed.as_ref().is_some_and(|p| p.held || p.quarantined)
                || reason_indicates_hold(&code);
            if is_hold {
                if let Some(ref p) = parsed {
                    policy_state.high_water_policy_epoch =
                        policy_state.high_water_policy_epoch.max(p.policy_epoch);
                    for h in &p.held_releases {
                        policy_state.held_releases.insert(h.clone());
                    }
                }
                let reason = parsed
                    .as_ref()
                    .and_then(|p| p.hold_reason.as_deref())
                    .unwrap_or(&code);
                policy_state.record_hold(
                    &inspect.listing_id,
                    Some(&inspect.version),
                    Some(&selected_target.artifact_sha256),
                    Some(&manifest_digest_pre),
                    Some(reason),
                );
                let _ = self.save_policy_state(&policy_state);
                self.mark_plugin_held_if_installed(
                    &inspect.listing_id,
                    Some(&inspect.version),
                    Some(reason),
                );
                return Err(format!("MARKET_RELEASE_HELD:{reason}"));
            }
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
        if grant_resp.held || grant_resp.quarantined {
            policy_state.high_water_policy_epoch = policy_state
                .high_water_policy_epoch
                .max(grant_resp.policy_epoch);
            for h in &grant_resp.held_releases {
                policy_state.held_releases.insert(h.clone());
            }
            let reason = grant_resp
                .hold_reason
                .as_deref()
                .or(grant_resp.reason_code.as_deref())
                .unwrap_or("emergency_security_hold");
            policy_state.record_hold(
                &inspect.listing_id,
                Some(&inspect.version),
                Some(&selected_target.artifact_sha256),
                Some(&manifest_digest_pre),
                Some(reason),
            );
            let _ = self.save_policy_state(&policy_state);
            self.mark_plugin_held_if_installed(
                &inspect.listing_id,
                Some(&inspect.version),
                Some(reason),
            );
            return Err(format!("MARKET_RELEASE_HELD:{reason}"));
        }
        if grant_resp.status != "authorized" {
            let code = grant_resp
                .reason_code
                .unwrap_or_else(|| "authorization_required".to_string());
            if reason_indicates_hold(&code) {
                policy_state.record_hold(
                    &inspect.listing_id,
                    Some(&inspect.version),
                    Some(&selected_target.artifact_sha256),
                    Some(&manifest_digest_pre),
                    Some(&code),
                );
                let _ = self.save_policy_state(&policy_state);
                self.mark_plugin_held_if_installed(
                    &inspect.listing_id,
                    Some(&inspect.version),
                    Some(&code),
                );
                return Err(format!("MARKET_RELEASE_HELD:{code}"));
            }
            return Err(format!("MARKET_AUTHORIZATION_DENIED:{code}"));
        }

        // Bounded staging transfer (ZERO code execution; non-executable file!).
        let tx_seq = TMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tx_id = format!(
            "tx-{}-{}-{}",
            std::process::id(),
            tx_seq,
            &challenge_hex[..12]
        );
        let tx_stage_dir = self.staging_dir().join(&tx_id);
        fs::create_dir_all(&tx_stage_dir).map_err(|e| format!("MARKET_STAGE_MKDIR: {e}"))?;

        let stage_res = (|| -> Result<InstallOperationResult, String> {
            check_cancelled(cancel.as_deref())?;
            let dl_url = if selected_target.download_url.starts_with('/') {
                format!("{ep}{}", selected_target.download_url)
            } else {
                selected_target.download_url.clone()
            };
            let dl = http_request_bounded_with_cancel(
                "GET",
                &dl_url,
                Some(&session.access_token),
                None,
                self.config.allow_loopback_http,
                self.config.max_artifact_bytes as usize,
                cancel.as_deref(),
            )?;
            if dl.status != 200 {
                return Err(format!("MARKET_DOWNLOAD_FAILED: HTTP {}", dl.status));
            }
            check_cancelled(cancel.as_deref())?;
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

            // Stage and verify any declared target resource files (exact length + SHA-256).
            let mut verified_resources: BTreeMap<String, (PathBuf, Vec<u8>, String)> =
                BTreeMap::new();
            let mut resource_digests: BTreeMap<String, String> = BTreeMap::new();
            for res_desc in &selected_target.resources {
                check_cancelled(cancel.as_deref())?;
                let clean_rel = sanitize_relative_resource_path(&res_desc.path)?;
                if res_desc.size > self.config.max_artifact_bytes {
                    return Err(format!(
                        "MARKET_RESOURCE_SIZE_OUT_OF_BOUNDS: `{}`",
                        res_desc.path
                    ));
                }
                let res_url = if res_desc.download_url.starts_with('/') {
                    format!("{ep}{}", res_desc.download_url)
                } else {
                    res_desc.download_url.clone()
                };
                let res_dl = http_request_bounded_with_cancel(
                    "GET",
                    &res_url,
                    Some(&session.access_token),
                    None,
                    self.config.allow_loopback_http,
                    self.config.max_artifact_bytes as usize,
                    cancel.as_deref(),
                )?;
                if res_dl.status != 200 {
                    return Err(format!(
                        "MARKET_RESOURCE_DOWNLOAD_FAILED: `{}` HTTP {}",
                        res_desc.path, res_dl.status
                    ));
                }
                if res_dl.body.len() as u64 != res_desc.size {
                    return Err(format!(
                        "MARKET_RESOURCE_LENGTH_MISMATCH: `{}` expected {} got {}",
                        res_desc.path,
                        res_desc.size,
                        res_dl.body.len()
                    ));
                }
                let res_sha = encode_hex_lower(&Sha256::digest(&res_dl.body));
                if res_sha != res_desc.sha256 {
                    return Err(format!(
                        "MARKET_RESOURCE_SHA256_MISMATCH: `{}`",
                        res_desc.path
                    ));
                }
                atomic_write_bytes(
                    &tx_stage_dir.join("resources").join(&clean_rel),
                    &res_dl.body,
                    true,
                )?;
                resource_digests.insert(res_desc.path.clone(), res_sha.clone());
                verified_resources.insert(res_desc.path.clone(), (clean_rel, res_dl.body, res_sha));
            }

            // CRITICAL (#2768): Evaluate current time AT ADMISSION AFTER download
            // completes! Ensures grant expiry during a slow transfer FAILS CLOSED
            // while a valid grant issued after transfer started SUCCEEDS!
            check_cancelled(cancel.as_deref())?;
            let admission_now = self.now_secs();
            if session.expires_at > 0 && admission_now >= session.expires_at {
                return Err("MARKET_SESSION_EXPIRED".to_string());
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
                now: admission_now,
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
            check_cancelled(cancel.as_deref())?;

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
            for (clean_rel, bytes, _) in verified_resources.values() {
                atomic_write_bytes(&rel_dir.join("resources").join(clean_rel), bytes, true)?;
            }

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
                recorded_at: admission_now,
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
                resource_digests: resource_digests.clone(),
                github_user_id: session.github_user_id,
                device_key_sha256_hex: session.device_key_sha256_hex.clone(),
                policy_epoch: effective_epoch,
                artifact_state: PluginArtifactState::AdmittedInstalledRelease,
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
                    resource_digests: resource_digests.clone(),
                    policy_epoch: effective_epoch,
                    installed_at: admission_now,
                    installed_for_github_user_id: session.github_user_id,
                    device_key_sha256_hex: session.device_key_sha256_hex.clone(),
                    receipt_id: receipt_id.clone(),
                },
            );

            let held_versions = existing
                .as_ref()
                .map(|s| s.held_versions.clone())
                .unwrap_or_default();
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
                held: false,
                held_versions,
                hold_reason: None,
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
                resource_digests,
                receipt_id,
                restored_from_library,
                deduplicated: false,
                artifact_state: PluginArtifactState::AdmittedInstalledRelease,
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

    fn mark_plugin_held_if_installed(
        &self,
        listing_id: &str,
        version: Option<&str>,
        reason: Option<&str>,
    ) {
        if let Some(mut state) = self.load_installed_plugin(listing_id) {
            match version.filter(|v| !v.trim().is_empty()) {
                Some(v) => {
                    state.held_versions.insert(v.trim().to_string());
                    if state.active_version == v.trim() {
                        state.held = true;
                        if let Some(r) = reason.filter(|s| !s.trim().is_empty()) {
                            state.hold_reason = Some(r.trim().to_string());
                        }
                    }
                }
                None => {
                    state.held = true;
                    state.held_versions.insert(state.active_version.clone());
                    if let Some(r) = reason.filter(|s| !s.trim().is_empty()) {
                        state.hold_reason = Some(r.trim().to_string());
                    }
                }
            }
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
        let policy_state = self.load_policy_state();
        if state.held
            || state.held_versions.contains(&state.active_version)
            || policy_state.is_release_held(
                listing_id,
                &state.active_version,
                Some(&rec.artifact_sha256),
                Some(&rec.manifest_digest_sha256),
            )
        {
            return Err("MARKET_RELEASE_HELD".to_string());
        }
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
        let _listing_lock = self.acquire_listing_lock(listing_id)?;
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
    /// after reverifying stored artifact SHA-256, non-revoked status, AND non-held status.
    /// Explicitly FORBIDS rolling back to held/quarantined bytes.
    pub fn rollback(&self, listing_id: &str) -> Result<InstalledPluginState, String> {
        let _listing_lock = self.acquire_listing_lock(listing_id)?;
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
        let mut policy_state = self.load_policy_state();
        if state.held_versions.contains(&prev)
            || policy_state.is_release_held(
                listing_id,
                &prev,
                Some(&rec.artifact_sha256),
                Some(&rec.manifest_digest_sha256),
            )
        {
            return Err(format!(
                "MARKET_ROLLBACK_TARGET_HELD: `{listing_id}@{prev}` is quarantined under an emergency security hold; refusing rollback to held bytes"
            ));
        }
        // When online, verify the rollback target has not been placed on emergency
        // security hold or revoked remotely since it was originally installed.
        if self.config.endpoint.is_some()
            && let Ok(remote_inspect) = self.inspect(listing_id, Some(&prev))
        {
            for h in &remote_inspect.held_releases {
                policy_state.held_releases.insert(h.clone());
            }
            for rd in &remote_inspect.revoked_digests {
                policy_state.revoked_digests.insert(rd.clone());
            }
            if remote_inspect.held
                || remote_inspect.quarantined
                || policy_state.is_release_held(
                    listing_id,
                    &prev,
                    Some(&rec.artifact_sha256),
                    Some(&rec.manifest_digest_sha256),
                )
            {
                policy_state.high_water_policy_epoch = policy_state
                    .high_water_policy_epoch
                    .max(remote_inspect.policy_epoch);
                policy_state.record_hold(
                    listing_id,
                    Some(&prev),
                    Some(&rec.artifact_sha256),
                    Some(&rec.manifest_digest_sha256),
                    remote_inspect.hold_reason.as_deref(),
                );
                let _ = self.save_policy_state(&policy_state);
                state.held_versions.insert(prev.clone());
                if let Ok(bytes) = serde_json::to_vec_pretty(&state) {
                    let _ = atomic_write_bytes(&self.plugin_state_path(listing_id)?, &bytes, true);
                }
                let reason = remote_inspect
                    .hold_reason
                    .as_deref()
                    .unwrap_or("emergency_security_hold");
                return Err(format!(
                    "MARKET_ROLLBACK_TARGET_HELD:{reason}: refusing rollback of `{listing_id}` to quarantined `{prev}`"
                ));
            }
            if remote_inspect.withdrawn {
                policy_state.revoked_listings.insert(listing_id.to_string());
                let _ = self.save_policy_state(&policy_state);
                return Err("MARKET_ROLLBACK_TARGET_REVOKED".to_string());
            }
        }
        if policy_state.revoked_listings.contains(listing_id)
            || policy_state.revoked_digests.contains(&rec.artifact_sha256)
            || policy_state
                .revoked_digests
                .contains(&rec.manifest_digest_sha256)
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
        state.held = false;
        state.hold_reason = None;
        let bytes = serde_json::to_vec_pretty(&state)
            .map_err(|e| format!("MARKET_STATE_SERIALIZE: {e}"))?;
        atomic_write_bytes(&self.plugin_state_path(listing_id)?, &bytes, true)?;
        Ok(state)
    }

    /// `marketplace.remove` — deletes installed plugin binaries & state while
    /// preserving independent offline install and run receipts in `receipts/`
    /// and `run-receipts/`. Never affects unrelated plugins!
    pub fn remove(&self, listing_id: &str) -> Result<bool, String> {
        let _listing_lock = self.acquire_listing_lock(listing_id)?;
        let dir = self.plugin_dir(listing_id)?;
        if !dir.exists() {
            return Ok(false);
        }
        fs::remove_dir_all(&dir).map_err(|e| format!("MARKET_REMOVE_FAILED: {e}"))?;
        Ok(true)
    }

    /// Declarative project sync (`decapod plugin sync [--repo]`, `#2816`).
    ///
    /// - Reconciles explicit `[plugins]` pins from `.decapod/config.toml` via `#2768`.
    /// - Two consecutive syncs produce identical `state_digest_sha256` with ZERO
    ///   second download.
    /// - Reports pin conflicts, incompatible targets, unavailable versions, and
    ///   authorization denials WITHOUT silently changing pins, purchasing anything,
    ///   or editing project/user config.
    pub fn sync_project_plugins(
        &self,
        spec: &ProjectPluginSyncSpec,
        target_override: Option<&str>,
    ) -> Result<MarketplaceSyncReport, String> {
        // Validate ZERO tokens/secrets anywhere in declarative [plugins] config.
        for item in &spec.enabled {
            detect_plaintext_secret_violation("plugins.enabled", item)
                .map_err(|e| format!("MARKET_SYNC_SECRET_FORBIDDEN: {e}"))?;
        }
        for (k, v) in &spec.pins {
            detect_plaintext_secret_violation("plugins.pins.key", k)
                .map_err(|e| format!("MARKET_SYNC_SECRET_FORBIDDEN: {e}"))?;
            detect_plaintext_secret_violation("plugins.pins.value", v)
                .map_err(|e| format!("MARKET_SYNC_SECRET_FORBIDDEN: {e}"))?;
        }
        for (k, v) in &spec.provider_overrides {
            detect_plaintext_secret_violation("plugins.provider_overrides.key", k)
                .map_err(|e| format!("MARKET_SYNC_SECRET_FORBIDDEN: {e}"))?;
            detect_plaintext_secret_violation("plugins.provider_overrides.value", v)
                .map_err(|e| format!("MARKET_SYNC_SECRET_FORBIDDEN: {e}"))?;
        }

        let mut all_ids: BTreeSet<String> = BTreeSet::new();
        for id in &spec.enabled {
            if !id.trim().is_empty() {
                all_ids.insert(id.trim().to_string());
            }
        }
        for id in spec.pins.keys() {
            if !id.trim().is_empty() {
                all_ids.insert(id.trim().to_string());
            }
        }

        let session = self.load_session();
        let mut entries = Vec::new();
        let mut downloads_performed = 0usize;
        let mut synced_ok = true;

        for listing_id in all_ids {
            let Some(pinned_ver) = spec
                .pins
                .get(&listing_id)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            else {
                synced_ok = false;
                entries.push(PluginSyncEntryReport {
                    listing_id,
                    pinned_version: None,
                    active_version: None,
                    status: "conflict".to_string(),
                    downloaded: false,
                    artifact_sha256: None,
                    receipt_id: None,
                    detail: "MARKET_SYNC_EXPLICIT_PIN_REQUIRED: enabled plugin has no explicit version in `[plugins.pins]`; refusing implicit version resolution".to_string(),
                });
                continue;
            };

            // Report local user pin vs project pin conflict WITHOUT silently editing either pin!
            if let Some(existing) = self.load_installed_plugin(&listing_id)
                && let Some(ref local_pin) = existing.pinned_version
                && local_pin != pinned_ver
            {
                synced_ok = false;
                entries.push(PluginSyncEntryReport {
                    listing_id,
                    pinned_version: Some(pinned_ver.to_string()),
                    active_version: Some(existing.active_version),
                    status: "conflict".to_string(),
                    downloaded: false,
                    artifact_sha256: None,
                    receipt_id: None,
                    detail: format!(
                        "MARKET_SYNC_PIN_CONFLICT: local pin `{local_pin}` conflicts with project pin `{pinned_ver}`; neither pin was silently modified"
                    ),
                });
                continue;
            }

            // Already synced at exact pinned version & verified on disk -> ZERO artifact download!
            // When online, still check lightweight catalog metadata for emergency holds/revocations.
            let mut live_policy_state = self.load_policy_state();
            if live_policy_state.is_release_held(&listing_id, pinned_ver, None, None) {
                synced_ok = false;
                entries.push(PluginSyncEntryReport {
                    listing_id,
                    pinned_version: Some(pinned_ver.to_string()),
                    active_version: None,
                    status: "held_quarantined".to_string(),
                    downloaded: false,
                    artifact_sha256: None,
                    receipt_id: None,
                    detail: "MARKET_RELEASE_HELD: pinned release is quarantined under an emergency security hold".to_string(),
                });
                continue;
            }
            if let Some(ref sess) = session
                && let Some((rec, _receipt)) = self.verify_existing_installed_version(
                    &listing_id,
                    pinned_ver,
                    &InstalledMatchExpectations {
                        target: target_override,
                        ..InstalledMatchExpectations::default()
                    },
                    sess,
                    &live_policy_state,
                )
            {
                if self.config.endpoint.is_some()
                    && let Ok(remote_inspect) = self.inspect(&listing_id, Some(pinned_ver))
                {
                    for h in &remote_inspect.held_releases {
                        live_policy_state.held_releases.insert(h.clone());
                    }
                    for rd in &remote_inspect.revoked_digests {
                        live_policy_state.revoked_digests.insert(rd.clone());
                    }
                    if remote_inspect.held
                        || remote_inspect.quarantined
                        || live_policy_state.is_release_held(
                            &listing_id,
                            pinned_ver,
                            Some(&rec.artifact_sha256),
                            Some(&rec.manifest_digest_sha256),
                        )
                    {
                        live_policy_state.high_water_policy_epoch = live_policy_state
                            .high_water_policy_epoch
                            .max(remote_inspect.policy_epoch);
                        live_policy_state.record_hold(
                            &listing_id,
                            Some(pinned_ver),
                            Some(&rec.artifact_sha256),
                            Some(&rec.manifest_digest_sha256),
                            remote_inspect.hold_reason.as_deref(),
                        );
                        let _ = self.save_policy_state(&live_policy_state);
                        self.mark_plugin_held_if_installed(
                            &listing_id,
                            Some(pinned_ver),
                            remote_inspect.hold_reason.as_deref(),
                        );
                        synced_ok = false;
                        entries.push(PluginSyncEntryReport {
                            listing_id,
                            pinned_version: Some(pinned_ver.to_string()),
                            active_version: None,
                            status: "held_quarantined".to_string(),
                            downloaded: false,
                            artifact_sha256: None,
                            receipt_id: None,
                            detail: format!(
                                "MARKET_RELEASE_HELD:{}",
                                remote_inspect
                                    .hold_reason
                                    .as_deref()
                                    .unwrap_or("emergency_security_hold")
                            ),
                        });
                        continue;
                    }
                    if remote_inspect.withdrawn
                        || live_policy_state
                            .revoked_digests
                            .contains(&rec.artifact_sha256)
                    {
                        live_policy_state
                            .revoked_listings
                            .insert(listing_id.clone());
                        let _ = self.save_policy_state(&live_policy_state);
                        self.mark_plugin_revoked_if_installed(&listing_id);
                        synced_ok = false;
                        entries.push(PluginSyncEntryReport {
                            listing_id,
                            pinned_version: Some(pinned_ver.to_string()),
                            active_version: None,
                            status: "revoked".to_string(),
                            downloaded: false,
                            artifact_sha256: None,
                            receipt_id: None,
                            detail: "MARKET_LISTING_WITHDRAWN".to_string(),
                        });
                        continue;
                    }
                }
                entries.push(PluginSyncEntryReport {
                    listing_id: rec.listing_id,
                    pinned_version: Some(pinned_ver.to_string()),
                    active_version: Some(rec.version),
                    status: "already_synced".to_string(),
                    downloaded: false,
                    artifact_sha256: Some(rec.artifact_sha256),
                    receipt_id: Some(rec.receipt_id),
                    detail:
                        "exact pinned version already installed and verified on disk (0 downloads)"
                            .to_string(),
                });
                continue;
            }

            match self.install_internal(
                &listing_id,
                Some(pinned_ver),
                target_override,
                false,
                None,
                None,
            ) {
                Ok(res) => {
                    let downloaded = !res.deduplicated;
                    if downloaded {
                        downloads_performed += 1;
                    }
                    entries.push(PluginSyncEntryReport {
                        listing_id: res.listing_id,
                        pinned_version: Some(pinned_ver.to_string()),
                        active_version: Some(res.version),
                        status: if downloaded {
                            "installed".to_string()
                        } else {
                            "already_synced".to_string()
                        },
                        downloaded,
                        artifact_sha256: Some(res.artifact_sha256),
                        receipt_id: Some(res.receipt_id),
                        detail: "admitted and synchronized via #2768".to_string(),
                    });
                }
                Err(err) => {
                    synced_ok = false;
                    let status = if err.contains("MARKET_RELEASE_HELD") {
                        "held_quarantined"
                    } else if err.contains("MARKET_TARGET_UNSUPPORTED")
                        || err.contains("MARKET_CARRIER_TARGET_MISMATCH")
                    {
                        "incompatible_target"
                    } else if err.contains("MARKET_INSPECT_FAILED")
                        || err.contains("MARKET_LISTING_WITHDRAWN")
                        || err.contains("HTTP 404")
                    {
                        "unavailable_version"
                    } else if err.contains("MARKET_AUTHORIZATION_DENIED")
                        || err.contains("MARKET_AUTH_REQUIRED")
                    {
                        "authorization_required"
                    } else if err.contains("MARKET_ROOTS_UNPROVISIONED") {
                        "trust_roots_unprovisioned"
                    } else {
                        "sync_failed"
                    };
                    entries.push(PluginSyncEntryReport {
                        listing_id,
                        pinned_version: Some(pinned_ver.to_string()),
                        active_version: None,
                        status: status.to_string(),
                        downloaded: false,
                        artifact_sha256: None,
                        receipt_id: None,
                        detail: err,
                    });
                }
            }
        }

        // Canonical state digest over reconciled (listing_id, pinned_version, active_version, artifact_sha256, provider_overrides)
        // so two consecutive syncs produce identical state digest!
        let state_material = serde_json::to_vec(&(
            entries
                .iter()
                .map(|e| {
                    (
                        &e.listing_id,
                        &e.pinned_version,
                        &e.active_version,
                        &e.artifact_sha256,
                        &e.receipt_id,
                    )
                })
                .collect::<Vec<_>>(),
            &spec.provider_overrides,
        ))
        .map_err(|e| format!("MARKET_SYNC_DIGEST_ENCODE: {e}"))?;
        let state_digest_sha256 = encode_hex_lower(&Sha256::digest(&state_material));

        Ok(MarketplaceSyncReport {
            schema: MARKETPLACE_SYNC_SCHEMA.to_string(),
            synced_ok,
            downloads_performed,
            project_config_mutated: false,
            user_config_mutated: false,
            purchases_initiated: 0,
            provider_overrides: spec.provider_overrides.clone(),
            entries,
            state_digest_sha256,
            grants_readiness: false,
        })
    }

    fn request_and_admit_runtime_grant(
        &self,
        session: &LocalMarketplaceSession,
        rec: &InstalledReleaseRecord,
        manifest: &ExtensionManifest,
        artifact_bytes: &[u8],
        phase: &str,
        cancel: Option<&AtomicBool>,
    ) -> Result<(MarketplaceAdmissionDecision, [u8; 32], u64), String> {
        let ep = self.require_endpoint()?;
        let mut policy_state = self.load_policy_state();
        if policy_state.is_release_held(
            &rec.listing_id,
            &rec.version,
            Some(&rec.artifact_sha256),
            Some(&rec.manifest_digest_sha256),
        ) {
            return Err("MARKET_RELEASE_HELD:release_quarantined_locally".to_string());
        }
        if policy_state.revoked_listings.contains(&rec.listing_id)
            || policy_state.revoked_digests.contains(&rec.artifact_sha256)
            || policy_state
                .revoked_digests
                .contains(&rec.manifest_digest_sha256)
        {
            return Err("MARKET_RELEASE_REVOKED".to_string());
        }

        let challenge = generate_random_32()?;
        let challenge_hex = encode_hex_lower(&challenge);
        if policy_state.consumed_challenges.contains(&challenge_hex) {
            return Err("MARKET_CHALLENGE_REPLAY_DETECTED".to_string());
        }

        let device_sha: [u8; 32] = decode_hex(&session.device_key_sha256_hex)
            .map_err(|_| "MARKET_DEVICE_KEY_INVALID".to_string())?
            .try_into()
            .map_err(|_| "MARKET_DEVICE_KEY_INVALID".to_string())?;
        let deps: [u8; 32] = decode_hex(&rec.dependencies_sha256_hex)
            .map_err(|_| "MARKET_DEPENDENCIES_DIGEST_INVALID".to_string())?
            .try_into()
            .map_err(|_| "MARKET_DEPENDENCIES_DIGEST_INVALID".to_string())?;

        let grant_req_body = serde_json::to_vec(&serde_json::json!({
            "listing_id": rec.listing_id,
            "version": rec.version,
            "listing_revision": rec.listing_revision,
            "target": rec.target,
            "host_api": rec.host_api,
            "device_key_sha256_hex": session.device_key_sha256_hex,
            "challenge_hex": challenge_hex,
            "operation": "run",
            "phase": phase,
        }))
        .map_err(|e| format!("MARKET_GRANT_REQ_ENCODE: {e}"))?;

        let grant_resp_raw = http_request_bounded_with_cancel(
            "POST",
            &format!("{ep}/v1/marketplace/grants"),
            Some(&session.access_token),
            Some(&grant_req_body),
            self.config.allow_loopback_http,
            DEFAULT_MAX_JSON_BYTES,
            cancel,
        )?;
        if grant_resp_raw.status == 401 || grant_resp_raw.status == 403 {
            let parsed: Option<GrantAcquireResponse> =
                serde_json::from_slice(&grant_resp_raw.body).ok();
            let code = parsed
                .as_ref()
                .and_then(|p| p.reason_code.clone())
                .unwrap_or_else(|| "authorization_required".to_string());
            let is_hold = parsed.as_ref().is_some_and(|p| p.held || p.quarantined)
                || reason_indicates_hold(&code);
            if is_hold {
                if let Some(ref p) = parsed {
                    policy_state.high_water_policy_epoch =
                        policy_state.high_water_policy_epoch.max(p.policy_epoch);
                    for h in &p.held_releases {
                        policy_state.held_releases.insert(h.clone());
                    }
                }
                let reason = parsed
                    .as_ref()
                    .and_then(|p| p.hold_reason.as_deref())
                    .unwrap_or(&code);
                policy_state.record_hold(
                    &rec.listing_id,
                    Some(&rec.version),
                    Some(&rec.artifact_sha256),
                    Some(&rec.manifest_digest_sha256),
                    Some(reason),
                );
                let _ = self.save_policy_state(&policy_state);
                self.mark_plugin_held_if_installed(
                    &rec.listing_id,
                    Some(&rec.version),
                    Some(reason),
                );
                return Err(format!("MARKET_RELEASE_HELD:{reason}"));
            }
            let lower = code.to_ascii_lowercase();
            if lower.contains("revok")
                || lower.contains("refund")
                || lower.contains("withdraw")
                || lower.contains("dispute")
            {
                if let Some(ref p) = parsed {
                    policy_state.high_water_policy_epoch =
                        policy_state.high_water_policy_epoch.max(p.policy_epoch);
                }
                policy_state.revoked_listings.insert(rec.listing_id.clone());
                let _ = self.save_policy_state(&policy_state);
                self.mark_plugin_revoked_if_installed(&rec.listing_id);
            }
            return Err(format!("MARKET_AUTHORIZATION_DENIED:{code}"));
        }
        if grant_resp_raw.status != 200 {
            return Err(format!(
                "MARKET_GRANT_REQUEST_FAILED: HTTP {}",
                grant_resp_raw.status
            ));
        }
        let grant_resp: GrantAcquireResponse = serde_json::from_slice(&grant_resp_raw.body)
            .map_err(|e| format!("MARKET_GRANT_PARSE: {e}"))?;
        if grant_resp.held || grant_resp.quarantined {
            policy_state.high_water_policy_epoch = policy_state
                .high_water_policy_epoch
                .max(grant_resp.policy_epoch);
            for h in &grant_resp.held_releases {
                policy_state.held_releases.insert(h.clone());
            }
            let reason = grant_resp
                .hold_reason
                .as_deref()
                .or(grant_resp.reason_code.as_deref())
                .unwrap_or("emergency_security_hold");
            policy_state.record_hold(
                &rec.listing_id,
                Some(&rec.version),
                Some(&rec.artifact_sha256),
                Some(&rec.manifest_digest_sha256),
                Some(reason),
            );
            let _ = self.save_policy_state(&policy_state);
            self.mark_plugin_held_if_installed(&rec.listing_id, Some(&rec.version), Some(reason));
            return Err(format!("MARKET_RELEASE_HELD:{reason}"));
        }
        if grant_resp.status != "authorized" {
            let code = grant_resp
                .reason_code
                .unwrap_or_else(|| "authorization_required".to_string());
            if reason_indicates_hold(&code) {
                policy_state.high_water_policy_epoch = policy_state
                    .high_water_policy_epoch
                    .max(grant_resp.policy_epoch);
                policy_state.record_hold(
                    &rec.listing_id,
                    Some(&rec.version),
                    Some(&rec.artifact_sha256),
                    Some(&rec.manifest_digest_sha256),
                    Some(&code),
                );
                let _ = self.save_policy_state(&policy_state);
                self.mark_plugin_held_if_installed(
                    &rec.listing_id,
                    Some(&rec.version),
                    Some(&code),
                );
                return Err(format!("MARKET_RELEASE_HELD:{code}"));
            }
            let lower = code.to_ascii_lowercase();
            if lower.contains("revok")
                || lower.contains("refund")
                || lower.contains("withdraw")
                || lower.contains("dispute")
            {
                policy_state.high_water_policy_epoch = policy_state
                    .high_water_policy_epoch
                    .max(grant_resp.policy_epoch);
                policy_state.revoked_listings.insert(rec.listing_id.clone());
                let _ = self.save_policy_state(&policy_state);
                self.mark_plugin_revoked_if_installed(&rec.listing_id);
            }
            return Err(format!("MARKET_AUTHORIZATION_DENIED:{code}"));
        }

        let release_sig: [u8; 64] = decode_hex(
            grant_resp
                .release_signature_hex
                .as_deref()
                .ok_or_else(|| "MARKET_RELEASE_SIGNATURE_MISSING".to_string())?,
        )
        .map_err(|_| "MARKET_RELEASE_SIGNATURE".to_string())?
        .try_into()
        .map_err(|_| "MARKET_RELEASE_SIGNATURE".to_string())?;
        let grant_sig: [u8; 64] = decode_hex(
            grant_resp
                .grant_signature_hex
                .as_deref()
                .ok_or_else(|| "MARKET_GRANT_SIGNATURE_MISSING".to_string())?,
        )
        .map_err(|_| "MARKET_GRANT_SIGNATURE".to_string())?
        .try_into()
        .map_err(|_| "MARKET_GRANT_SIGNATURE".to_string())?;
        let proof = Proof {
            release_signature: release_sig,
            grant_signature: grant_sig,
            issued_at: grant_resp.issued_at,
            expires_at: grant_resp.expires_at,
        };

        let now = self.now_secs();
        if session.expires_at > 0 && now >= session.expires_at {
            return Err("MARKET_SESSION_EXPIRED".to_string());
        }
        let effective_epoch = grant_resp.policy_epoch.max(rec.policy_epoch);
        let effective_policy_exp = if grant_resp.policy_expires_at > 0 {
            grant_resp.policy_expires_at
        } else {
            now.saturating_add(3600)
        };
        let req = Request {
            listing_revision: rec.listing_revision,
            publisher_id: &rec.publisher_id,
            host_api: &rec.host_api,
            dependencies_sha256: deps,
            active_listing: Some(&rec.listing_id),
            selected_manifest_sha256: &rec.manifest_digest_sha256,
            target: &rec.target,
            policy_epoch: effective_epoch,
            policy_expires_at: effective_policy_exp,
            now,
            github_user_id: session.github_user_id,
            device_key_sha256: device_sha,
            challenge,
            operation: Operation::Run,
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
            .any(|a| a == &rec.host_api)
        {
            policy.supported_host_apis.push(rec.host_api.clone());
        }

        let decision = match self.config.pins.as_ref() {
            Some(pins) => {
                marketplace::admit_with_pins(pins, &req, manifest, artifact_bytes, &proof, &policy)
            }
            None => marketplace::admit(&req, manifest, artifact_bytes, &proof, &policy),
        };
        if !decision.admitted {
            return Err(format!(
                "MARKET_ADMISSION_DENIED:{}:{}",
                decision.reason_code, decision.detail
            ));
        }

        policy_state.consumed_challenges.insert(challenge_hex);
        policy_state.high_water_policy_epoch =
            policy_state.high_water_policy_epoch.max(effective_epoch);
        self.save_policy_state(&policy_state)?;
        Ok((decision, challenge, now))
    }

    /// ONE admitted `decapod.plugin.rpc.v1` execution host (`#2816`).
    ///
    /// Used by BOTH explicit `decapod plugin run` and automatic routing of
    /// extracted commands/RPCs from `lib.rs`.
    /// - Binds invocation to selected worktree, exact verified executable &
    ///   resources, allowed capability, and fresh runtime grant.
    /// - Launches from a private immutable `0500` ephemeral copy whose SHA-256
    ///   is verified immediately before spawn, proving exact bytes launched
    ///   match admitted SHA-256 even across concurrent update and removal!
    /// - Enforces scrubbed env, default-deny zero egress, hard wall-time
    ///   deadline, cancellation, bounded stdout/stderr, and `grants_readiness=false`.
    /// - Re-verifies revocation/refund scope AFTER execution BEFORE accepting
    ///   the result (withholding results if revoked/refunded mid-flight!).
    /// - Persists an independent append-only `decapod.plugin-run-receipt.v1`
    ///   verifiable offline after uninstall or revocation.
    pub fn run_plugin(
        &self,
        listing_id: &str,
        options: PluginRunOptions,
    ) -> Result<PluginRunOutcome, String> {
        let started = Instant::now();
        check_cancelled(options.cancel.as_deref())?;

        if !options.worktree_path.is_dir() {
            return Err(format!(
                "MARKET_RUN_INVALID_WORKTREE: `{}` is not an existing directory",
                options.worktree_path.display()
            ));
        }
        let worktree_canon = canonicalize_or_normalize(&options.worktree_path);

        let (effective_params, operation) =
            bind_run_operation(&options.method, options.params, options.operation)?;

        let session = self.load_session().ok_or_else(|| {
            "MARKET_AUTH_REQUIRED: run `decapod marketplace login` first".to_string()
        })?;
        let now_pre = self.now_secs();
        if session.expires_at > 0 && now_pre >= session.expires_at {
            return Err("MARKET_SESSION_EXPIRED".to_string());
        }

        // Snapshot exact installed bytes + manifest + resources under short listing lock
        // so concurrent update/removal cannot cause partial reads or TOCTOU swaps!
        let (rec, manifest, artifact_bytes, resource_blobs) = {
            let _listing_lock = self.acquire_listing_lock(listing_id)?;
            let policy_state = self.load_policy_state();
            if policy_state.revoked_listings.contains(listing_id) {
                return Err("MARKET_RELEASE_REVOKED".to_string());
            }
            let state = self
                .load_installed_plugin(listing_id)
                .ok_or_else(|| format!("MARKET_PLUGIN_NOT_INSTALLED: `{listing_id}`"))?;
            if state.revoked {
                return Err("MARKET_RELEASE_REVOKED".to_string());
            }
            if state.installed_for_github_user_id != session.github_user_id
                || state.device_key_sha256_hex != session.device_key_sha256_hex
            {
                return Err("MARKET_ACCOUNT_MISMATCH".to_string());
            }
            let rec = state
                .versions
                .get(&state.active_version)
                .ok_or_else(|| "MARKET_ACTIVE_RELEASE_RECORD_MISSING".to_string())?
                .clone();
            if state.held
                || state.held_versions.contains(&rec.version)
                || policy_state.is_release_held(
                    &rec.listing_id,
                    &rec.version,
                    Some(&rec.artifact_sha256),
                    Some(&rec.manifest_digest_sha256),
                )
            {
                return Err(format!(
                    "MARKET_RELEASE_HELD: `{}`@{} is quarantined under an emergency security hold",
                    rec.listing_id, rec.version
                ));
            }
            if policy_state.revoked_digests.contains(&rec.artifact_sha256)
                || policy_state
                    .revoked_digests
                    .contains(&rec.manifest_digest_sha256)
            {
                return Err("MARKET_RELEASE_REVOKED".to_string());
            }
            let rel_dir = self.release_dir(listing_id, &state.active_version)?;
            let manifest: ExtensionManifest = serde_json::from_slice(
                &fs::read(rel_dir.join("manifest.json"))
                    .map_err(|e| format!("MARKET_MANIFEST_READ: {e}"))?,
            )
            .map_err(|e| format!("MARKET_MANIFEST_PARSE: {e}"))?;
            let artifact_bytes = fs::read(rel_dir.join("artifact.bin"))
                .map_err(|e| format!("MARKET_ARTIFACT_READ: {e}"))?;
            let actual_sha = encode_hex_lower(&Sha256::digest(&artifact_bytes));
            if actual_sha != rec.artifact_sha256 || actual_sha != manifest.artifact_sha256 {
                return Err("MARKET_RUN_ARTIFACT_TAMPERED".to_string());
            }
            let mut resource_blobs: BTreeMap<String, (PathBuf, Vec<u8>)> = BTreeMap::new();
            for (rel_path, expected_sha) in &rec.resource_digests {
                let clean = sanitize_relative_resource_path(rel_path)?;
                let bytes = fs::read(rel_dir.join("resources").join(&clean))
                    .map_err(|e| format!("MARKET_RUN_RESOURCE_MISSING: `{rel_path}`: {e}"))?;
                if encode_hex_lower(&Sha256::digest(&bytes)) != *expected_sha {
                    return Err(format!("MARKET_RUN_RESOURCE_TAMPERED: `{rel_path}`"));
                }
                resource_blobs.insert(rel_path.clone(), (clean, bytes));
            }
            (rec, manifest, artifact_bytes, resource_blobs)
        };

        // Pre-execution fresh runtime grant & dual-root admission over the exact bytes!
        let (pre_decision, pre_challenge, _) = self.request_and_admit_runtime_grant(
            &session,
            &rec,
            &manifest,
            &artifact_bytes,
            "pre_exec",
            options.cancel.as_deref(),
        )?;

        let (wall_ms, max_out, sandbox_label) = match &manifest.carrier {
            ExtensionCarrier::ScrubbedStdioJsonRpc {
                timeout_ms,
                max_payload_bytes,
                required_sandbox,
                env_scrubbed,
                ..
            } => {
                if !env_scrubbed {
                    return Err("MARKET_RUN_ENV_SCRUBBING_REQUIRED".to_string());
                }
                let mut wall = (*timeout_ms).min(manifest.resource_bounds.max_wall_ms);
                if let Some(caller_ms) = options.timeout_ms {
                    wall = wall.min(caller_ms.max(1));
                }
                let out_cap = (*max_payload_bytes)
                    .min(manifest.resource_bounds.max_output_bytes)
                    .min(MAX_PLUGIN_RPC_PAYLOAD_BYTES);
                (wall, out_cap, format!("{required_sandbox:?}"))
            }
            ExtensionCarrier::WasmComponentWasip2 { .. } => {
                return Err("MARKET_RUN_WASM_CARRIER_UNSUPPORTED_FOR_NATIVE_EXEC".to_string());
            }
        };

        // Build & strictly validate `decapod.plugin.rpc.v1` request envelope.
        let req_id = format!("run-{}", &encode_hex_lower(&pre_challenge)[..12]);
        let rpc_request = PluginRpcRequest {
            jsonrpc: "2.0".to_string(),
            protocol_schema: PLUGIN_RPC_SCHEMA.to_string(),
            id: req_id.clone(),
            method: options.method.clone(),
            params: effective_params,
        };
        rpc_request.validate()?;
        let req_bytes =
            serde_json::to_vec(&rpc_request).map_err(|e| format!("MARKET_RUN_REQ_ENCODE: {e}"))?;
        let req_str = String::from_utf8_lossy(&req_bytes);
        detect_plaintext_secret_violation("plugin_run_request", &req_str)
            .map_err(|e| format!("MARKET_RUN_REQUEST_SECRET_LEAK: {e}"))?;
        let request_digest_sha256 = encode_hex_lower(&Sha256::digest(&req_bytes));

        // Stage exact verified bytes into a private 0700 ephemeral execution dir
        // with mode 0500 (immutable read+exec) — decoupled from `plugins/<id>` so
        // concurrent update or removal CANNOT swap bytes being launched!
        struct ExecDirGuard(PathBuf);
        impl Drop for ExecDirGuard {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let exec_nonce = TMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let exec_dir = self.runtime_exec_dir().join(format!(
            "exec-{}-{}-{}",
            std::process::id(),
            exec_nonce,
            &encode_hex_lower(&pre_challenge)[..8]
        ));
        fs::create_dir_all(&exec_dir).map_err(|e| format!("MARKET_RUN_EXEC_MKDIR: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&exec_dir, fs::Permissions::from_mode(0o700));
        }
        let _exec_guard = ExecDirGuard(exec_dir.clone());

        let exec_bin = exec_dir.join("plugin.bin");
        {
            let mut f =
                fs::File::create(&exec_bin).map_err(|e| format!("MARKET_RUN_EXEC_CREATE: {e}"))?;
            f.write_all(&artifact_bytes)
                .map_err(|e| format!("MARKET_RUN_EXEC_WRITE: {e}"))?;
            let _ = f.sync_all();
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&exec_bin, fs::Permissions::from_mode(0o500))
                .map_err(|e| format!("MARKET_RUN_EXEC_CHMOD: {e}"))?;
        }
        let res_exec_dir = exec_dir.join("resources");
        fs::create_dir_all(&res_exec_dir).map_err(|e| format!("MARKET_RUN_RES_MKDIR: {e}"))?;
        for (clean_rel, bytes) in resource_blobs.values() {
            let dst = res_exec_dir.join(clean_rel);
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("MARKET_RUN_RES_MKDIR: {e}"))?;
            }
            fs::write(&dst, bytes).map_err(|e| format!("MARKET_RUN_RES_WRITE: {e}"))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&dst, fs::Permissions::from_mode(0o400));
            }
        }

        // Re-verify exact bytes on the immutable exec path immediately before spawn!
        let launched_bytes =
            fs::read(&exec_bin).map_err(|e| format!("MARKET_RUN_PRELAUNCH_READ: {e}"))?;
        let launched_bytes_sha256 = encode_hex_lower(&Sha256::digest(&launched_bytes));
        if launched_bytes_sha256 != rec.artifact_sha256
            || launched_bytes_sha256 != pre_decision.artifact_sha256
        {
            return Err("MARKET_RUN_PRELAUNCH_DIGEST_MISMATCH".to_string());
        }

        // Spawn confined, env-scrubbed, zero-egress child process.
        let egress_denied = manifest.egress_policy.default_deny
            && manifest.egress_policy.allowed_https_hosts.is_empty();
        let mut cmd = Command::new(&exec_bin);
        cmd.current_dir(&exec_dir)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("LC_ALL", "C")
            .env("DECAPOD_PLUGIN_CONFINED", "1")
            .env("DECAPOD_PLUGIN_SANDBOX", &sandbox_label)
            .env(
                "DECAPOD_PLUGIN_WORKTREE_RO",
                worktree_canon.to_string_lossy().as_ref(),
            )
            .env(
                "DECAPOD_PLUGIN_RESOURCES_DIR",
                res_exec_dir.to_string_lossy().as_ref(),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if egress_denied {
            cmd.env("DECAPOD_PLUGIN_EGRESS", "deny")
                .env("HTTP_PROXY", "http://127.0.0.1:0")
                .env("HTTPS_PROXY", "http://127.0.0.1:0")
                .env("ALL_PROXY", "http://127.0.0.1:0")
                .env("NO_PROXY", "");
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("MARKET_RUN_SPAWN_FAILED: {e}"))?;

        // Drain stdout & stderr concurrently on bounded threads so large outputs never deadlock pipes.
        let child_stdout = child
            .stdout
            .take()
            .ok_or_else(|| "MARKET_RUN_NO_STDOUT".to_string())?;
        let child_stderr = child
            .stderr
            .take()
            .ok_or_else(|| "MARKET_RUN_NO_STDERR".to_string())?;
        let stdout_limit = max_out;
        let stdout_handle = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = child_stdout
                .take((stdout_limit as u64).saturating_add(1))
                .read_to_end(&mut buf);
            buf
        });
        let stderr_handle = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = child_stderr
                .take(MAX_PLUGIN_STDERR_BYTES as u64)
                .read_to_end(&mut buf);
            buf
        });

        if let Some(mut stdin) = child.stdin.take() {
            let mut line = req_bytes;
            line.push(b'\n');
            let _ = stdin.write_all(&line);
            let _ = stdin.flush();
        }

        // Fire deterministic mid-flight test synchronization hook if configured.
        if let Some(ref hook) = options.on_after_spawn {
            hook();
        }

        let deadline = Instant::now() + Duration::from_millis(wall_ms);
        let status = loop {
            if options
                .cancel
                .as_deref()
                .is_some_and(|c| c.load(Ordering::SeqCst))
            {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_handle.join();
                let _ = stderr_handle.join();
                return Err("MARKET_RUN_CANCELLED".to_string());
            }
            match child.try_wait() {
                Ok(Some(st)) => break st,
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        let _ = stdout_handle.join();
                        let _ = stderr_handle.join();
                        return Err(format!(
                            "MARKET_RUN_TIMEOUT: plugin exceeded wall bound ({wall_ms}ms)"
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("MARKET_RUN_WAIT_FAILED: {e}"));
                }
            }
        };

        let stdout_buf = stdout_handle
            .join()
            .map_err(|_| "MARKET_RUN_STDOUT_THREAD_PANIC".to_string())?;
        let stderr_buf = stderr_handle
            .join()
            .map_err(|_| "MARKET_RUN_STDERR_THREAD_PANIC".to_string())?;

        if stdout_buf.len() > max_out {
            return Err(format!(
                "MARKET_RUN_OUTPUT_LIMIT_EXCEEDED: stdout exceeded {max_out} bytes"
            ));
        }
        if !status.success() {
            let err_snippet = String::from_utf8_lossy(&stderr_buf);
            return Err(format!(
                "MARKET_RUN_NONZERO_EXIT: status={status} stderr={}",
                err_snippet.trim()
            ));
        }

        let stdout_str = String::from_utf8(stdout_buf)
            .map_err(|_| "MARKET_RUN_NON_UTF8_RESPONSE".to_string())?;
        detect_plaintext_secret_violation("plugin_run_output", &stdout_str)
            .map_err(|e| format!("MARKET_RUN_SECRET_LEAK: {e}"))?;

        let resp: PluginRpcResponse = serde_json::from_str(stdout_str.trim())
            .map_err(|e| format!("MARKET_RUN_MALFORMED_RESPONSE: {e}"))?;
        if resp.jsonrpc != "2.0" || resp.protocol_schema != PLUGIN_RPC_SCHEMA || resp.id != req_id {
            return Err("MARKET_RUN_INVALID_PROTOCOL_ENVELOPE".to_string());
        }
        if resp.grants_readiness {
            return Err(
                "MARKET_RUN_GRANTS_READINESS_FORBIDDEN: plugin claimed grants_readiness=true"
                    .to_string(),
            );
        }
        if let Some(ref result_val) = resp.result
            && json_claims_forbidden_authority(result_val)
        {
            return Err(
                "MARKET_RUN_FORBIDDEN_SELF_AUTHORIZATION: plugin attempted to claim readiness, permissions, or validation authority"
                    .to_string(),
            );
        }
        validate_continuation_observe_delta_exchange(&rpc_request, &resp)?;
        if let Some(ref err_msg) = resp.error {
            return Err(format!("MARKET_RUN_PLUGIN_ERROR:{err_msg}"));
        }

        // CRITICAL (#2816 Mid-Run Refund Isolation & Pre-Delivery Hold Gate):
        // Re-verify local hold/revocation, active account identity, AND fresh post-execution
        // runtime grant BEFORE accepting/delivering the plugin's result or writing a run receipt!
        let current_session = self
            .load_session()
            .ok_or_else(|| "MARKET_RUN_REVOKED_MID_FLIGHT: session cleared mid-run".to_string())?;
        if current_session.github_user_id != session.github_user_id
            || current_session.device_key_sha256_hex != session.device_key_sha256_hex
        {
            return Err(
                "MARKET_RUN_REVOKED_MID_FLIGHT: account switched while run was in flight"
                    .to_string(),
            );
        }
        let post_policy = self.load_policy_state();
        if post_policy.is_release_held(
            &rec.listing_id,
            &rec.version,
            Some(&rec.artifact_sha256),
            Some(&rec.manifest_digest_sha256),
        ) || self
            .load_installed_plugin(&rec.listing_id)
            .is_some_and(|s| s.held || s.held_versions.contains(&rec.version))
        {
            return Err(
                "MARKET_RUN_HELD_MID_FLIGHT: release quarantined under emergency security hold while run was in flight; result withheld with zero receipt"
                    .to_string(),
            );
        }
        if post_policy.revoked_listings.contains(&rec.listing_id)
            || post_policy.revoked_digests.contains(&rec.artifact_sha256)
            || self
                .load_installed_plugin(&rec.listing_id)
                .is_some_and(|s| s.revoked)
        {
            return Err(
                "MARKET_RUN_REVOKED_MID_FLIGHT: plugin revoked locally while run was in flight"
                    .to_string(),
            );
        }

        let (post_decision, post_challenge, post_now) = self
            .request_and_admit_runtime_grant(
                &current_session,
                &rec,
                &manifest,
                &artifact_bytes,
                "post_exec",
                options.cancel.as_deref(),
            )
            .map_err(|e| {
                if e.contains("MARKET_RELEASE_HELD") {
                    format!("MARKET_RUN_HELD_MID_FLIGHT:{e}")
                } else {
                    format!("MARKET_RUN_REVOKED_MID_FLIGHT:{e}")
                }
            })?;

        let response_bytes =
            serde_json::to_vec(&resp).map_err(|e| format!("MARKET_RUN_RESP_ENCODE: {e}"))?;
        let response_digest_sha256 = encode_hex_lower(&Sha256::digest(&response_bytes));

        let receipt_id = format!(
            "run-{}-{}",
            sanitize_path_id(&rec.listing_id)?,
            &encode_hex_lower(&Sha256::digest(format!(
                "{}:{}:{}:{}:{}",
                rec.listing_id,
                rec.version,
                launched_bytes_sha256,
                request_digest_sha256,
                encode_hex_lower(&post_challenge)
            )))[..16]
        );
        let mut run_receipt = OfflinePluginRunReceipt {
            schema: PLUGIN_RUN_RECEIPT_SCHEMA.to_string(),
            receipt_id: receipt_id.clone(),
            recorded_at: post_now,
            listing_id: rec.listing_id.clone(),
            extension_id: rec.extension_id.clone(),
            version: rec.version.clone(),
            target: rec.target.clone(),
            carrier: rec.carrier.clone(),
            artifact_sha256: rec.artifact_sha256.clone(),
            launched_bytes_sha256: launched_bytes_sha256.clone(),
            manifest_digest_sha256: rec.manifest_digest_sha256.clone(),
            resource_digests: rec.resource_digests.clone(),
            worktree_path: worktree_canon.display().to_string(),
            method: options.method.clone(),
            operation: operation.clone(),
            request_digest_sha256,
            response_digest_sha256,
            github_user_id: current_session.github_user_id,
            device_key_sha256_hex: current_session.device_key_sha256_hex.clone(),
            policy_epoch: post_decision.policy_epoch,
            artifact_state: PluginArtifactState::AdmittedInstalledRelease,
            admission_decision: post_decision,
            post_exec_verified: true,
            env_scrubbed: true,
            egress_denied,
            grants_readiness: false,
            receipt_digest_sha256: String::new(),
        };
        run_receipt.receipt_digest_sha256 = compute_run_receipt_digest(&run_receipt)?;
        let receipt_bytes = serde_json::to_vec_pretty(&run_receipt)
            .map_err(|e| format!("MARKET_RUN_RECEIPT_SERIALIZE: {e}"))?;
        atomic_write_bytes(
            &self.run_receipts_dir().join(format!("{receipt_id}.json")),
            &receipt_bytes,
            true,
        )?;

        Ok(PluginRunOutcome {
            schema: "decapod.plugin-run-outcome.v1".to_string(),
            listing_id: rec.listing_id,
            extension_id: rec.extension_id,
            version: rec.version,
            target: rec.target,
            worktree_path: worktree_canon.display().to_string(),
            method: options.method,
            operation,
            artifact_sha256: rec.artifact_sha256,
            launched_bytes_sha256,
            receipt_id,
            artifact_state: PluginArtifactState::AdmittedInstalledRelease,
            elapsed_ms: started.elapsed().as_millis() as u64,
            response: resp,
            grants_readiness: false,
        })
    }

    /// Verify a retained install (`rcpt-...`) OR run (`run-...`) receipt
    /// strictly OFFLINE with zero execution, zero network calls, and zero
    /// filesystem mutation (`decapod plugin verify-receipt <id>`, `#2816`).
    pub fn verify_receipt_offline(
        &self,
        receipt_id: &str,
    ) -> Result<RunReceiptVerificationReport, String> {
        verify_receipt_offline_in_store(&self.config.store_root, receipt_id)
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
        let run_receipts_count = fs::read_dir(self.run_receipts_dir())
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
            held_releases_count: policy.held_releases.len(),
            held_digests_count: policy.held_digests.len(),
            installed_plugins: installed,
            receipts_count,
            run_receipts_count,
            offline_exposure_disclosure: OfflineExposureDisclosure::for_policy_epoch(
                policy.high_water_policy_epoch,
            ),
            grants_readiness: false,
        }
    }

    /// Replay an independent offline install receipt with ZERO network access,
    /// succeeding even after `remove()` has deleted the installed binary.
    pub fn replay_offline_receipt(&self, receipt_id: &str) -> Result<ReceiptReplayReport, String> {
        replay_offline_receipt_in_store(&self.config.store_root, receipt_id)
    }
}

/// Keep large payloads out of argv. The final RPC envelope has its own size check.
pub(crate) fn parse_run_params(
    raw: Option<&str>,
    stdin: impl Read,
) -> Result<serde_json::Value, String> {
    let mut buffer = Vec::new();
    let bytes = match raw {
        None => return Ok(serde_json::json!({})),
        Some("-") => {
            stdin
                .take(MAX_PLUGIN_RPC_PAYLOAD_BYTES as u64 + 1)
                .read_to_end(&mut buffer)
                .map_err(|e| format!("MARKET_RUN_PARAMS_READ_FAILED: {e}"))?;
            buffer.as_slice()
        }
        Some(text) => text.as_bytes(),
    };
    if bytes.len() > MAX_PLUGIN_RPC_PAYLOAD_BYTES {
        return Err("PLUGIN_RPC_PAYLOAD_TOO_LARGE".into());
    }
    serde_json::from_slice(bytes).map_err(|e| format!("MARKET_RUN_INVALID_PARAMS_JSON: {e}"))
}

// Bind the operation recorded in the receipt to the one actually dispatched.
// Legacy routes already supply an envelope, whereas CLI users can pass just the payload.
fn bind_run_operation(
    method: &str,
    params: serde_json::Value,
    requested: Option<String>,
) -> Result<(serde_json::Value, Option<String>), String> {
    if !matches!(method, "observe_delta" | "observe_graph") {
        if requested.is_some() {
            return Err("MARKET_RUN_OPERATION_REQUIRES_OBSERVATION".into());
        }
        return Ok((params, None));
    }
    if let Some(operation) = params.get("operation")
        && (params.get("payload").is_some() || requested.is_none())
    {
        let actual = operation
            .as_str()
            .filter(|name| !name.is_empty() && name.trim() == *name)
            .ok_or("MARKET_RUN_INVALID_OPERATION")?;
        if requested.as_deref().is_some_and(|name| name != actual) {
            return Err("MARKET_RUN_OPERATION_MISMATCH".into());
        }
        let actual = actual.to_owned();
        return Ok((params, Some(actual)));
    }
    if let Some(name) = requested {
        if name.trim().is_empty() || name.trim() != name {
            return Err("MARKET_RUN_INVALID_OPERATION".into());
        }
        return Ok((
            serde_json::json!({
                "payload_schema": "decapod.official.operation.v1",
                "operation": name,
                "payload": params,
            }),
            Some(name),
        ));
    }
    Ok((params, None))
}

fn json_claims_forbidden_authority(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                let lower = k.to_ascii_lowercase();
                if matches!(
                    lower.as_str(),
                    "grants_readiness"
                        | "authorizes_runtime"
                        | "publication_ready"
                        | "project_ready"
                        | "self_validated"
                        | "grants_permission"
                ) && v.as_bool() == Some(true)
                {
                    return true;
                }
                if json_claims_forbidden_authority(v) {
                    return true;
                }
            }
            false
        }
        serde_json::Value::Array(items) => items.iter().any(json_claims_forbidden_authority),
        _ => false,
    }
}

pub fn compute_run_receipt_digest(receipt: &OfflinePluginRunReceipt) -> Result<String, String> {
    #[derive(Serialize)]
    struct RunReceiptDigestPayload<'a> {
        schema: &'a str,
        receipt_id: &'a str,
        recorded_at: u64,
        listing_id: &'a str,
        extension_id: &'a str,
        version: &'a str,
        target: &'a str,
        carrier: &'a str,
        artifact_sha256: &'a str,
        launched_bytes_sha256: &'a str,
        manifest_digest_sha256: &'a str,
        resource_digests: &'a BTreeMap<String, String>,
        worktree_path: &'a str,
        method: &'a str,
        operation: Option<&'a str>,
        request_digest_sha256: &'a str,
        response_digest_sha256: &'a str,
        github_user_id: u64,
        device_key_sha256_hex: &'a str,
        policy_epoch: u64,
        artifact_state: PluginArtifactState,
        admission_decision: &'a MarketplaceAdmissionDecision,
        post_exec_verified: bool,
        env_scrubbed: bool,
        egress_denied: bool,
        grants_readiness: bool,
    }
    let payload = serde_json::to_vec(&RunReceiptDigestPayload {
        schema: &receipt.schema,
        receipt_id: &receipt.receipt_id,
        recorded_at: receipt.recorded_at,
        listing_id: &receipt.listing_id,
        extension_id: &receipt.extension_id,
        version: &receipt.version,
        target: &receipt.target,
        carrier: &receipt.carrier,
        artifact_sha256: &receipt.artifact_sha256,
        launched_bytes_sha256: &receipt.launched_bytes_sha256,
        manifest_digest_sha256: &receipt.manifest_digest_sha256,
        resource_digests: &receipt.resource_digests,
        worktree_path: &receipt.worktree_path,
        method: &receipt.method,
        operation: receipt.operation.as_deref(),
        request_digest_sha256: &receipt.request_digest_sha256,
        response_digest_sha256: &receipt.response_digest_sha256,
        github_user_id: receipt.github_user_id,
        device_key_sha256_hex: &receipt.device_key_sha256_hex,
        policy_epoch: receipt.policy_epoch,
        artifact_state: receipt.artifact_state,
        admission_decision: &receipt.admission_decision,
        post_exec_verified: receipt.post_exec_verified,
        env_scrubbed: receipt.env_scrubbed,
        egress_denied: receipt.egress_denied,
        grants_readiness: receipt.grants_readiness,
    })
    .map_err(|e| format!("MARKET_RUN_RECEIPT_DIGEST_ENCODE: {e}"))?;
    Ok(encode_hex_lower(&Sha256::digest(&payload)))
}

/// Strictly read-only offline verification of either a plugin run receipt
/// (`run-...`, `decapod.plugin-run-receipt.v1`) or an install receipt
/// (`rcpt-...`, `decapod.marketplace-install-receipt.v1`).
/// Performs ZERO execution, ZERO network calls, and ZERO filesystem writes!
pub fn verify_receipt_offline_in_store(
    store_root: &Path,
    receipt_id: &str,
) -> Result<RunReceiptVerificationReport, String> {
    let safe_id = sanitize_path_id(receipt_id)?;
    let run_path = store_root
        .join("run-receipts")
        .join(format!("{safe_id}.json"));
    let policy_state: LocalPolicyState = fs::read(store_root.join("policy_state.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();

    if run_path.is_file() {
        let raw = fs::read(&run_path).map_err(|e| format!("MARKET_RECEIPT_READ: {e}"))?;
        let receipt: OfflinePluginRunReceipt =
            serde_json::from_slice(&raw).map_err(|e| format!("MARKET_RECEIPT_PARSE: {e}"))?;
        let expected_digest = compute_run_receipt_digest(&receipt)?;
        let digest_ok = receipt.receipt_digest_sha256 == expected_digest;
        let invariants_ok = receipt.schema == PLUGIN_RUN_RECEIPT_SCHEMA
            && !receipt.grants_readiness
            && receipt.artifact_state == PluginArtifactState::AdmittedInstalledRelease
            && receipt.admission_decision.admitted
            && !receipt.admission_decision.grants_readiness
            && receipt.post_exec_verified
            && receipt.env_scrubbed
            && receipt.launched_bytes_sha256 == receipt.artifact_sha256
            && receipt.admission_decision.artifact_sha256 == receipt.artifact_sha256
            && receipt.admission_decision.manifest_digest_sha256 == receipt.manifest_digest_sha256;
        let valid = digest_ok && invariants_ok;
        let plugin_dir = store_root
            .join("plugins")
            .join(sanitize_path_id(&receipt.listing_id)?);
        let binary_still_installed = plugin_dir
            .join("releases")
            .join(sanitize_path_id(&receipt.version)?)
            .join("artifact.bin")
            .is_file();
        let plugin_currently_revoked = policy_state.revoked_listings.contains(&receipt.listing_id)
            || policy_state
                .revoked_digests
                .contains(&receipt.artifact_sha256);
        let plugin_currently_held = policy_state.is_release_held(
            &receipt.listing_id,
            &receipt.version,
            Some(&receipt.artifact_sha256),
            Some(&receipt.manifest_digest_sha256),
        );
        return Ok(RunReceiptVerificationReport {
            receipt_id: receipt.receipt_id,
            receipt_kind: "plugin_run".to_string(),
            valid,
            offline_verified: true,
            binary_still_installed,
            plugin_currently_revoked,
            plugin_currently_held,
            satisfies_other_runs: false,
            executions_performed: 0,
            network_calls: 0,
            mutated_state: false,
            reason: if valid {
                "offline run receipt digest, exact launched-byte SHA-256, and post-exec admission invariants verified with zero execution, network, or state mutation".to_string()
            } else {
                "MARKET_RUN_RECEIPT_TAMPERED_OR_INVALID".to_string()
            },
            listing_id: receipt.listing_id,
            version: receipt.version,
            artifact_sha256: receipt.artifact_sha256,
            launched_bytes_sha256: Some(receipt.launched_bytes_sha256),
            artifact_state: receipt.artifact_state,
            offline_exposure_disclosure: OfflineExposureDisclosure::for_policy_epoch(
                policy_state.high_water_policy_epoch,
            ),
            grants_readiness: false,
        });
    }

    let install_rep = replay_offline_receipt_in_store(store_root, receipt_id)?;
    let plugin_currently_revoked = policy_state
        .revoked_listings
        .contains(&install_rep.listing_id)
        || policy_state
            .revoked_digests
            .contains(&install_rep.artifact_sha256);
    let plugin_currently_held = policy_state.is_release_held(
        &install_rep.listing_id,
        &install_rep.version,
        Some(&install_rep.artifact_sha256),
        None,
    );
    Ok(RunReceiptVerificationReport {
        receipt_id: install_rep.receipt_id,
        receipt_kind: "marketplace_install".to_string(),
        valid: install_rep.valid,
        offline_verified: true,
        binary_still_installed: install_rep.binary_still_installed,
        plugin_currently_revoked,
        plugin_currently_held,
        satisfies_other_runs: false,
        executions_performed: 0,
        network_calls: 0,
        mutated_state: false,
        reason: install_rep.reason,
        listing_id: install_rep.listing_id,
        version: install_rep.version,
        artifact_sha256: install_rep.artifact_sha256,
        launched_bytes_sha256: None,
        artifact_state: PluginArtifactState::AdmittedInstalledRelease,
        offline_exposure_disclosure: OfflineExposureDisclosure::for_policy_epoch(
            policy_state.high_water_policy_epoch,
        ),
        grants_readiness: false,
    })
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
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        resource_digests: &'a BTreeMap<String, String>,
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
        resource_digests: &receipt.resource_digests,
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
    fn run_params_are_bounded_and_require_one_json_value() {
        let sample = r#"{"task":"handoff"}"#;
        assert_eq!(
            parse_run_params(Some("-"), sample.as_bytes()),
            parse_run_params(Some(sample), std::io::empty())
        );
        assert_eq!(
            parse_run_params(None, std::io::empty()).unwrap(),
            serde_json::json!({})
        );
        for invalid in ["", "[] {}", "bad"] {
            assert!(parse_run_params(Some("-"), invalid.as_bytes()).is_err());
        }
        assert_eq!(
            parse_run_params(Some("-"), std::io::repeat(b' ')).unwrap_err(),
            "PLUGIN_RPC_PAYLOAD_TOO_LARGE"
        );
    }

    #[test]
    fn run_operation_matches_envelope_and_receipt() {
        let name = Some("handoff.compile".to_string());
        let payload = serde_json::json!({"repo":"example"});
        let (envelope, recorded) =
            bind_run_operation("observe_delta", payload.clone(), name.clone()).unwrap();
        assert_eq!(recorded, name);
        assert_eq!(envelope["payload"], payload);
        for explicit in [None, name.clone()] {
            let (wire, op) =
                bind_run_operation("observe_delta", envelope.clone(), explicit).unwrap();
            assert_eq!(wire, envelope);
            assert_eq!(op, name);
        }
        assert_eq!(
            bind_run_operation("observe_delta", envelope, Some("other".into())).unwrap_err(),
            "MARKET_RUN_OPERATION_MISMATCH"
        );
        assert!(bind_run_operation("health", payload, name).is_err());
    }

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
