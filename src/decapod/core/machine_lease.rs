//! Per-Repository Minimal Machine Authorization & Offline Ed25519 Signed Lease
//! Verification (`DecapodLabs/decapod#2775`).
//!
//! Privacy & strict minimal-data invariants:
//! - Outbound license-authorization requests (`MachineAuthRequest`) transmit
//!   ONLY 8 neutral fields: `repo_slug`, `git_host`, `git_actor`, `machine_id`
//!   (domain-separated SHA-256), `os_arch`, `client_version`, `is_ci`,
//!   `write_intent`. NEVER transmits source code, diffs, prompts, file trees,
//!   raw hardware UUIDs, or secrets.
//! - Offline signed leases are verified using Ed25519 against a host-pinned
//!   public key and cached strictly host-locally at `<project>.decapod/.local/lease.json`
//!   (never pushed to shared Git refs and never stored inside the source repo).
//! - Optional offline Ed25519 signed Site License bundles allow air-gapped
//!   organizations to authorize repositories with zero network access.
//! - Read-only CI validation and offline receipt replay ALWAYS remain permitted
//!   even on `slot_limit_reached`, expired leases, or offline operation.
//! - Strict public-repo neutrality: zero hardcoded commercial pricing; `action_url`
//!   is supplied solely by the configured authorization endpoint.

use crate::core::crypto_agility::{decode_hex, encode_hex_lower};
use crate::core::host_identity::{current_os_arch, detect_is_ci, resolve_host_identity};
use crate::core::marketplace::{http_request_bounded, validate_endpoint_url};
use crate::core::sidecar_state::{MachineDescriptor, MachineStatus, SidecarStateRepo};
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MACHINE_AUTH_REQUEST_SCHEMA: &str = "decapod.machine-auth-request.v1";
pub const MACHINE_AUTH_DECISION_SCHEMA: &str = "decapod.machine-auth-decision.v1";
pub const MACHINE_LEASE_SCHEMA: &str = "decapod.machine-lease.v1";
pub const SITE_LICENSE_SCHEMA: &str = "decapod.site-license.v1";
pub const MACHINES_STATUS_SCHEMA: &str = "decapod.machines-status.v1";

pub const MACHINE_LEASE_SIGNING_DOMAIN: &[u8] = b"decapod.machine-lease.v1\0";
pub const SITE_LICENSE_SIGNING_DOMAIN: &[u8] = b"decapod.site-license.v1\0";

pub const MACHINE_AUTH_ENDPOINT_ENV: &str = "DECAPOD_MACHINE_AUTH_ENDPOINT";
pub const SITE_LICENSE_PATH_ENV: &str = "DECAPOD_SITE_LICENSE_PATH";
pub const MACHINE_ALLOW_LOOPBACK_ENV: &str = "DECAPOD_MACHINE_AUTH_ALLOW_LOOPBACK_HTTP";

const MAX_AUTH_RESPONSE_BYTES: usize = 256 * 1024;

/// Optional `[machines]` section in `.decapod/config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MachinesConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_endpoint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_license_path: Option<String>,
    #[serde(default)]
    pub heartbeat_debounce_secs: u64,
}

impl MachinesConfig {
    pub fn is_default(&self) -> bool {
        self.auth_endpoint.is_none()
            && self.site_license_path.is_none()
            && self.heartbeat_debounce_secs == 0
    }
}

/// Operation class evaluated against machine slot authorization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MachineOperationIntent {
    SidecarWrite,
    ReadOnlyCiValidation,
    OfflineReceiptReplay,
}

/// Minimal 8-field authorization request (`#2775`).
///
/// Strictly forbids any source code, diffs, prompts, secrets, or extra fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MachineAuthRequest {
    pub repo_slug: String,
    pub git_host: String,
    pub git_actor: String,
    pub machine_id: String,
    pub os_arch: String,
    pub client_version: String,
    pub is_ci: bool,
    pub write_intent: bool,
}

/// Typed authorization status (strictly neutral technical terminology).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MachineAuthStatus {
    Authorized,
    SlotLimitReached,
    AuthorizationRequired,
    ReadOnlyPermitted,
    SiteLicenseAuthorized,
}

/// Ed25519-signed offline lease cached at `<project>.decapod/.local/lease.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedMachineLease {
    pub schema_version: String,
    pub lease_id: String,
    pub repo_slug: String,
    pub git_host: String,
    pub machine_id: String,
    pub policy_epoch: u64,
    pub issued_at_secs: u64,
    pub expires_at_secs: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot_limit: Option<u32>,
    pub key_id: String,
    pub signature_hex: String,
}

impl SignedMachineLease {
    pub fn canonical_signing_bytes(&self) -> Result<Vec<u8>, String> {
        let body = serde_json::to_vec(&(
            &self.schema_version,
            &self.lease_id,
            &self.repo_slug,
            &self.git_host,
            &self.machine_id,
            self.policy_epoch,
            self.issued_at_secs,
            self.expires_at_secs,
            self.slot_limit,
            &self.key_id,
        ))
        .map_err(|e| format!("MACHINE_LEASE_ENCODE: {e}"))?;
        let mut out = Vec::with_capacity(MACHINE_LEASE_SIGNING_DOMAIN.len() + body.len());
        out.extend_from_slice(MACHINE_LEASE_SIGNING_DOMAIN);
        out.extend_from_slice(&body);
        Ok(out)
    }

    pub fn verify_offline(
        &self,
        public_key_bytes: &[u8; 32],
        expected_repo_slug: &str,
        expected_machine_id: &str,
        min_policy_epoch: u64,
        now_secs: u64,
    ) -> Result<(), &'static str> {
        if self.schema_version != MACHINE_LEASE_SCHEMA {
            return Err("LEASE_SCHEMA_INVALID");
        }
        if *public_key_bytes == [0u8; 32] {
            return Err("LEASE_VERIFY_KEY_UNPROVISIONED");
        }
        if self.repo_slug != expected_repo_slug {
            return Err("LEASE_REPO_MISMATCH");
        }
        if self.machine_id != expected_machine_id {
            return Err("LEASE_MACHINE_MISMATCH");
        }
        if self.policy_epoch < min_policy_epoch {
            return Err("LEASE_POLICY_EPOCH_STALE");
        }
        if self.issued_at_secs > now_secs {
            return Err("LEASE_NOT_YET_VALID");
        }
        if now_secs >= self.expires_at_secs {
            return Err("LEASE_EXPIRED");
        }
        let sig = decode_hex(&self.signature_hex).map_err(|_| "LEASE_SIGNATURE_MALFORMED")?;
        if sig.len() != 64 {
            return Err("LEASE_SIGNATURE_MALFORMED");
        }
        let msg = self
            .canonical_signing_bytes()
            .map_err(|_| "LEASE_ENCODE_FAILED")?;
        UnparsedPublicKey::new(&ED25519, public_key_bytes)
            .verify(&msg, &sig)
            .map_err(|_| "LEASE_SIGNATURE_INVALID")
    }
}

/// Optional offline Ed25519-signed Site License bundle for air-gapped or
/// enterprise repository authorization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedSiteLicenseBundle {
    pub schema_version: String,
    pub bundle_id: String,
    pub organization: String,
    pub allowed_repo_slugs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_machines: Option<u32>,
    pub issued_at_secs: u64,
    pub expires_at_secs: u64,
    #[serde(default)]
    pub revoked_machine_ids: BTreeSet<String>,
    pub key_id: String,
    pub signature_hex: String,
}

impl SignedSiteLicenseBundle {
    pub fn canonical_signing_bytes(&self) -> Result<Vec<u8>, String> {
        let body = serde_json::to_vec(&(
            &self.schema_version,
            &self.bundle_id,
            &self.organization,
            &self.allowed_repo_slugs,
            self.max_machines,
            self.issued_at_secs,
            self.expires_at_secs,
            &self.revoked_machine_ids,
            &self.key_id,
        ))
        .map_err(|e| format!("SITE_LICENSE_ENCODE: {e}"))?;
        let mut out = Vec::with_capacity(SITE_LICENSE_SIGNING_DOMAIN.len() + body.len());
        out.extend_from_slice(SITE_LICENSE_SIGNING_DOMAIN);
        out.extend_from_slice(&body);
        Ok(out)
    }

    pub fn verify_offline(
        &self,
        public_key_bytes: &[u8; 32],
        repo_slug: &str,
        machine_id: &str,
        active_machine_count: usize,
        now_secs: u64,
    ) -> Result<(), &'static str> {
        if self.schema_version != SITE_LICENSE_SCHEMA {
            return Err("SITE_LICENSE_SCHEMA_INVALID");
        }
        if *public_key_bytes == [0u8; 32] {
            return Err("SITE_LICENSE_KEY_UNPROVISIONED");
        }
        if self.issued_at_secs > now_secs {
            return Err("SITE_LICENSE_NOT_YET_VALID");
        }
        if now_secs >= self.expires_at_secs {
            return Err("SITE_LICENSE_EXPIRED");
        }
        if self.revoked_machine_ids.contains(machine_id) {
            return Err("SITE_LICENSE_MACHINE_REVOKED");
        }
        let repo_matched = self.allowed_repo_slugs.iter().any(|pattern| {
            if pattern == "*" {
                true
            } else if let Some(prefix) = pattern.strip_suffix("/*") {
                repo_slug
                    .split_once('/')
                    .is_some_and(|(org, _)| org.eq_ignore_ascii_case(prefix))
            } else {
                pattern.eq_ignore_ascii_case(repo_slug)
            }
        });
        if !repo_matched {
            return Err("SITE_LICENSE_REPO_NOT_COVERED");
        }
        if let Some(limit) = self.max_machines
            && active_machine_count > limit as usize
        {
            return Err("SLOT_LIMIT_REACHED");
        }
        let sig =
            decode_hex(&self.signature_hex).map_err(|_| "SITE_LICENSE_SIGNATURE_MALFORMED")?;
        if sig.len() != 64 {
            return Err("SITE_LICENSE_SIGNATURE_MALFORMED");
        }
        let msg = self
            .canonical_signing_bytes()
            .map_err(|_| "SITE_LICENSE_ENCODE_FAILED")?;
        UnparsedPublicKey::new(&ED25519, public_key_bytes)
            .verify(&msg, &sig)
            .map_err(|_| "SITE_LICENSE_SIGNATURE_INVALID")
    }
}

/// Wire response returned by a configured license-authorization endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteMachineAuthResponse {
    pub status: MachineAuthStatus,
    pub reason_code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_slots: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot_limit: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease: Option<SignedMachineLease>,
}

/// Final authorization decision evaluated by the client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineAuthDecision {
    pub schema: String,
    pub status: MachineAuthStatus,
    pub reason_code: String,
    pub machine_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_slots: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot_limit: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease: Option<SignedMachineLease>,
    pub allows_write: bool,
    pub allows_read_only_validation: bool,
    pub allows_offline_receipt_replay: bool,
}

/// Structured report emitted by `decapod machines status` and `machines.status` RPC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachinesStatusReport {
    pub schema: String,
    pub repo_slug: String,
    pub git_host: String,
    pub current_machine_id: String,
    pub identity_source: String,
    pub os_arch: String,
    pub is_ci: bool,
    pub active_machines: usize,
    pub retired_machines: usize,
    pub current_machine_registered: bool,
    pub lease_cache_path: String,
    pub lease_status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_expires_at_secs: Option<u64>,
    pub site_license_status: String,
    pub read_only_ci_validation_permitted: bool,
    pub offline_receipt_replay_permitted: bool,
    pub machines: Vec<MachineDescriptor>,
}

/// Host-local path `<sidecar_root>/.local/lease.json`.
pub fn local_lease_cache_path(sidecar_root: &Path) -> PathBuf {
    sidecar_root.join(".local").join("lease.json")
}

/// Host-local path `<sidecar_root>/.local/site-license.json`.
pub fn local_site_license_path(sidecar_root: &Path) -> PathBuf {
    sidecar_root.join(".local").join("site-license.json")
}

pub fn load_cached_lease(sidecar_root: &Path) -> Option<SignedMachineLease> {
    let bytes = fs::read(local_lease_cache_path(sidecar_root)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn write_cached_lease(
    sidecar_root: &Path,
    lease: &SignedMachineLease,
) -> Result<PathBuf, String> {
    let path = local_lease_cache_path(sidecar_root);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("LEASE_CACHE_MKDIR: {e}"))?;
    }
    let bytes = serde_json::to_vec_pretty(lease).map_err(|e| format!("LEASE_CACHE_ENCODE: {e}"))?;
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    fs::write(&tmp, bytes).map_err(|e| format!("LEASE_CACHE_WRITE: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp, &path).map_err(|e| format!("LEASE_CACHE_RENAME: {e}"))?;
    Ok(path)
}

pub fn load_site_license(
    sidecar_root: &Path,
    explicit_path: Option<&Path>,
) -> Option<SignedSiteLicenseBundle> {
    let candidates: Vec<PathBuf> = [
        explicit_path.map(Path::to_path_buf),
        std::env::var(SITE_LICENSE_PATH_ENV)
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from),
        Some(local_site_license_path(sidecar_root)),
    ]
    .into_iter()
    .flatten()
    .collect();
    for path in candidates {
        if let Ok(bytes) = fs::read(&path)
            && let Ok(bundle) = serde_json::from_slice::<SignedSiteLicenseBundle>(&bytes)
        {
            return Some(bundle);
        }
    }
    None
}

/// Derive neutral `(repo_slug, git_host)` from a Git remote URL or fallback to a
/// privacy-preserving local repository hash slug (never leaking local paths).
pub fn parse_repo_slug_and_host(remote_url: Option<&str>, project_root: &Path) -> (String, String) {
    if let Some(url) = remote_url.map(str::trim).filter(|s| !s.is_empty()) {
        // SSH: git@github.com:Owner/Repo.git
        if let Some(rest) = url.strip_prefix("git@")
            && let Some((host, path)) = rest.split_once(':')
        {
            let slug = path.trim_start_matches('/').trim_end_matches(".git");
            if !host.is_empty() && !slug.is_empty() {
                return (slug.to_string(), host.to_ascii_lowercase());
            }
        }
        // HTTPS / SSH URL: https://github.com/Owner/Repo.git
        if let Some(after_scheme) = url
            .strip_prefix("https://")
            .or_else(|| url.strip_prefix("http://"))
            .or_else(|| url.strip_prefix("ssh://"))
        {
            let without_user = after_scheme
                .split_once('@')
                .map(|(_, r)| r)
                .unwrap_or(after_scheme);
            if let Some((host_port, path)) = without_user.split_once('/') {
                let host = host_port.split(':').next().unwrap_or(host_port);
                let slug = path.trim_start_matches('/').trim_end_matches(".git");
                if !host.is_empty() && !slug.is_empty() {
                    return (slug.to_string(), host.to_ascii_lowercase());
                }
            }
        }
    }
    let name = project_root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("repo");
    let hash = encode_hex_lower(&Sha256::digest(
        format!("local-repo:{}", project_root.display()).as_bytes(),
    ));
    (format!("local/{name}-{}", &hash[..12]), "local".to_string())
}

/// Configuration for evaluating machine authorization (`#2775`).
#[derive(Debug, Clone)]
pub struct MachineAuthorizationContext {
    pub repo_slug: String,
    pub git_host: String,
    pub git_actor: String,
    pub machine_id: String,
    pub os_arch: String,
    pub client_version: String,
    pub is_ci: bool,
    pub auth_endpoint: Option<String>,
    pub allow_loopback_http: bool,
    pub lease_verify_key: Option<[u8; 32]>,
    pub site_license_verify_key: Option<[u8; 32]>,
    pub site_license_path: Option<PathBuf>,
    pub min_policy_epoch: u64,
    pub now_secs: u64,
}

/// Evaluate authorization for an operation (`SidecarWrite`, `ReadOnlyCiValidation`,
/// or `OfflineReceiptReplay`).
///
/// Always preserves `ReadOnlyCiValidation` and `OfflineReceiptReplay` even when
/// `slot_limit_reached`, lease expired, or completely offline!
pub fn evaluate_machine_authorization(
    sidecar_root: &Path,
    active_machine_count: usize,
    intent: MachineOperationIntent,
    ctx: &MachineAuthorizationContext,
) -> Result<MachineAuthDecision, String> {
    // Non-negotiable invariant: Read-only CI validation & offline receipt replay
    // ALWAYS succeed regardless of slot count, lease expiry, or offline state.
    match intent {
        MachineOperationIntent::ReadOnlyCiValidation => {
            return Ok(MachineAuthDecision {
                schema: MACHINE_AUTH_DECISION_SCHEMA.to_string(),
                status: MachineAuthStatus::ReadOnlyPermitted,
                reason_code: "CI_READ_ONLY_PERMITTED".to_string(),
                machine_id: ctx.machine_id.clone(),
                active_slots: Some(active_machine_count as u32),
                slot_limit: None,
                action_url: None,
                lease: None,
                allows_write: false,
                allows_read_only_validation: true,
                allows_offline_receipt_replay: true,
            });
        }
        MachineOperationIntent::OfflineReceiptReplay => {
            return Ok(MachineAuthDecision {
                schema: MACHINE_AUTH_DECISION_SCHEMA.to_string(),
                status: MachineAuthStatus::ReadOnlyPermitted,
                reason_code: "OFFLINE_RECEIPT_REPLAY_PERMITTED".to_string(),
                machine_id: ctx.machine_id.clone(),
                active_slots: Some(active_machine_count as u32),
                slot_limit: None,
                action_url: None,
                lease: None,
                allows_write: false,
                allows_read_only_validation: true,
                allows_offline_receipt_replay: true,
            });
        }
        MachineOperationIntent::SidecarWrite => {}
    }

    // 1. Offline signed Site License bundle takes precedence (zero network egress).
    if let Some(bundle) = load_site_license(sidecar_root, ctx.site_license_path.as_deref())
        && let Some(ref site_key) = ctx.site_license_verify_key
    {
        match bundle.verify_offline(
            site_key,
            &ctx.repo_slug,
            &ctx.machine_id,
            active_machine_count,
            ctx.now_secs,
        ) {
            Ok(()) => {
                return Ok(MachineAuthDecision {
                    schema: MACHINE_AUTH_DECISION_SCHEMA.to_string(),
                    status: MachineAuthStatus::SiteLicenseAuthorized,
                    reason_code: "SITE_LICENSE_VALID".to_string(),
                    machine_id: ctx.machine_id.clone(),
                    active_slots: Some(active_machine_count as u32),
                    slot_limit: bundle.max_machines,
                    action_url: None,
                    lease: None,
                    allows_write: true,
                    allows_read_only_validation: true,
                    allows_offline_receipt_replay: true,
                });
            }
            Err("SLOT_LIMIT_REACHED") => {
                return Ok(MachineAuthDecision {
                    schema: MACHINE_AUTH_DECISION_SCHEMA.to_string(),
                    status: MachineAuthStatus::SlotLimitReached,
                    reason_code: "slot_limit_reached".to_string(),
                    machine_id: ctx.machine_id.clone(),
                    active_slots: Some(active_machine_count as u32),
                    slot_limit: bundle.max_machines,
                    action_url: None,
                    lease: None,
                    allows_write: false,
                    allows_read_only_validation: true,
                    allows_offline_receipt_replay: true,
                });
            }
            Err(_) => {
                // Fall through to cached lease or endpoint check.
            }
        }
    }

    // 2. Valid cached Ed25519-signed offline lease at `<project>.decapod/.local/lease.json`.
    if let Some(cached) = load_cached_lease(sidecar_root)
        && let Some(ref lease_key) = ctx.lease_verify_key
        && cached
            .verify_offline(
                lease_key,
                &ctx.repo_slug,
                &ctx.machine_id,
                ctx.min_policy_epoch,
                ctx.now_secs,
            )
            .is_ok()
    {
        return Ok(MachineAuthDecision {
            schema: MACHINE_AUTH_DECISION_SCHEMA.to_string(),
            status: MachineAuthStatus::Authorized,
            reason_code: "CACHED_LEASE_VALID".to_string(),
            machine_id: ctx.machine_id.clone(),
            active_slots: Some(active_machine_count as u32),
            slot_limit: cached.slot_limit,
            action_url: None,
            lease: Some(cached),
            allows_write: true,
            allows_read_only_validation: true,
            allows_offline_receipt_replay: true,
        });
    }

    // 3. Configured minimal license-authorization endpoint (sends ONLY the 8 minimal fields!).
    let Some(ref endpoint) = ctx.auth_endpoint else {
        // Default local-first mode when no endpoint is configured.
        return Ok(MachineAuthDecision {
            schema: MACHINE_AUTH_DECISION_SCHEMA.to_string(),
            status: MachineAuthStatus::Authorized,
            reason_code: "LOCAL_FIRST_DEFAULT".to_string(),
            machine_id: ctx.machine_id.clone(),
            active_slots: Some(active_machine_count as u32),
            slot_limit: None,
            action_url: None,
            lease: None,
            allows_write: true,
            allows_read_only_validation: true,
            allows_offline_receipt_replay: true,
        });
    };

    let req = MachineAuthRequest {
        repo_slug: ctx.repo_slug.clone(),
        git_host: ctx.git_host.clone(),
        git_actor: ctx.git_actor.clone(),
        machine_id: ctx.machine_id.clone(),
        os_arch: ctx.os_arch.clone(),
        client_version: ctx.client_version.clone(),
        is_ci: ctx.is_ci,
        write_intent: true,
    };
    let body = serde_json::to_vec(&req).map_err(|e| format!("MACHINE_AUTH_ENCODE: {e}"))?;
    let url = format!("{}/v1/machines/authorize", endpoint.trim_end_matches('/'));
    let resp = http_request_bounded(
        "POST",
        &url,
        None,
        Some(&body),
        ctx.allow_loopback_http,
        MAX_AUTH_RESPONSE_BYTES,
    )?;

    if !matches!(resp.status, 200 | 401 | 402 | 403 | 409) {
        return Err(format!("MACHINE_AUTH_HTTP_ERROR: HTTP {}", resp.status));
    }

    let wire: RemoteMachineAuthResponse = serde_json::from_slice(&resp.body)
        .map_err(|e| format!("MACHINE_AUTH_RESPONSE_PARSE: {e}"))?;

    // Validate endpoint-supplied action_url (never allow javascript:/http non-loopback/IMDS).
    let safe_action_url = wire.action_url.as_deref().and_then(|u| {
        if validate_endpoint_url(u, ctx.allow_loopback_http).is_ok() {
            Some(u.to_string())
        } else {
            None
        }
    });

    if wire.status == MachineAuthStatus::Authorized {
        let lease = wire
            .lease
            .ok_or_else(|| "MACHINE_AUTH_MISSING_SIGNED_LEASE".to_string())?;
        let lease_key = ctx
            .lease_verify_key
            .as_ref()
            .ok_or_else(|| "LEASE_VERIFY_KEY_UNPROVISIONED".to_string())?;
        lease
            .verify_offline(
                lease_key,
                &ctx.repo_slug,
                &ctx.machine_id,
                ctx.min_policy_epoch,
                ctx.now_secs,
            )
            .map_err(|code| format!("MACHINE_AUTH_INVALID_LEASE:{code}"))?;
        write_cached_lease(sidecar_root, &lease)?;
        return Ok(MachineAuthDecision {
            schema: MACHINE_AUTH_DECISION_SCHEMA.to_string(),
            status: MachineAuthStatus::Authorized,
            reason_code: "AUTHORIZED".to_string(),
            machine_id: ctx.machine_id.clone(),
            active_slots: wire.active_slots,
            slot_limit: wire.slot_limit.or(lease.slot_limit),
            action_url: safe_action_url,
            lease: Some(lease),
            allows_write: true,
            allows_read_only_validation: true,
            allows_offline_receipt_replay: true,
        });
    }

    Ok(MachineAuthDecision {
        schema: MACHINE_AUTH_DECISION_SCHEMA.to_string(),
        status: wire.status,
        reason_code: wire.reason_code,
        machine_id: ctx.machine_id.clone(),
        active_slots: wire.active_slots,
        slot_limit: wire.slot_limit,
        action_url: safe_action_url,
        lease: None,
        allows_write: false,
        allows_read_only_validation: true,
        allows_offline_receipt_replay: true,
    })
}

/// Build the `decapod machines status` report for a sidecar repository.
pub fn inspect_machines_status(
    sidecar: &SidecarStateRepo,
    project_root: &Path,
    lease_verify_key: Option<&[u8; 32]>,
    site_license_verify_key: Option<&[u8; 32]>,
    explicit_site_license_path: Option<&Path>,
) -> Result<MachinesStatusReport, String> {
    let fallback_path = sidecar.repo_root().join(".local").join("host-fallback-id");
    let resolved = resolve_host_identity(Some(&fallback_path), None)?;
    let remote_url = read_project_origin_remote_url(project_root);
    let (repo_slug, git_host) = parse_repo_slug_and_host(remote_url.as_deref(), project_root);

    let machines = sidecar
        .list_machine_descriptors()
        .map_err(|e| format!("MACHINES_LIST_FAILED: {e}"))?;
    let active_machines = machines
        .iter()
        .filter(|m| m.status == MachineStatus::Active)
        .count();
    let retired_machines = machines
        .iter()
        .filter(|m| m.status == MachineStatus::Retired)
        .count();
    let current_machine_registered = machines
        .iter()
        .any(|m| m.machine_id == resolved.machine_id && m.status == MachineStatus::Active);

    let now = now_unix_secs();
    let lease_path = local_lease_cache_path(sidecar.repo_root());
    let (lease_status, lease_expires_at_secs) = match load_cached_lease(sidecar.repo_root()) {
        None => ("missing".to_string(), None),
        Some(lease) => {
            let exp = Some(lease.expires_at_secs);
            match lease_verify_key {
                Some(pk) => {
                    match lease.verify_offline(pk, &repo_slug, &resolved.machine_id, 0, now) {
                        Ok(()) => ("valid".to_string(), exp),
                        Err(code) => (code.to_ascii_lowercase(), exp),
                    }
                }
                None => {
                    if now >= lease.expires_at_secs {
                        ("expired".to_string(), exp)
                    } else if lease.machine_id != resolved.machine_id {
                        ("machine_mismatch".to_string(), exp)
                    } else {
                        ("cached_unverified_key_unprovisioned".to_string(), exp)
                    }
                }
            }
        }
    };

    let site_license_status =
        match load_site_license(sidecar.repo_root(), explicit_site_license_path) {
            None => "absent".to_string(),
            Some(bundle) => match site_license_verify_key {
                Some(pk) => match bundle.verify_offline(
                    pk,
                    &repo_slug,
                    &resolved.machine_id,
                    active_machines,
                    now,
                ) {
                    Ok(()) => "valid".to_string(),
                    Err(code) => code.to_ascii_lowercase(),
                },
                None => "present_key_unprovisioned".to_string(),
            },
        };

    Ok(MachinesStatusReport {
        schema: MACHINES_STATUS_SCHEMA.to_string(),
        repo_slug,
        git_host,
        current_machine_id: resolved.machine_id,
        identity_source: resolved.source.as_str().to_string(),
        os_arch: current_os_arch(),
        is_ci: detect_is_ci(),
        active_machines,
        retired_machines,
        current_machine_registered,
        lease_cache_path: lease_path.display().to_string(),
        lease_status,
        lease_expires_at_secs,
        site_license_status,
        read_only_ci_validation_permitted: true,
        offline_receipt_replay_permitted: true,
        machines,
    })
}

fn read_project_origin_remote_url(project_root: &Path) -> Option<String> {
    let out = std::process::Command::new("git")
        .current_dir(project_root)
        .args(["remote", "get-url", "origin"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let url = String::from_utf8(out.stdout).ok()?.trim().to_string();
    if url.is_empty() { None } else { Some(url) }
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    fn gen_key() -> (Ed25519KeyPair, [u8; 32]) {
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let pk: [u8; 32] = kp.public_key().as_ref().try_into().unwrap();
        (kp, pk)
    }

    #[test]
    fn machine_auth_request_contains_strictly_only_eight_minimal_fields() {
        let req = MachineAuthRequest {
            repo_slug: "DecapodLabs/decapod".to_string(),
            git_host: "github.com".to_string(),
            git_actor: "dev-user".to_string(),
            machine_id: "a".repeat(64),
            os_arch: "macos-aarch64".to_string(),
            client_version: "0.204.1".to_string(),
            is_ci: false,
            write_intent: true,
        };
        let val = serde_json::to_value(&req).unwrap();
        let keys: BTreeSet<String> = val.as_object().unwrap().keys().cloned().collect();
        let expected: BTreeSet<String> = [
            "repo_slug",
            "git_host",
            "git_actor",
            "machine_id",
            "os_arch",
            "client_version",
            "is_ci",
            "write_intent",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_eq!(keys, expected);
    }

    #[test]
    fn signed_offline_lease_and_site_license_verify_and_reject_tampering() {
        let (lease_kp, lease_pk) = gen_key();
        let mut lease = SignedMachineLease {
            schema_version: MACHINE_LEASE_SCHEMA.to_string(),
            lease_id: "lease-001".to_string(),
            repo_slug: "acme/project".to_string(),
            git_host: "github.com".to_string(),
            machine_id: "b".repeat(64),
            policy_epoch: 3,
            issued_at_secs: 1000,
            expires_at_secs: 2000,
            slot_limit: Some(5),
            key_id: "k1".to_string(),
            signature_hex: String::new(),
        };
        let msg = lease.canonical_signing_bytes().unwrap();
        lease.signature_hex = encode_hex_lower(lease_kp.sign(&msg).as_ref());

        assert_eq!(
            lease.verify_offline(&lease_pk, "acme/project", &"b".repeat(64), 3, 1500),
            Ok(())
        );
        // Expired
        assert_eq!(
            lease.verify_offline(&lease_pk, "acme/project", &"b".repeat(64), 3, 2000),
            Err("LEASE_EXPIRED")
        );
        // Wrong machine
        assert_eq!(
            lease.verify_offline(&lease_pk, "acme/project", &"c".repeat(64), 3, 1500),
            Err("LEASE_MACHINE_MISMATCH")
        );
        // Tampered slot_limit fails signature
        let mut tampered = lease.clone();
        tampered.slot_limit = Some(999);
        assert_eq!(
            tampered.verify_offline(&lease_pk, "acme/project", &"b".repeat(64), 3, 1500),
            Err("LEASE_SIGNATURE_INVALID")
        );

        // Site license bundle
        let (site_kp, site_pk) = gen_key();
        let mut bundle = SignedSiteLicenseBundle {
            schema_version: SITE_LICENSE_SCHEMA.to_string(),
            bundle_id: "site-001".to_string(),
            organization: "acme".to_string(),
            allowed_repo_slugs: vec!["acme/*".to_string()],
            max_machines: Some(2),
            issued_at_secs: 1000,
            expires_at_secs: 5000,
            revoked_machine_ids: BTreeSet::from(["d".repeat(64)]),
            key_id: "sk1".to_string(),
            signature_hex: String::new(),
        };
        let smsg = bundle.canonical_signing_bytes().unwrap();
        bundle.signature_hex = encode_hex_lower(site_kp.sign(&smsg).as_ref());

        assert_eq!(
            bundle.verify_offline(&site_pk, "acme/project", &"b".repeat(64), 2, 1500),
            Ok(())
        );
        assert_eq!(
            bundle.verify_offline(&site_pk, "acme/project", &"b".repeat(64), 3, 1500),
            Err("SLOT_LIMIT_REACHED")
        );
        assert_eq!(
            bundle.verify_offline(&site_pk, "acme/project", &"d".repeat(64), 1, 1500),
            Err("SITE_LICENSE_MACHINE_REVOKED")
        );
        assert_eq!(
            bundle.verify_offline(&site_pk, "other/project", &"b".repeat(64), 1, 1500),
            Err("SITE_LICENSE_REPO_NOT_COVERED")
        );
    }

    #[test]
    fn read_only_ci_and_offline_receipt_replay_always_permitted_even_at_slot_limit() {
        let tmp = tempfile::tempdir().unwrap();
        let (site_kp, site_pk) = gen_key();
        let mut bundle = SignedSiteLicenseBundle {
            schema_version: SITE_LICENSE_SCHEMA.to_string(),
            bundle_id: "site-cap".to_string(),
            organization: "acme".to_string(),
            allowed_repo_slugs: vec!["acme/repo".to_string()],
            max_machines: Some(1),
            issued_at_secs: 100,
            expires_at_secs: 9999,
            revoked_machine_ids: BTreeSet::new(),
            key_id: "sk1".to_string(),
            signature_hex: String::new(),
        };
        let smsg = bundle.canonical_signing_bytes().unwrap();
        bundle.signature_hex = encode_hex_lower(site_kp.sign(&smsg).as_ref());
        fs::create_dir_all(tmp.path().join(".local")).unwrap();
        fs::write(
            local_site_license_path(tmp.path()),
            serde_json::to_vec(&bundle).unwrap(),
        )
        .unwrap();

        let ctx = MachineAuthorizationContext {
            repo_slug: "acme/repo".to_string(),
            git_host: "github.com".to_string(),
            git_actor: "ci-bot".to_string(),
            machine_id: "e".repeat(64),
            os_arch: "linux-x86_64".to_string(),
            client_version: "0.204.1".to_string(),
            is_ci: true,
            auth_endpoint: None,
            allow_loopback_http: false,
            lease_verify_key: None,
            site_license_verify_key: Some(site_pk),
            site_license_path: None,
            min_policy_epoch: 0,
            now_secs: 500,
        };

        // Write hits slot limit
        let write_dec = evaluate_machine_authorization(
            tmp.path(),
            3,
            MachineOperationIntent::SidecarWrite,
            &ctx,
        )
        .unwrap();
        assert_eq!(write_dec.status, MachineAuthStatus::SlotLimitReached);
        assert_eq!(write_dec.reason_code, "slot_limit_reached");
        assert!(!write_dec.allows_write);
        assert!(write_dec.allows_read_only_validation);
        assert!(write_dec.allows_offline_receipt_replay);

        // Read-only CI validation & offline receipt replay stay permitted!
        let ci_dec = evaluate_machine_authorization(
            tmp.path(),
            3,
            MachineOperationIntent::ReadOnlyCiValidation,
            &ctx,
        )
        .unwrap();
        assert_eq!(ci_dec.status, MachineAuthStatus::ReadOnlyPermitted);
        assert!(ci_dec.allows_read_only_validation);

        let replay_dec = evaluate_machine_authorization(
            tmp.path(),
            3,
            MachineOperationIntent::OfflineReceiptReplay,
            &ctx,
        )
        .unwrap();
        assert_eq!(replay_dec.status, MachineAuthStatus::ReadOnlyPermitted);
        assert!(replay_dec.allows_offline_receipt_replay);
    }
}
