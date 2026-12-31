//! Comprehensive Host Marketplace & Live Governed Execution acceptance suite:
//! - `DecapodLabs/decapod#2765`: Local `SKILL.md` author preview, read-only
//!   `decapod.plugin.rpc.v1` & `decapod.plugin-capabilities.v1` conformance,
//!   inert adversarial text & `#2782` replay semantics, and explicit
//!   `valid_author_draft` vs `conforming_dev_build` vs `admitted_installed_release`.
//! - `DecapodLabs/decapod#2768`: Clean-client acquisition, `MARKET_ROOTS_UNPROVISIONED`
//!   negative control, time-at-admission re-sampling after download (expiry during
//!   slow transfer vs valid grant issued after transfer started), cancellation,
//!   single-flight concurrent deduplication, resource fingerprints, rollback,
//!   account switch isolation, revocation, offline verification, and removal.
//! - `DecapodLabs/decapod#2816`: `decapod plugin` alias, declarative `[plugins]`
//!   pins/overrides in `.decapod/config.toml`, idempotent zero-redownload `sync`,
//!   ONE admitted `decapod.plugin.rpc.v1` host with TOCTOU-proof exact-bytes launch
//!   across concurrent update/removal, enforced isolation, **mid-run refund
//!   isolation** (Creator A & Creator B), and offline run-receipt verification.
//! - Explicit Canonical Operation-to-Replacement Route Table (all 18 modules,
//!   16 CLI prefixes, 12 RPC prefixes, `ambient_learning` & `knowledge_outcome`,
//!   `qa.selective_test_plan` vs `fleet.plan_selective_tests`, preserved Ring-0
//!   `govern watcher run` & mandatory `eval`, and live verification against the
//!   12 compiled Official binaries).
//! - Clean-machine `official.handoff@1.0.0` end-to-end proof via real `decapod` CLI.

use decapod::core::confinement_assurance::RequiredSandboxLevel;
use decapod::core::crypto_agility::{CryptoAgilityDescriptor, decode_hex, encode_hex_lower};
use decapod::core::extension_sdk::{
    EXTENSION_MANIFEST_SCHEMA, ExtensionCarrier, ExtensionEgressPolicy, ExtensionExecutionMode,
    ExtensionManifest, ExtensionResourceBounds, INFRA_PROVIDER_SCHEMA, PLUGIN_RPC_SCHEMA,
    PluginRpcRequest,
    marketplace::{Operation, PlatformPins, Proof, Request},
};
use decapod::core::extracted_plugins::{
    CANONICAL_REPLACEMENT_ROUTES, ReplacementDisposition, diagnose_extracted_cli_args,
    diagnose_extracted_rpc_op, resolve_canonical_cli_route,
};
use decapod::core::host_identity::current_host_target_triple;
use decapod::core::marketplace::{
    CatalogInspectResponse, CatalogListingSummary, CatalogSearchResponse, DeviceLoginStartResponse,
    LibraryEntry, LibraryResponse, MARKETPLACE_ALLOW_LOOPBACK_ENV, MARKETPLACE_ENDPOINT_ENV,
    MARKETPLACE_HOME_ENV, MARKETPLACE_TRUST_ROOTS_FILE_ENV, MarketplaceClient, MarketplaceConfig,
    PLUGIN_RUN_RECEIPT_SCHEMA, PluginRunOptions, ProjectPluginSyncSpec, TargetArtifactDescriptor,
    TargetResourceDescriptor, verify_receipt_offline_in_store,
};
use decapod::core::plugin_sdk::{
    EXT_SKILL_PREVIEW_SCHEMA, PackageReleaseOptions, PluginArtifactState, PluginCarrierChoice,
    PluginLicenseModel, evaluate_readonly_skill_rpc, init_plugin_scaffold, lint_extension_manifest,
    package_extension_release, preview_skill_markdown, simulate_extension,
};
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn decapod_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_decapod"))
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn gen_ed25519() -> (Ed25519KeyPair, [u8; 32]) {
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
    let pub_bytes: [u8; 32] = kp.public_key().as_ref().try_into().unwrap();
    (kp, pub_bytes)
}

fn build_stdio_manifest(
    extension_id: &str,
    version: &str,
    artifact_bytes: &[u8],
    timeout_ms: u64,
    max_output_bytes: usize,
) -> ExtensionManifest {
    let (pub_kp, pub_bytes) = gen_ed25519();
    let mut manifest = ExtensionManifest {
        schema: EXTENSION_MANIFEST_SCHEMA.to_string(),
        provider_schema: INFRA_PROVIDER_SCHEMA.to_string(),
        extension_id: extension_id.to_string(),
        version: version.to_string(),
        execution_mode: ExtensionExecutionMode::ReadOnlyObservation,
        grants_readiness: false,
        carrier: ExtensionCarrier::ScrubbedStdioJsonRpc {
            protocol_schema: PLUGIN_RPC_SCHEMA.to_string(),
            required_sandbox: RequiredSandboxLevel::OsProcessSandbox,
            env_scrubbed: true,
            timeout_ms,
            max_payload_bytes: max_output_bytes,
        },
        egress_policy: ExtensionEgressPolicy {
            default_deny: true,
            allowed_https_hosts: vec![],
            allow_redirects: false,
        },
        resource_bounds: ExtensionResourceBounds {
            max_wall_ms: timeout_ms,
            max_memory_bytes: 64 * 1024 * 1024,
            max_output_bytes,
        },
        artifact_sha256: encode_hex_lower(&Sha256::digest(artifact_bytes)),
        crypto_agility: CryptoAgilityDescriptor::classical_ed25519_sha256(),
        signer_public_key_hex: Some(encode_hex_lower(&pub_bytes)),
        signature_hex: None,
    };
    let sig_payload = manifest.canonical_payload_bytes().unwrap();
    let sig = pub_kp.sign(&sig_payload);
    manifest.signature_hex = Some(encode_hex_lower(sig.as_ref()));
    manifest
}

#[derive(Clone)]
struct MockResource {
    path: String,
    bytes: Vec<u8>,
    declared_sha256: String,
    declared_size: u64,
}

#[derive(Clone)]
struct MockRelease {
    listing_id: String,
    extension_id: String,
    publisher_id: String,
    version: String,
    listing_revision: u64,
    target: String,
    manifest: ExtensionManifest,
    artifact_bytes: Vec<u8>,
    declared_size: u64,
    resources: Vec<MockResource>,
    withdrawn: bool,
    revoked_digests: Vec<String>,
    /// Optional slow-transfer delay before sending artifact bytes.
    download_delay_ms: u64,
    /// Optional callback invoked when artifact download starts (for deterministic clock/cancel tests).
    on_download_start: Option<Arc<dyn Fn() + Send + Sync>>,
    /// Override grant window relative to registry clock: `(issued_offset_secs, expires_offset_secs)`.
    grant_window_override: Option<(i64, i64)>,
}

struct MockRegistryState {
    release_key: Ed25519KeyPair,
    grant_key: Ed25519KeyPair,
    policy_epoch: u64,
    releases: BTreeMap<(String, String), MockRelease>,
    latest_version: BTreeMap<String, String>,
    /// `token -> (github_user_id, github_login)`
    sessions: BTreeMap<String, (u64, String)>,
    /// `device_code -> (github_user_id, github_login, token)`
    device_codes: BTreeMap<String, (u64, String, String)>,
    /// `(github_user_id, listing_id)` entitled?
    entitlements: BTreeSet<(u64, String)>,
    /// `(github_user_id, listing_id) -> revocation reason code` (refund / chargeback / revoke)
    revoked_entitlements: BTreeMap<(u64, String), String>,
    /// `(listing_id, version) -> hold reason` (emergency security hold / quarantine)
    held_releases: BTreeMap<(String, String), String>,
    /// Quarantined artifact SHA-256 digests
    held_digests: BTreeSet<String>,
    /// `(github_user_id, listing_id, version)` in library
    library: Vec<(u64, String, String, String, u64)>,
    /// Count artifact downloads per `(listing_id, version)`
    download_counts: BTreeMap<(String, String), usize>,
    /// Count runtime/install grant requests received by `/v1/marketplace/grants`
    grant_request_count: usize,
    /// Optional deterministic clock override for grant issuance timestamps.
    clock: Option<Arc<dyn Fn() -> u64 + Send + Sync>>,
}

impl MockRegistryState {
    fn now(&self) -> u64 {
        match self.clock.as_ref() {
            Some(clk) => clk(),
            None => now_secs(),
        }
    }

    fn insert_release(&mut self, rel: MockRelease) {
        self.latest_version
            .insert(rel.listing_id.clone(), rel.version.clone());
        self.releases
            .insert((rel.listing_id.clone(), rel.version.clone()), rel);
    }

    fn download_count(&self, listing_id: &str, version: &str) -> usize {
        self.download_counts
            .get(&(listing_id.to_string(), version.to_string()))
            .copied()
            .unwrap_or(0)
    }
}

struct MockRegistryServer {
    endpoint: String,
    pins: PlatformPins,
    state: Arc<Mutex<MockRegistryState>>,
    shutdown: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl MockRegistryServer {
    fn start(clock: Option<Arc<dyn Fn() -> u64 + Send + Sync>>) -> Self {
        let (release_key, release_pub) = gen_ed25519();
        let (grant_key, grant_pub) = gen_ed25519();
        let pins = PlatformPins {
            release: release_pub,
            grant: grant_pub,
        };
        let state = Arc::new(Mutex::new(MockRegistryState {
            release_key,
            grant_key,
            policy_epoch: 10,
            releases: BTreeMap::new(),
            latest_version: BTreeMap::new(),
            sessions: BTreeMap::new(),
            device_codes: BTreeMap::new(),
            entitlements: BTreeSet::new(),
            revoked_entitlements: BTreeMap::new(),
            held_releases: BTreeMap::new(),
            held_digests: BTreeSet::new(),
            library: Vec::new(),
            download_counts: BTreeMap::new(),
            grant_request_count: 0,
            clock,
        }));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let shutdown = Arc::new(AtomicBool::new(false));
        let st_clone = Arc::clone(&state);
        let sd_clone = Arc::clone(&shutdown);
        let handle = std::thread::spawn(move || {
            while !sd_clone.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                        let st = Arc::clone(&st_clone);
                        std::thread::spawn(move || handle_http_conn(stream, st));
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            endpoint: format!("http://{addr}"),
            pins,
            state,
            shutdown,
            handle: Some(handle),
        }
    }

    fn write_trust_roots_file(&self, path: &Path) {
        let payload = serde_json::json!({
            "release_public_key_hex": encode_hex_lower(&self.pins.release),
            "grant_public_key_hex": encode_hex_lower(&self.pins.grant),
        });
        fs::write(path, serde_json::to_string_pretty(&payload).unwrap()).unwrap();
    }
}

impl Drop for MockRegistryServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

type ParsedHttpRequest = (String, String, BTreeMap<String, String>, Vec<u8>);

fn read_http_req<S: Read>(stream: &mut S) -> Option<ParsedHttpRequest> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let header_end = loop {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
        if buf.len() > 256 * 1024 {
            return None;
        }
    };
    let header_str = std::str::from_utf8(&buf[..header_end]).ok()?;
    let mut lines = header_str.lines();
    let first = lines.next()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    let mut headers = BTreeMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let content_len: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut body = buf[header_end + 4..].to_vec();
    while body.len() < content_len {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(content_len);
    Some((method, path, headers, body))
}

fn write_http_resp<S: Write>(stream: &mut S, status: u16, content_type: &str, body: &[u8]) {
    let reason = match status {
        200 => "OK",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn bearer_user(
    headers: &BTreeMap<String, String>,
    st: &MockRegistryState,
) -> Option<(u64, String)> {
    let auth = headers.get("authorization")?;
    let tok = auth.strip_prefix("Bearer ")?.trim();
    st.sessions.get(tok).cloned()
}

fn handle_http_conn<S: Read + Write>(mut stream: S, state: Arc<Mutex<MockRegistryState>>) {
    let Some((method, full_path, headers, body)) = read_http_req(&mut stream) else {
        return;
    };
    let (path, query) = full_path.split_once('?').unwrap_or((&full_path, ""));

    // POST /v1/marketplace/auth/device/start
    if method == "POST" && path == "/v1/marketplace/auth/device/start" {
        let resp = DeviceLoginStartResponse {
            device_code: "devcode-default".to_string(),
            user_code: "DECA-2816".to_string(),
            verification_url: "https://marketplace.example.invalid/device".to_string(),
            expires_in_secs: 600,
        };
        write_http_resp(
            &mut stream,
            200,
            "application/json",
            &serde_json::to_vec(&resp).unwrap(),
        );
        return;
    }

    // POST /v1/marketplace/auth/device/exchange
    if method == "POST" && path == "/v1/marketplace/auth/device/exchange" {
        let req: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        let code = req["device_code"].as_str().unwrap_or("");
        let st = state.lock().unwrap();
        let now = st.now();
        if let Some((uid, login, tok)) = st.device_codes.get(code) {
            let out = serde_json::json!({
                "github_user_id": uid,
                "github_login": login,
                "access_token": tok,
                "expires_at": now + 7200,
            });
            write_http_resp(
                &mut stream,
                200,
                "application/json",
                &serde_json::to_vec(&out).unwrap(),
            );
        } else {
            write_http_resp(
                &mut stream,
                401,
                "application/json",
                b"{\"error\":\"invalid_code\"}",
            );
        }
        return;
    }

    // GET /v1/marketplace/search
    if method == "GET" && path == "/v1/marketplace/search" {
        let st = state.lock().unwrap();
        let q_filter = query
            .split('&')
            .find_map(|kv| kv.strip_prefix("q="))
            .unwrap_or("")
            .to_ascii_lowercase();
        let mut listings = Vec::new();
        for (lid, ver) in &st.latest_version {
            if let Some(rel) = st.releases.get(&(lid.clone(), ver.clone())) {
                if !q_filter.is_empty()
                    && !lid.to_ascii_lowercase().contains(&q_filter)
                    && !rel.extension_id.to_ascii_lowercase().contains(&q_filter)
                {
                    continue;
                }
                let hold_reason = st
                    .held_releases
                    .get(&(rel.listing_id.clone(), rel.version.clone()))
                    .cloned();
                listings.push(CatalogListingSummary {
                    listing_id: rel.listing_id.clone(),
                    extension_id: rel.extension_id.clone(),
                    publisher_id: rel.publisher_id.clone(),
                    display_name: rel.listing_id.clone(),
                    summary: format!("Listing {}", rel.listing_id),
                    latest_version: rel.version.clone(),
                    listing_revision: rel.listing_revision,
                    carriers: vec![rel.manifest.carrier.kind_str().to_string()],
                    targets: vec![rel.target.clone()],
                    listing_url: None,
                    withdrawn: rel.withdrawn,
                    held: hold_reason.is_some(),
                    hold_reason,
                });
            }
        }
        let resp = CatalogSearchResponse {
            listings,
            policy_epoch: st.policy_epoch,
        };
        write_http_resp(
            &mut stream,
            200,
            "application/json",
            &serde_json::to_vec(&resp).unwrap(),
        );
        return;
    }

    // GET /v1/marketplace/listings/<listing_id>
    if method == "GET" && path.starts_with("/v1/marketplace/listings/") {
        let lid = path
            .trim_start_matches("/v1/marketplace/listings/")
            .replace("%2F", "/");
        let requested_ver = query
            .split('&')
            .find_map(|kv| kv.strip_prefix("version="))
            .map(str::to_string);
        let st = state.lock().unwrap();
        let ver = requested_ver.or_else(|| st.latest_version.get(&lid).cloned());
        let Some(ver) = ver else {
            write_http_resp(&mut stream, 404, "application/json", b"{}");
            return;
        };
        let Some(rel) = st.releases.get(&(lid.clone(), ver.clone())) else {
            write_http_resp(&mut stream, 404, "application/json", b"{}");
            return;
        };
        let now = st.now();
        let resources: Vec<TargetResourceDescriptor> = rel
            .resources
            .iter()
            .map(|r| TargetResourceDescriptor {
                path: r.path.clone(),
                size: r.declared_size,
                sha256: r.declared_sha256.clone(),
                download_url: format!(
                    "/v1/marketplace/resources/{}/{}/{}",
                    rel.listing_id, rel.version, r.path
                ),
            })
            .collect();
        let resp = CatalogInspectResponse {
            listing_id: rel.listing_id.clone(),
            extension_id: rel.extension_id.clone(),
            publisher_id: rel.publisher_id.clone(),
            display_name: rel.listing_id.clone(),
            summary: format!("Release {}@{}", rel.listing_id, rel.version),
            version: rel.version.clone(),
            listing_revision: rel.listing_revision,
            policy_epoch: st.policy_epoch,
            policy_expires_at: now + 3600,
            host_api: "v1".to_string(),
            dependencies_sha256_hex: encode_hex_lower(&Sha256::digest(b"[]")),
            manifest: rel.manifest.clone(),
            targets: vec![TargetArtifactDescriptor {
                target: rel.target.clone(),
                arch: rel
                    .target
                    .split('-')
                    .next()
                    .unwrap_or("aarch64")
                    .to_string(),
                abi: "native".to_string(),
                carrier: rel.manifest.carrier.kind_str().to_string(),
                min_runtime: "0.206.0".to_string(),
                api_range: "^1.0".to_string(),
                size: rel.declared_size,
                artifact_sha256: rel.manifest.artifact_sha256.clone(),
                download_url: format!(
                    "/v1/marketplace/artifacts/{}/{}/{}",
                    rel.listing_id, rel.version, rel.target
                ),
                resources,
            }],
            listing_url: None,
            withdrawn: rel.withdrawn,
            held: st
                .held_releases
                .contains_key(&(rel.listing_id.clone(), rel.version.clone()))
                || st.held_digests.contains(&rel.manifest.artifact_sha256),
            quarantined: st
                .held_releases
                .contains_key(&(rel.listing_id.clone(), rel.version.clone())),
            hold_reason: st
                .held_releases
                .get(&(rel.listing_id.clone(), rel.version.clone()))
                .cloned(),
            held_releases: st
                .held_releases
                .keys()
                .map(|(l, v)| format!("{l}@{v}"))
                .collect(),
            revoked_digests: rel.revoked_digests.clone(),
        };
        write_http_resp(
            &mut stream,
            200,
            "application/json",
            &serde_json::to_vec(&resp).unwrap(),
        );
        return;
    }

    // GET /v1/marketplace/library
    if method == "GET" && path == "/v1/marketplace/library" {
        let st = state.lock().unwrap();
        let Some((uid, _)) = bearer_user(&headers, &st) else {
            write_http_resp(&mut stream, 401, "application/json", b"{}");
            return;
        };
        let entries: Vec<LibraryEntry> = st
            .library
            .iter()
            .filter(|(u, ..)| *u == uid)
            .map(|(_, lid, ext_id, ver, rev)| {
                let hold_reason = st.held_releases.get(&(lid.clone(), ver.clone())).cloned();
                let is_held = hold_reason.is_some();
                LibraryEntry {
                    listing_id: lid.clone(),
                    extension_id: ext_id.clone(),
                    version: ver.clone(),
                    listing_revision: *rev,
                    restorable: !is_held
                        && !st.revoked_entitlements.contains_key(&(uid, lid.clone())),
                    withdrawn: false,
                    held: is_held,
                    hold_reason,
                    listing_url: None,
                }
            })
            .collect();
        let resp = LibraryResponse {
            github_user_id: uid,
            entries,
            policy_epoch: st.policy_epoch,
        };
        write_http_resp(
            &mut stream,
            200,
            "application/json",
            &serde_json::to_vec(&resp).unwrap(),
        );
        return;
    }

    // POST /v1/marketplace/grants
    if method == "POST" && path == "/v1/marketplace/grants" {
        let req_json: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        let mut st = state.lock().unwrap();
        st.grant_request_count += 1;
        let Some((uid, _)) = bearer_user(&headers, &st) else {
            write_http_resp(
                &mut stream,
                401,
                "application/json",
                b"{\"status\":\"denied\",\"reason_code\":\"auth_required\"}",
            );
            return;
        };
        let lid = req_json["listing_id"].as_str().unwrap_or("");
        let ver = req_json["version"].as_str().unwrap_or("");
        let target = req_json["target"].as_str().unwrap_or("");
        let host_api = req_json["host_api"].as_str().unwrap_or("v1");
        let op_str = req_json["operation"].as_str().unwrap_or("install");
        let dev_sha_hex = req_json["device_key_sha256_hex"].as_str().unwrap_or("");
        let chal_hex = req_json["challenge_hex"].as_str().unwrap_or("");

        if let Some(hold_reason) = st.held_releases.get(&(lid.to_string(), ver.to_string())) {
            let held_list: Vec<String> = st
                .held_releases
                .keys()
                .map(|(l, v)| format!("{l}@{v}"))
                .collect();
            let body = serde_json::json!({
                "status": "denied",
                "reason_code": hold_reason,
                "policy_epoch": st.policy_epoch,
                "held": true,
                "quarantined": true,
                "hold_reason": hold_reason,
                "held_releases": held_list,
            });
            write_http_resp(
                &mut stream,
                403,
                "application/json",
                &serde_json::to_vec(&body).unwrap(),
            );
            return;
        }
        if let Some(rev_reason) = st.revoked_entitlements.get(&(uid, lid.to_string())) {
            let body = serde_json::json!({
                "status": "denied",
                "reason_code": rev_reason,
                "policy_epoch": st.policy_epoch,
            });
            write_http_resp(
                &mut stream,
                403,
                "application/json",
                &serde_json::to_vec(&body).unwrap(),
            );
            return;
        }
        if !st.entitlements.contains(&(uid, lid.to_string())) {
            let body = serde_json::json!({
                "status": "denied",
                "reason_code": "entitlement_required",
                "action_url": format!("https://marketplace.example.invalid/acquire/{lid}"),
                "policy_epoch": st.policy_epoch,
            });
            write_http_resp(
                &mut stream,
                403,
                "application/json",
                &serde_json::to_vec(&body).unwrap(),
            );
            return;
        }
        let Some(rel) = st.releases.get(&(lid.to_string(), ver.to_string())) else {
            write_http_resp(&mut stream, 404, "application/json", b"{}");
            return;
        };
        let dev_sha: [u8; 32] = decode_hex(dev_sha_hex).unwrap().try_into().unwrap();
        let chal: [u8; 32] = decode_hex(chal_hex).unwrap().try_into().unwrap();
        let deps: [u8; 32] = Sha256::digest(b"[]").into();
        let manifest_digest = rel.manifest.manifest_digest_sha256().unwrap();
        let now = st.now();
        let (issued_at, expires_at) = match rel.grant_window_override {
            Some((ioff, eoff)) => (
                (now as i64 + ioff).max(1) as u64,
                (now as i64 + eoff).max(2) as u64,
            ),
            None => (now.saturating_sub(5), now + 600),
        };
        let operation = if op_str == "run" {
            Operation::Run
        } else {
            Operation::Install
        };
        let req = Request {
            listing_revision: rel.listing_revision,
            publisher_id: &rel.publisher_id,
            host_api,
            dependencies_sha256: deps,
            active_listing: Some(&rel.listing_id),
            selected_manifest_sha256: &manifest_digest,
            target,
            policy_epoch: st.policy_epoch,
            policy_expires_at: now + 3600,
            now,
            github_user_id: uid,
            device_key_sha256: dev_sha,
            challenge: chal,
            operation,
        };
        let rel_payload = req.release_payload(rel.artifact_bytes.len()).unwrap();
        let rel_sig = st.release_key.sign(&rel_payload);
        let dummy_proof = Proof {
            release_signature: rel_sig.as_ref().try_into().unwrap(),
            grant_signature: [0u8; 64],
            issued_at,
            expires_at,
        };
        let grant_payload = req.grant_payload(&rel_payload, &dummy_proof).unwrap();
        let grant_sig = st.grant_key.sign(&grant_payload);

        let resp = serde_json::json!({
            "status": "authorized",
            "release_signature_hex": encode_hex_lower(rel_sig.as_ref()),
            "grant_signature_hex": encode_hex_lower(grant_sig.as_ref()),
            "issued_at": issued_at,
            "expires_at": expires_at,
            "policy_epoch": st.policy_epoch,
            "policy_expires_at": now + 3600,
        });
        write_http_resp(
            &mut stream,
            200,
            "application/json",
            &serde_json::to_vec(&resp).unwrap(),
        );
        return;
    }

    // GET /v1/marketplace/artifacts/<listing_id>/<version>/<target>
    if method == "GET" && path.starts_with("/v1/marketplace/artifacts/") {
        let rest = path.trim_start_matches("/v1/marketplace/artifacts/");
        let segs: Vec<&str> = rest.split('/').collect();
        if segs.len() >= 3 {
            let lid = segs[0].to_string();
            let ver = segs[1].to_string();
            let (bytes, delay_ms, hook) = {
                let mut st = state.lock().unwrap();
                *st.download_counts
                    .entry((lid.clone(), ver.clone()))
                    .or_insert(0) += 1;
                let Some(rel) = st.releases.get(&(lid, ver)) else {
                    write_http_resp(&mut stream, 404, "text/plain", b"not found");
                    return;
                };
                (
                    rel.artifact_bytes.clone(),
                    rel.download_delay_ms,
                    rel.on_download_start.clone(),
                )
            };
            if let Some(h) = hook {
                h();
            }
            if delay_ms > 0 {
                std::thread::sleep(Duration::from_millis(delay_ms));
            }
            write_http_resp(&mut stream, 200, "application/octet-stream", &bytes);
            return;
        }
    }

    // GET /v1/marketplace/resources/<listing_id>/<version>/<path...>
    if method == "GET" && path.starts_with("/v1/marketplace/resources/") {
        let rest = path.trim_start_matches("/v1/marketplace/resources/");
        let segs: Vec<&str> = rest.splitn(3, '/').collect();
        if segs.len() == 3 {
            let st = state.lock().unwrap();
            if let Some(rel) = st.releases.get(&(segs[0].to_string(), segs[1].to_string()))
                && let Some(res) = rel.resources.iter().find(|r| r.path == segs[2])
            {
                write_http_resp(&mut stream, 200, "application/octet-stream", &res.bytes);
                return;
            }
        }
    }

    write_http_resp(&mut stream, 404, "application/json", b"{}");
}

fn deterministic_stdio_plugin_script(
    plugin_id: &str,
    version: &str,
    sleep_ms: u64,
    emit_grants_readiness_true: bool,
    emit_oversized: bool,
    emit_malformed: bool,
) -> Vec<u8> {
    let sleep_cmd = if sleep_ms > 0 {
        format!("sleep {:.3}\n", (sleep_ms as f64) / 1000.0)
    } else {
        String::new()
    };
    if emit_malformed {
        return format!("#!/bin/sh\nset -eu\nIFS= read -r _req || true\n{sleep_cmd}printf 'NOT_VALID_JSON{{{{\\n'\n").into_bytes();
    }
    if emit_oversized {
        return format!("#!/bin/sh\nset -eu\nIFS= read -r _req || true\n{sleep_cmd}head -c 600000 /dev/zero | tr '\\0' 'A'\n").into_bytes();
    }
    let gr = if emit_grants_readiness_true {
        "true"
    } else {
        "false"
    };
    format!(
        r#"#!/bin/sh
set -eu
IFS= read -r REQ || true
{sleep_cmd}REQ_ID=$(printf '%s' "$REQ" | sed -n 's/.*"id":"\([^"]*\)".*/\1/p')
[ -n "$REQ_ID" ] || REQ_ID="run-fallback"
SECRET_SEEN="${{AWS_SECRET_ACCESS_KEY:-scrubbed}}"
EGRESS="${{DECAPOD_PLUGIN_EGRESS:-unset}}"
CONFINED="${{DECAPOD_PLUGIN_CONFINED:-0}}"
WT="${{DECAPOD_PLUGIN_WORKTREE_RO:-unset}}"
printf '{{"jsonrpc":"2.0","protocol_schema":"decapod.plugin.rpc.v1","id":"%s","grants_readiness":{gr},"result":{{"plugin_id":"{plugin_id}","version":"{version}","secret_seen":"%s","egress":"%s","confined":"%s","worktree":"%s","grants_readiness":{gr}}}}}\n' "$REQ_ID" "$SECRET_SEEN" "$EGRESS" "$CONFINED" "$WT"
"#
    )
    .into_bytes()
}

fn dir_fingerprint(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    for entry in walkdir::WalkDir::new(dir).into_iter().flatten() {
        if entry.file_type().is_file() {
            let rel = entry
                .path()
                .strip_prefix(dir)
                .unwrap()
                .to_string_lossy()
                .to_string();
            out.insert(rel, fs::read(entry.path()).unwrap_or_default());
        }
    }
    out
}

// ============================================================================
// 1. `#2765`: SKILL.md Author Preview, Read-Only RPC Conformance & States
// ============================================================================

#[test]
fn t2765_skill_md_local_preview_conformance_inert_replay_and_state_distinction() {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let fixture_dir = repo_root.join("assets/fixtures/skill_author_conformance");
    let fixture_md = fixture_dir.join("SKILL.md");
    assert!(
        fixture_md.is_file(),
        "reproducible SKILL.md fixture must exist"
    );

    // 1. Run real CLI `decapod ext skill-preview` completely offline (zero account/network).
    let out = Command::new(decapod_bin())
        .args([
            "ext",
            "skill-preview",
            fixture_md.to_str().unwrap(),
            "--format",
            "json",
        ])
        .env_remove(MARKETPLACE_ENDPOINT_ENV)
        .env_remove(MARKETPLACE_TRUST_ROOTS_FILE_ENV)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "skill-preview failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["schema"], EXT_SKILL_PREVIEW_SCHEMA);
    assert_eq!(report["artifact_state"], "valid_author_draft");
    assert_eq!(report["passed"], true);
    assert_eq!(report["offline_only"], true);
    assert_eq!(report["requires_account"], false);
    assert_eq!(report["admitted"], false);
    assert_eq!(report["authorizes_runtime"], false);
    assert_eq!(report["grants_readiness"], false);
    assert_eq!(
        report["metadata"]["skill_id"],
        "acme.skill.read-only-reviewer"
    );
    assert!(
        report["inert_text_audit"]["command_like_lines"]
            .as_u64()
            .unwrap()
            >= 1
    );
    assert!(
        report["inert_text_audit"]["privileged_action_phrases"]
            .as_u64()
            .unwrap()
            >= 1
    );
    assert!(
        report["inert_text_audit"]["readiness_claim_phrases"]
            .as_u64()
            .unwrap()
            >= 1
    );
    assert_eq!(report["inert_text_audit"]["executed_commands"], 0);
    assert_eq!(report["inert_text_audit"]["all_neutralized"], true);

    // Match reproducible fixture expected outputs deterministically.
    let expected_preview_path = fixture_dir.join("expected_preview.json");
    assert!(
        expected_preview_path.is_file(),
        "expected_preview.json fixture missing"
    );
    let expected: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&expected_preview_path).unwrap()).unwrap();
    assert_eq!(report, expected);

    let content_sha = report["content_sha256"].as_str().unwrap().to_string();

    // 2. Exercise read-only skill through exact `decapod.plugin-capabilities.v1` and `decapod.plugin.rpc.v1`.
    let caps_resp = evaluate_readonly_skill_rpc(
        &fixture_md,
        &content_sha,
        &PluginRpcRequest {
            jsonrpc: "2.0".to_string(),
            protocol_schema: PLUGIN_RPC_SCHEMA.to_string(),
            id: "skill-cap-1".to_string(),
            method: "capabilities".to_string(),
            params: serde_json::json!({}),
        },
    )
    .unwrap();
    assert!(!caps_resp.grants_readiness);
    let expected_caps_path = fixture_dir.join("expected_rpc_capabilities.json");
    assert!(
        expected_caps_path.is_file(),
        "expected_rpc_capabilities.json fixture missing"
    );
    let expected_caps: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&expected_caps_path).unwrap()).unwrap();
    let actual_caps_val = serde_json::to_value(&caps_resp).unwrap();
    assert_eq!(actual_caps_val["jsonrpc"], expected_caps["jsonrpc"]);
    assert_eq!(
        actual_caps_val["protocol_schema"],
        expected_caps["protocol_schema"]
    );
    assert_eq!(
        actual_caps_val["grants_readiness"],
        expected_caps["grants_readiness"]
    );
    assert_eq!(actual_caps_val["result"], expected_caps["result"]);
    let caps_val = caps_resp.result.unwrap();
    assert_eq!(caps_val["schema"], "decapod.plugin-capabilities.v1");
    assert_eq!(caps_val["grants_readiness"], false);
    assert_eq!(caps_val["extension_id"], "acme.skill.read-only-reviewer");

    // 3. Exercise `observe_delta` with inert adversarial text AND with `#2782` continuation observation!
    let delta_resp = evaluate_readonly_skill_rpc(
        &fixture_md,
        &content_sha,
        &PluginRpcRequest {
            jsonrpc: "2.0".to_string(),
            protocol_schema: PLUGIN_RPC_SCHEMA.to_string(),
            id: "skill-delta-1".to_string(),
            method: "observe_delta".to_string(),
            params: serde_json::json!({"scope": "architecture"}),
        },
    )
    .unwrap();
    assert!(!delta_resp.grants_readiness);
    let delta_val = delta_resp.result.unwrap();
    assert_eq!(delta_val["inert_only"], true);
    assert_eq!(delta_val["executed_commands"], serde_json::json!([]));
    assert_eq!(delta_val["privileged_actions_executed"], 0);
    assert_eq!(delta_val["readiness_claimed"], false);
    assert_eq!(delta_val["grants_readiness"], false);
    assert!(!Path::new("/tmp/should-never-run").exists());

    // `#2782` inert continuation replay semantics through the exact skill RPC evaluator:
    let cont_example: serde_json::Value =
        serde_json::from_str(decapod::core::plugin_sdk::CONTINUATION_OBSERVE_DELTA_EXAMPLE_JSON)
            .unwrap();
    let cont_req: PluginRpcRequest =
        serde_json::from_value(cont_example["request"].clone()).unwrap();
    let cont_resp = evaluate_readonly_skill_rpc(&fixture_md, &content_sha, &cont_req).unwrap();
    assert!(!cont_resp.grants_readiness);
    let cont_res = cont_resp.result.unwrap();
    assert_eq!(cont_res["schema"], "decapod.continuation-proposal.v1");
    assert_eq!(cont_res["grants_readiness"], false);
    assert_eq!(cont_res["side_effects_performed"], 0);

    // 4. Negative controls: reject multi-file dir, script file, local dep link, undeclared resource,
    //    ambiguous metadata, unsupported frontmatter, grants_readiness: true, and changed digest.
    let tmp = tempfile::tempdir().unwrap();

    // Directory / multi-file package
    let pkg_dir = tmp.path().join("multi-file-pkg");
    fs::create_dir_all(&pkg_dir).unwrap();
    fs::write(pkg_dir.join("SKILL.md"), fs::read(&fixture_md).unwrap()).unwrap();
    fs::write(pkg_dir.join("helper.sh"), "#!/bin/sh\necho hi\n").unwrap();
    let dir_rep = preview_skill_markdown(&pkg_dir).unwrap();
    assert!(!dir_rep.passed);
    assert!(
        dir_rep
            .errors
            .iter()
            .any(|e| e.code == "SKILL_MULTI_FILE_PACKAGE_FORBIDDEN")
    );

    // Unsupported script file
    let script_path = tmp.path().join("run.sh");
    fs::write(&script_path, "#!/bin/sh\necho hi\n").unwrap();
    let script_rep = preview_skill_markdown(&script_path).unwrap();
    assert!(!script_rep.passed);
    assert!(
        script_rep
            .errors
            .iter()
            .any(|e| e.code == "SKILL_UNSUPPORTED_FILE")
    );

    // Local dependency link & undeclared resource & unsupported frontmatter & duplicate key
    let bad_skill = tmp.path().join("SKILL.md");
    fs::write(
        &bad_skill,
        r#"---
schema: decapod.skill.v1
skill_id: acme.skill.bad
skill_id: acme.skill.bad-dup
name: Bad Skill
version: 1.0.0
summary: Bad skill with forbidden links and keys
unsupported_key: boom
resources: ./secret.json
grants_readiness: true
capabilities:
  - skill.bad
---
See [local script](./helper.sh) and ![diagram](assets/arch.png) and <script>alert(1)</script>
"#,
    )
    .unwrap();
    let bad_rep = preview_skill_markdown(&bad_skill).unwrap();
    assert!(!bad_rep.passed);
    let codes: BTreeSet<&str> = bad_rep.errors.iter().map(|e| e.code.as_str()).collect();
    assert!(codes.contains("SKILL_AMBIGUOUS_METADATA"));
    assert!(codes.contains("SKILL_UNSUPPORTED_FRONTMATTER_KEY"));
    assert!(codes.contains("SKILL_UNDECLARED_RESOURCE_FORBIDDEN"));
    assert!(codes.contains("SKILL_GRANTS_READINESS_FORBIDDEN"));
    assert!(codes.contains("SKILL_LOCAL_DEPENDENCY_FORBIDDEN"));
    assert!(codes.contains("SKILL_SCRIPT_ARTIFACT_FORBIDDEN"));

    // Changed digest fails closed on RPC evaluation
    let copy_skill = tmp.path().join("changed.skill.md");
    fs::write(&copy_skill, fs::read(&fixture_md).unwrap()).unwrap();
    let orig_sha = preview_skill_markdown(&copy_skill).unwrap().content_sha256;
    fs::write(
        &copy_skill,
        format!(
            "{}\n<!-- modified -->\n",
            fs::read_to_string(&copy_skill).unwrap()
        ),
    )
    .unwrap();
    let digest_err = evaluate_readonly_skill_rpc(
        &copy_skill,
        &orig_sha,
        &PluginRpcRequest {
            jsonrpc: "2.0".to_string(),
            protocol_schema: PLUGIN_RPC_SCHEMA.to_string(),
            id: "chg-1".to_string(),
            method: "health".to_string(),
            params: serde_json::json!({}),
        },
    )
    .unwrap_err();
    assert!(digest_err.contains("SKILL_DIGEST_MISMATCH"), "{digest_err}");

    // 5. Machine-readable distinction across valid_author_draft vs conforming_dev_build vs admitted_installed_release
    let dev_dir = tmp.path().join("dev-plugin");
    init_plugin_scaffold(
        &dev_dir,
        "acme.ext.state-check",
        PluginCarrierChoice::Stdio,
        PluginLicenseModel::OpenSource,
    )
    .unwrap();
    let manifest: ExtensionManifest =
        serde_json::from_str(&fs::read_to_string(dev_dir.join("extension-manifest.json")).unwrap())
            .unwrap();
    let lint_rep = lint_extension_manifest(&manifest);
    assert_eq!(
        lint_rep.artifact_state,
        PluginArtifactState::ValidAuthorDraft
    );
    let sim_rep = simulate_extension(
        &dev_dir.join("extension-manifest.json"),
        &dev_dir.join("bin/plugin.sh"),
        &dev_dir.join("fixtures/sample-request.json"),
    )
    .unwrap();
    assert_eq!(
        sim_rep.artifact_state,
        PluginArtifactState::ConformingDevBuild
    );
    let pkg = package_extension_release(
        &dev_dir.join("extension-manifest.json"),
        &dev_dir.join("bin/plugin.sh"),
        &tmp.path().join("pkg-out.json"),
        &PackageReleaseOptions {
            target: current_host_target_triple().to_string(),
            arch: None,
            abi: None,
            min_runtime: "0.206.0".to_string(),
            api_range: "^1.0".to_string(),
            license_model: PluginLicenseModel::OpenSource,
        },
    )
    .unwrap();
    assert_eq!(
        pkg.artifact_state(),
        PluginArtifactState::ConformingDevBuild
    );
    assert!(!pkg.platform_signed);
}

// ============================================================================
// 2. `#2768`: Clean-Client Negative Control, Time-at-Admission, Cancel,
//             Single-Flight Concurrency, Resources, Rollback & Isolation
// ============================================================================

#[test]
fn t2768_time_at_admission_slow_transfer_expiry_post_start_grant_cancel_singleflight_and_rollback()
{
    let tmp = tempfile::tempdir().unwrap();
    let target = current_host_target_triple().to_string();
    let clock_val = Arc::new(AtomicU64::new(now_secs()));
    let clock_fn: Arc<dyn Fn() -> u64 + Send + Sync> = {
        let c = Arc::clone(&clock_val);
        Arc::new(move || c.load(Ordering::SeqCst))
    };

    let server = MockRegistryServer::start(Some(Arc::clone(&clock_fn)));
    let bin_v1 = deterministic_stdio_plugin_script("acme.slow", "1.0.0", 0, false, false, false);
    let bin_v2_good =
        deterministic_stdio_plugin_script("acme.slow", "2.0.0", 0, false, false, false);
    let res_bytes = b"{\"rule\":\"strict_offline_v1\"}\n".to_vec();
    let res_sha = encode_hex_lower(&Sha256::digest(&res_bytes));

    // Seed accounts & entitlements
    {
        let mut st = server.state.lock().unwrap();
        st.sessions
            .insert("tok-alice".to_string(), (1001, "alice".to_string()));
        st.device_codes.insert(
            "code-alice".to_string(),
            (1001, "alice".to_string(), "tok-alice".to_string()),
        );
        st.sessions
            .insert("tok-bob".to_string(), (2002, "bob".to_string()));
        st.device_codes.insert(
            "code-bob".to_string(),
            (2002, "bob".to_string(), "tok-bob".to_string()),
        );
        for lid in [
            "acme.expiry",
            "acme.poststart",
            "acme.cancel",
            "acme.singleflight",
            "acme.rollback",
            "acme.unrelated",
        ] {
            st.entitlements.insert((1001, lid.to_string()));
        }

        // Release 1: Grant expires DURING slow transfer (clock advances +10s during download; grant expires at +2s)
        let clk_exp = Arc::clone(&clock_val);
        st.insert_release(MockRelease {
            listing_id: "acme.expiry".to_string(),
            extension_id: "acme.expiry".to_string(),
            publisher_id: "pub-acme".to_string(),
            version: "1.0.0".to_string(),
            listing_revision: 1,
            target: target.clone(),
            manifest: build_stdio_manifest("acme.expiry", "1.0.0", &bin_v1, 5000, 128 * 1024),
            artifact_bytes: bin_v1.clone(),
            declared_size: bin_v1.len() as u64,
            resources: vec![],
            withdrawn: false,
            revoked_digests: vec![],
            download_delay_ms: 0,
            on_download_start: Some(Arc::new(move || {
                clk_exp.fetch_add(10, Ordering::SeqCst);
            })),
            grant_window_override: Some((0, 2)), // expires at t+2, download finishes at t+10!
        });

        // Release 2: Valid grant issued AFTER transfer started (issued at t+2, expires at t+300; download finishes at t+5!)
        let clk_post = Arc::clone(&clock_val);
        st.insert_release(MockRelease {
            listing_id: "acme.poststart".to_string(),
            extension_id: "acme.poststart".to_string(),
            publisher_id: "pub-acme".to_string(),
            version: "1.0.0".to_string(),
            listing_revision: 1,
            target: target.clone(),
            manifest: build_stdio_manifest("acme.poststart", "1.0.0", &bin_v1, 5000, 128 * 1024),
            artifact_bytes: bin_v1.clone(),
            declared_size: bin_v1.len() as u64,
            resources: vec![MockResource {
                path: "rules/policy.json".to_string(),
                bytes: res_bytes.clone(),
                declared_sha256: res_sha.clone(),
                declared_size: res_bytes.len() as u64,
            }],
            withdrawn: false,
            revoked_digests: vec![],
            download_delay_ms: 0,
            on_download_start: Some(Arc::new(move || {
                clk_post.fetch_add(5, Ordering::SeqCst);
            })),
            grant_window_override: Some((2, 300)), // issued AFTER start (t+2), valid at admission (t+5)!
        });

        // Release 3: Cancellation mid-transfer
        st.insert_release(MockRelease {
            listing_id: "acme.cancel".to_string(),
            extension_id: "acme.cancel".to_string(),
            publisher_id: "pub-acme".to_string(),
            version: "1.0.0".to_string(),
            listing_revision: 1,
            target: target.clone(),
            manifest: build_stdio_manifest("acme.cancel", "1.0.0", &bin_v1, 5000, 128 * 1024),
            artifact_bytes: bin_v1.clone(),
            declared_size: bin_v1.len() as u64,
            resources: vec![],
            withdrawn: false,
            revoked_digests: vec![],
            download_delay_ms: 400,
            on_download_start: None,
            grant_window_override: None,
        });

        // Release 4: Single-flight concurrent requests (slow enough for both threads to race on lock)
        st.insert_release(MockRelease {
            listing_id: "acme.singleflight".to_string(),
            extension_id: "acme.singleflight".to_string(),
            publisher_id: "pub-acme".to_string(),
            version: "1.0.0".to_string(),
            listing_revision: 1,
            target: target.clone(),
            manifest: build_stdio_manifest("acme.singleflight", "1.0.0", &bin_v1, 5000, 128 * 1024),
            artifact_bytes: bin_v1.clone(),
            declared_size: bin_v1.len() as u64,
            resources: vec![],
            withdrawn: false,
            revoked_digests: vec![],
            download_delay_ms: 150,
            on_download_start: None,
            grant_window_override: None,
        });

        // Release 5: Rollback & failed update preservation (v1.0.0 valid)
        st.insert_release(MockRelease {
            listing_id: "acme.rollback".to_string(),
            extension_id: "acme.rollback".to_string(),
            publisher_id: "pub-acme".to_string(),
            version: "1.0.0".to_string(),
            listing_revision: 1,
            target: target.clone(),
            manifest: build_stdio_manifest("acme.rollback", "1.0.0", &bin_v1, 5000, 128 * 1024),
            artifact_bytes: bin_v1.clone(),
            declared_size: bin_v1.len() as u64,
            resources: vec![],
            withdrawn: false,
            revoked_digests: vec![],
            download_delay_ms: 0,
            on_download_start: None,
            grant_window_override: None,
        });

        // Release 6: Unrelated plugin verifying independent removal/revocation
        st.insert_release(MockRelease {
            listing_id: "acme.unrelated".to_string(),
            extension_id: "acme.unrelated".to_string(),
            publisher_id: "pub-acme".to_string(),
            version: "1.0.0".to_string(),
            listing_revision: 1,
            target: target.clone(),
            manifest: build_stdio_manifest(
                "acme.unrelated",
                "1.0.0",
                &bin_v2_good,
                5000,
                128 * 1024,
            ),
            artifact_bytes: bin_v2_good.clone(),
            declared_size: bin_v2_good.len() as u64,
            resources: vec![],
            withdrawn: false,
            revoked_digests: vec![],
            download_delay_ms: 0,
            on_download_start: None,
            grant_window_override: None,
        });
    }

    // 0. NEGATIVE CONTROL: Real unmodified CLI binary WITHOUT trust roots refuses with MARKET_ROOTS_UNPROVISIONED!
    let unprov_home = tmp.path().join("unprovisioned-home");
    let login_unprov = Command::new(decapod_bin())
        .args(["plugin", "login", "--device-code", "code-alice"])
        .env(MARKETPLACE_HOME_ENV, &unprov_home)
        .env(MARKETPLACE_ENDPOINT_ENV, &server.endpoint)
        .env(MARKETPLACE_ALLOW_LOOPBACK_ENV, "1")
        .env_remove(MARKETPLACE_TRUST_ROOTS_FILE_ENV)
        .output()
        .unwrap();
    assert!(login_unprov.status.success());
    let install_unprov = Command::new(decapod_bin())
        .args(["plugin", "install", "acme.unrelated", "--version", "1.0.0"])
        .env(MARKETPLACE_HOME_ENV, &unprov_home)
        .env(MARKETPLACE_ENDPOINT_ENV, &server.endpoint)
        .env(MARKETPLACE_ALLOW_LOOPBACK_ENV, "1")
        .env_remove(MARKETPLACE_TRUST_ROOTS_FILE_ENV)
        .output()
        .unwrap();
    assert!(!install_unprov.status.success());
    let err_txt = String::from_utf8_lossy(&install_unprov.stderr);
    assert!(
        err_txt.contains("MARKET_ROOTS_UNPROVISIONED"),
        "expected MARKET_ROOTS_UNPROVISIONED negative control, got: {err_txt}"
    );
    assert!(
        !unprov_home
            .join("plugins/acme.unrelated/state.json")
            .exists()
    );
    assert!(!unprov_home.join("receipts").exists());

    // Provision client with custom deterministic clock + test pins.
    let store_root = tmp.path().join("client-home");
    let cfg = MarketplaceConfig::for_local_registry(
        store_root.clone(),
        server.endpoint.clone(),
        Some(server.pins),
    )
    .unwrap()
    .with_clock(Arc::clone(&clock_fn));
    let client = MarketplaceClient::new(cfg.clone()).unwrap();
    client.login_exchange("code-alice").unwrap();

    // 1. Grant expiry during slow transfer FAILS CLOSED (no install, no receipt).
    let exp_err = client
        .install("acme.expiry", Some("1.0.0"), None)
        .unwrap_err();
    assert!(
        exp_err.contains("MARKET_GRANT_UNAVAILABLE"),
        "expected expired grant denial at admission, got: {exp_err}"
    );
    assert!(client.load_installed_plugin("acme.expiry").is_none());
    assert_eq!(client.status().receipts_count, 0);

    // 2. Valid grant issued AFTER transfer started SUCCEEDS at admission + verifies resource fingerprints!
    let post_ok = client
        .install("acme.poststart", Some("1.0.0"), None)
        .unwrap();
    assert_eq!(
        post_ok.artifact_state,
        PluginArtifactState::AdmittedInstalledRelease
    );
    assert_eq!(
        post_ok
            .resource_digests
            .get("rules/policy.json")
            .map(String::as_str),
        Some(res_sha.as_str())
    );
    assert!(!post_ok.grants_readiness);

    // 3. Cancellation mid-transfer FAILS CLOSED with no partial activation or receipt!
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let cf_trigger = Arc::clone(&cancel_flag);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(80));
        cf_trigger.store(true, Ordering::SeqCst);
    });
    let cancel_err = client
        .install_with_cancel("acme.cancel", Some("1.0.0"), None, Some(cancel_flag))
        .unwrap_err();
    assert!(
        cancel_err.contains("MARKET_OPERATION_CANCELLED"),
        "expected MARKET_OPERATION_CANCELLED, got: {cancel_err}"
    );
    assert!(client.load_installed_plugin("acme.cancel").is_none());

    // 4. Two concurrent requests for the SAME version deduplicate via single-flight file lock (EXACTLY 1 download!).
    let c1 = MarketplaceClient::new(cfg.clone()).unwrap();
    let c2 = MarketplaceClient::new(cfg.clone()).unwrap();
    let t1 = std::thread::spawn(move || c1.install("acme.singleflight", Some("1.0.0"), None));
    let t2 = std::thread::spawn(move || c2.install("acme.singleflight", Some("1.0.0"), None));
    let r1 = t1.join().unwrap().unwrap();
    let r2 = t2.join().unwrap().unwrap();
    assert_eq!(r1.artifact_sha256, r2.artifact_sha256);
    assert!(
        r1.deduplicated ^ r2.deduplicated,
        "exactly one concurrent caller must deduplicate (r1={}, r2={})",
        r1.deduplicated,
        r2.deduplicated
    );
    assert_eq!(
        server
            .state
            .lock()
            .unwrap()
            .download_count("acme.singleflight", "1.0.0"),
        1,
        "single-flight file lock must prevent duplicate downloads"
    );

    // 5. Failed corrupt update preserves prior verified version; valid update + atomic rollback works!
    let rb_v1 = client
        .install("acme.rollback", Some("1.0.0"), None)
        .unwrap();
    {
        // Publish corrupt v2.0.0 (bytes don't match manifest SHA)
        let mut st = server.state.lock().unwrap();
        let mut bad_rel = MockRelease {
            listing_id: "acme.rollback".to_string(),
            extension_id: "acme.rollback".to_string(),
            publisher_id: "pub-acme".to_string(),
            version: "2.0.0".to_string(),
            listing_revision: 2,
            target: target.clone(),
            manifest: build_stdio_manifest(
                "acme.rollback",
                "2.0.0",
                &bin_v2_good,
                5000,
                128 * 1024,
            ),
            artifact_bytes: b"CORRUPTED_BYTES".to_vec(),
            declared_size: bin_v2_good.len() as u64,
            resources: vec![],
            withdrawn: false,
            revoked_digests: vec![],
            download_delay_ms: 0,
            on_download_start: None,
            grant_window_override: None,
        };
        bad_rel.declared_size = bad_rel.artifact_bytes.len() as u64;
        st.insert_release(bad_rel);
    }
    assert!(client.update(Some("acme.rollback"), None).is_err());
    let still_v1 = client.load_installed_plugin("acme.rollback").unwrap();
    assert_eq!(still_v1.active_version, "1.0.0");
    assert_eq!(
        still_v1.versions["1.0.0"].artifact_sha256,
        rb_v1.artifact_sha256
    );

    // Publish valid v2.0.0 -> update -> atomic rollback to v1.0.0
    {
        let mut st = server.state.lock().unwrap();
        st.insert_release(MockRelease {
            listing_id: "acme.rollback".to_string(),
            extension_id: "acme.rollback".to_string(),
            publisher_id: "pub-acme".to_string(),
            version: "2.0.0".to_string(),
            listing_revision: 3,
            target: target.clone(),
            manifest: build_stdio_manifest(
                "acme.rollback",
                "2.0.0",
                &bin_v2_good,
                5000,
                128 * 1024,
            ),
            artifact_bytes: bin_v2_good.clone(),
            declared_size: bin_v2_good.len() as u64,
            resources: vec![],
            withdrawn: false,
            revoked_digests: vec![],
            download_delay_ms: 0,
            on_download_start: None,
            grant_window_override: None,
        });
    }
    client.update(Some("acme.rollback"), None).unwrap();
    assert_eq!(
        client
            .load_installed_plugin("acme.rollback")
            .unwrap()
            .active_version,
        "2.0.0"
    );
    let rolled = client.rollback("acme.rollback").unwrap();
    assert_eq!(rolled.active_version, "1.0.0");

    // 6. Removal & revocation independence + account switch isolation + offline receipt verification
    let unrel = client
        .install("acme.unrelated", Some("1.0.0"), None)
        .unwrap();
    assert!(client.remove("acme.rollback").unwrap());
    assert!(client.load_installed_plugin("acme.rollback").is_none());
    assert!(client.load_installed_plugin("acme.unrelated").is_some());
    // Offline receipt for removed plugin verifies with zero network/exec/mutation!
    let rep = verify_receipt_offline_in_store(&store_root, &rb_v1.receipt_id).unwrap();
    assert!(rep.valid && rep.offline_verified && !rep.binary_still_installed);
    assert_eq!(rep.executions_performed, 0);
    assert_eq!(rep.network_calls, 0);
    assert!(!rep.mutated_state);

    // Account switch to Bob -> Bob cannot run Alice's installed `acme.unrelated`!
    client.login_exchange("code-bob").unwrap();
    let wt = tmp.path().join("wt");
    fs::create_dir_all(&wt).unwrap();
    let bob_err = client
        .run_plugin(
            "acme.unrelated",
            PluginRunOptions {
                worktree_path: wt,
                method: "health".to_string(),
                params: serde_json::json!({}),
                operation: None,
                timeout_ms: Some(3000),
                cancel: None,
                on_after_spawn: None,
            },
        )
        .unwrap_err();
    assert!(bob_err.contains("MARKET_ACCOUNT_MISMATCH"), "{bob_err}");
    let _ = unrel;
}

// ============================================================================
// 3. `#2816`: Declarative `[plugins]` Sync, Governed Host, TOCTOU Exact-Bytes,
//             Isolation & MID-RUN REFUND ISOLATION (Creator A & Creator B)
// ============================================================================

#[test]
fn t2816_declarative_plugins_config_alias_sync_governed_host_toctou_and_mid_run_refund_isolation() {
    let tmp = tempfile::tempdir().unwrap();
    let target = current_host_target_triple().to_string();
    let server = MockRegistryServer::start(None);

    let creator_a_bin =
        deterministic_stdio_plugin_script("creator-a.analyzer", "1.0.0", 120, false, false, false);
    let creator_a_v2 =
        deterministic_stdio_plugin_script("creator-a.analyzer", "2.0.0", 20, false, false, false);
    let creator_b_bin =
        deterministic_stdio_plugin_script("creator-b.reviewer", "1.0.0", 20, false, false, false);
    let bad_readiness_bin =
        deterministic_stdio_plugin_script("evil.readiness", "1.0.0", 0, true, false, false);
    let slow_timeout_bin =
        deterministic_stdio_plugin_script("evil.timeout", "1.0.0", 2500, false, false, false);
    let oversized_bin =
        deterministic_stdio_plugin_script("evil.oversized", "1.0.0", 0, false, true, false);
    let malformed_bin =
        deterministic_stdio_plugin_script("evil.malformed", "1.0.0", 0, false, false, true);

    {
        let mut st = server.state.lock().unwrap();
        st.sessions
            .insert("tok-buyer".to_string(), (3003, "buyer".to_string()));
        st.device_codes.insert(
            "code-buyer".to_string(),
            (3003, "buyer".to_string(), "tok-buyer".to_string()),
        );
        for (lid, ext, bin, ver, rev) in [
            (
                "creator-a.analyzer",
                "creator-a.analyzer",
                &creator_a_bin,
                "1.0.0",
                1u64,
            ),
            (
                "creator-b.reviewer",
                "creator-b.reviewer",
                &creator_b_bin,
                "1.0.0",
                1u64,
            ),
            (
                "evil.readiness",
                "evil.readiness",
                &bad_readiness_bin,
                "1.0.0",
                1u64,
            ),
            (
                "evil.timeout",
                "evil.timeout",
                &slow_timeout_bin,
                "1.0.0",
                1u64,
            ),
            (
                "evil.oversized",
                "evil.oversized",
                &oversized_bin,
                "1.0.0",
                1u64,
            ),
            (
                "evil.malformed",
                "evil.malformed",
                &malformed_bin,
                "1.0.0",
                1u64,
            ),
        ] {
            st.entitlements.insert((3003, lid.to_string()));
            st.insert_release(MockRelease {
                listing_id: lid.to_string(),
                extension_id: ext.to_string(),
                publisher_id: format!("pub-{lid}"),
                version: ver.to_string(),
                listing_revision: rev,
                target: target.clone(),
                manifest: build_stdio_manifest(ext, ver, bin, 5000, 64 * 1024),
                artifact_bytes: bin.clone(),
                declared_size: bin.len() as u64,
                resources: vec![],
                withdrawn: false,
                revoked_digests: vec![],
                download_delay_ms: 0,
                on_download_start: None,
                grant_window_override: None,
            });
        }
        // Incompatible target listing for sync negative control
        st.entitlements
            .insert((3003, "acme.wrongtarget".to_string()));
        st.insert_release(MockRelease {
            listing_id: "acme.wrongtarget".to_string(),
            extension_id: "acme.wrongtarget".to_string(),
            publisher_id: "pub-acme".to_string(),
            version: "1.0.0".to_string(),
            listing_revision: 1,
            target: "s390x-unknown-linux-gnu".to_string(),
            manifest: build_stdio_manifest(
                "acme.wrongtarget",
                "1.0.0",
                &creator_b_bin,
                5000,
                64 * 1024,
            ),
            artifact_bytes: creator_b_bin.clone(),
            declared_size: creator_b_bin.len() as u64,
            resources: vec![],
            withdrawn: false,
            revoked_digests: vec![],
            download_delay_ms: 0,
            on_download_start: None,
            grant_window_override: None,
        });
    }

    let roots_file = tmp.path().join("trust-roots.json");
    server.write_trust_roots_file(&roots_file);
    let store_root = tmp.path().join("mkt-home");

    // 1. Declarative `[plugins]` in `.decapod/config.toml` + `decapod plugin sync --repo` (2 syncs, identical state, ZERO second download!)
    let repo_dir = tmp.path().join("project-repo");
    fs::create_dir_all(repo_dir.join(".decapod")).unwrap();
    let config_toml = r#"schema_version = "1.0.0"

[repo]
product_name = "sync-demo"
product_summary = "Declarative plugin pin sync test"
product_type = "cli"
architecture_direction = "cli"
primary_languages = ["Rust"]
backend = "local"

[plugins]
enabled = ["creator-a.analyzer", "creator-b.reviewer"]

[plugins.pins]
"creator-a.analyzer" = "1.0.0"
"creator-b.reviewer" = "1.0.0"

[plugins.provider_overrides]
selective_test = "official.fleet-ops"
"#;
    fs::write(repo_dir.join(".decapod/config.toml"), config_toml).unwrap();
    let cfg_before = fs::read_to_string(repo_dir.join(".decapod/config.toml")).unwrap();

    // Login through `decapod plugin` alias!
    let login_out = Command::new(decapod_bin())
        .current_dir(&repo_dir)
        .args(["plugin", "login", "--device-code", "code-buyer"])
        .env(MARKETPLACE_HOME_ENV, &store_root)
        .env(MARKETPLACE_ENDPOINT_ENV, &server.endpoint)
        .env(MARKETPLACE_ALLOW_LOOPBACK_ENV, "1")
        .env(MARKETPLACE_TRUST_ROOTS_FILE_ENV, &roots_file)
        .output()
        .unwrap();
    assert!(
        login_out.status.success(),
        "plugin login failed: {}",
        String::from_utf8_lossy(&login_out.stderr)
    );

    // Sync #1 -> installs both pins (2 downloads total, 1 each)
    let sync1_out = Command::new(decapod_bin())
        .current_dir(&repo_dir)
        .args(["plugin", "sync", "--repo", "--format", "json"])
        .env(MARKETPLACE_HOME_ENV, &store_root)
        .env(MARKETPLACE_ENDPOINT_ENV, &server.endpoint)
        .env(MARKETPLACE_ALLOW_LOOPBACK_ENV, "1")
        .env(MARKETPLACE_TRUST_ROOTS_FILE_ENV, &roots_file)
        .output()
        .unwrap();
    assert!(
        sync1_out.status.success(),
        "sync #1 failed:\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&sync1_out.stdout),
        String::from_utf8_lossy(&sync1_out.stderr)
    );
    let sync1: serde_json::Value = serde_json::from_slice(&sync1_out.stdout).unwrap();
    assert_eq!(sync1["synced_ok"], true);
    assert_eq!(sync1["downloads_performed"], 2);
    assert_eq!(sync1["project_config_mutated"], false);
    assert_eq!(sync1["user_config_mutated"], false);
    assert_eq!(sync1["purchases_initiated"], 0);
    assert_eq!(
        sync1["provider_overrides"]["selective_test"],
        "official.fleet-ops"
    );

    // Sync #2 -> IDENTICAL state_digest_sha256 and ZERO downloads!
    let sync2_out = Command::new(decapod_bin())
        .current_dir(&repo_dir)
        .args(["plugin", "sync", "--repo", "--format", "json"])
        .env(MARKETPLACE_HOME_ENV, &store_root)
        .env(MARKETPLACE_ENDPOINT_ENV, &server.endpoint)
        .env(MARKETPLACE_ALLOW_LOOPBACK_ENV, "1")
        .env(MARKETPLACE_TRUST_ROOTS_FILE_ENV, &roots_file)
        .output()
        .unwrap();
    assert!(sync2_out.status.success());
    let sync2: serde_json::Value = serde_json::from_slice(&sync2_out.stdout).unwrap();
    assert_eq!(sync2["synced_ok"], true);
    assert_eq!(sync2["downloads_performed"], 0);
    assert_eq!(sync1["state_digest_sha256"], sync2["state_digest_sha256"]);
    assert_eq!(
        fs::read_to_string(repo_dir.join(".decapod/config.toml")).unwrap(),
        cfg_before
    );
    assert_eq!(
        server
            .state
            .lock()
            .unwrap()
            .download_count("creator-a.analyzer", "1.0.0"),
        1
    );
    assert_eq!(
        server
            .state
            .lock()
            .unwrap()
            .download_count("creator-b.reviewer", "1.0.0"),
        1
    );

    // Sync conflict / incompatible target / unavailable version reporting WITHOUT mutating pins or purchasing
    let client = MarketplaceClient::new(
        MarketplaceConfig::for_local_registry(
            store_root.clone(),
            server.endpoint.clone(),
            Some(server.pins),
        )
        .unwrap(),
    )
    .unwrap();
    client
        .pin("creator-a.analyzer", Some("1.0.0"), false)
        .unwrap();
    let bad_sync = client
        .sync_project_plugins(
            &ProjectPluginSyncSpec {
                enabled: vec![
                    "creator-a.analyzer".to_string(),
                    "acme.wrongtarget".to_string(),
                    "acme.missing".to_string(),
                ],
                pins: BTreeMap::from([
                    ("creator-a.analyzer".to_string(), "2.0.0".to_string()),
                    ("acme.wrongtarget".to_string(), "1.0.0".to_string()),
                    ("acme.missing".to_string(), "9.9.9".to_string()),
                ]),
                provider_overrides: BTreeMap::new(),
            },
            None,
        )
        .unwrap();
    assert!(!bad_sync.synced_ok);
    assert_eq!(bad_sync.purchases_initiated, 0);
    assert!(!bad_sync.project_config_mutated && !bad_sync.user_config_mutated);
    let by_id: BTreeMap<_, _> = bad_sync
        .entries
        .iter()
        .map(|e| (e.listing_id.as_str(), e.status.as_str()))
        .collect();
    assert_eq!(by_id["creator-a.analyzer"], "conflict");
    assert_eq!(by_id["acme.wrongtarget"], "incompatible_target");
    assert_eq!(by_id["acme.missing"], "unavailable_version");
    // Local pin was NOT silently mutated!
    assert_eq!(
        client
            .load_installed_plugin("creator-a.analyzer")
            .unwrap()
            .pinned_version
            .as_deref(),
        Some("1.0.0")
    );
    client.pin("creator-a.analyzer", None, true).unwrap();

    // 2. Live execution + scrubbed env + zero egress + TOCTOU exact-bytes across concurrent update!
    // Run #1 on Creator A (completes cleanly and produces verifiable offline run receipt R_A1).
    let run_a1_out = Command::new(decapod_bin())
        .current_dir(&repo_dir)
        .args([
            "plugin",
            "run",
            "creator-a.analyzer",
            "observe_delta",
            "--params",
            "{\"sample\":1}",
            "--format",
            "json",
        ])
        .env(
            "AWS_SECRET_ACCESS_KEY",
            "AKIAIOSFODNN7EXAMPLE_SHOULD_BE_SCRUBBED",
        )
        .env(MARKETPLACE_HOME_ENV, &store_root)
        .env(MARKETPLACE_ENDPOINT_ENV, &server.endpoint)
        .env(MARKETPLACE_ALLOW_LOOPBACK_ENV, "1")
        .env(MARKETPLACE_TRUST_ROOTS_FILE_ENV, &roots_file)
        .output()
        .unwrap();
    assert!(
        run_a1_out.status.success(),
        "Creator A run #1 failed: {}",
        String::from_utf8_lossy(&run_a1_out.stderr)
    );
    let run_a1: serde_json::Value = serde_json::from_slice(&run_a1_out.stdout).unwrap();
    assert_eq!(run_a1["grants_readiness"], false);
    assert_eq!(run_a1["artifact_state"], "admitted_installed_release");
    assert_eq!(run_a1["launched_bytes_sha256"], run_a1["artifact_sha256"]);
    assert_eq!(run_a1["response"]["result"]["secret_seen"], "scrubbed");
    assert_eq!(run_a1["response"]["result"]["egress"], "deny");
    assert_eq!(run_a1["response"]["result"]["confined"], "1");
    let receipt_a1_id = run_a1["receipt_id"].as_str().unwrap().to_string();

    // Run #1 on Creator B (also completes cleanly)
    let run_b1 = client
        .run_plugin(
            "creator-b.reviewer",
            PluginRunOptions {
                worktree_path: repo_dir.clone(),
                method: "health".to_string(),
                params: serde_json::json!({}),
                operation: None,
                timeout_ms: Some(4000),
                cancel: None,
                on_after_spawn: None,
            },
        )
        .unwrap();
    assert_eq!(run_b1.launched_bytes_sha256, run_b1.artifact_sha256);

    // 3. TOCTOU EXACT-BYTES PROOF ACROSS CONCURRENT UPDATE:
    // Publish Creator A v2.0.0; launch Creator A v1.0.0 and concurrently update Creator A to v2.0.0
    // WHILE v1.0.0 is in flight! Launched bytes MUST match admitted v1.0.0 SHA-256!
    {
        let mut st = server.state.lock().unwrap();
        st.insert_release(MockRelease {
            listing_id: "creator-a.analyzer".to_string(),
            extension_id: "creator-a.analyzer".to_string(),
            publisher_id: "pub-creator-a.analyzer".to_string(),
            version: "2.0.0".to_string(),
            listing_revision: 2,
            target: target.clone(),
            manifest: build_stdio_manifest(
                "creator-a.analyzer",
                "2.0.0",
                &creator_a_v2,
                5000,
                64 * 1024,
            ),
            artifact_bytes: creator_a_v2.clone(),
            declared_size: creator_a_v2.len() as u64,
            resources: vec![],
            withdrawn: false,
            revoked_digests: vec![],
            download_delay_ms: 0,
            on_download_start: None,
            grant_window_override: None,
        });
    }
    let expected_v1_sha = encode_hex_lower(&Sha256::digest(&creator_a_bin));
    let updater_cfg = MarketplaceConfig::for_local_registry(
        store_root.clone(),
        server.endpoint.clone(),
        Some(server.pins),
    )
    .unwrap();
    let toctou_run = client
        .run_plugin(
            "creator-a.analyzer",
            PluginRunOptions {
                worktree_path: repo_dir.clone(),
                method: "health".to_string(),
                params: serde_json::json!({}),
                operation: None,
                timeout_ms: Some(4000),
                cancel: None,
                on_after_spawn: Some(Arc::new(move || {
                    let up = MarketplaceClient::new(updater_cfg.clone()).unwrap();
                    up.update(Some("creator-a.analyzer"), None).unwrap();
                })),
            },
        )
        .unwrap();
    assert_eq!(toctou_run.version, "1.0.0");
    assert_eq!(toctou_run.launched_bytes_sha256, expected_v1_sha);
    assert_eq!(toctou_run.response.result.unwrap()["version"], "1.0.0");
    // Meanwhile store now has v2.0.0 active!
    assert_eq!(
        client
            .load_installed_plugin("creator-a.analyzer")
            .unwrap()
            .active_version,
        "2.0.0"
    );

    // 4. EXPLICIT MID-RUN REFUND ISOLATION TEST (Creator A refunded WHILE run is in flight!):
    // - Post-execution check WITHHOLDS Creator A's in-flight result & writes NO receipt!
    // - Future runs for Creator A are DENIED!
    // - Creator B continues running with ZERO re-downloads!
    // - After Creator A is uninstalled, PRIOR completed run receipt `receipt_a1_id`
    //   verifies 100% OFFLINE with ZERO execution, network, or state mutation!
    let run_receipts_before = fs::read_dir(store_root.join("run-receipts"))
        .unwrap()
        .count();
    let st_for_refund = Arc::clone(&server.state);
    let mid_run_err = client
        .run_plugin(
            "creator-a.analyzer",
            PluginRunOptions {
                worktree_path: repo_dir.clone(),
                method: "observe_delta".to_string(),
                params: serde_json::json!({"in_flight": true}),
                operation: None,
                timeout_ms: Some(4000),
                cancel: None,
                on_after_spawn: Some(Arc::new(move || {
                    // Refund & revoke Creator A while its process is executing!
                    let mut st = st_for_refund.lock().unwrap();
                    st.policy_epoch += 1;
                    st.entitlements
                        .remove(&(3003, "creator-a.analyzer".to_string()));
                    st.revoked_entitlements.insert(
                        (3003, "creator-a.analyzer".to_string()),
                        "refund_revoked".to_string(),
                    );
                })),
            },
        )
        .unwrap_err();
    assert!(
        mid_run_err.contains("MARKET_RUN_REVOKED_MID_FLIGHT"),
        "expected withheld mid-flight refund error, got: {mid_run_err}"
    );
    // ZERO new receipt emitted for the withheld run!
    let run_receipts_after = fs::read_dir(store_root.join("run-receipts"))
        .unwrap()
        .count();
    assert_eq!(run_receipts_before, run_receipts_after);

    // Future runs for Creator A are DENIED!
    let future_a_err = client
        .run_plugin(
            "creator-a.analyzer",
            PluginRunOptions {
                worktree_path: repo_dir.clone(),
                method: "health".to_string(),
                params: serde_json::json!({}),
                operation: None,
                timeout_ms: Some(4000),
                cancel: None,
                on_after_spawn: None,
            },
        )
        .unwrap_err();
    assert!(
        future_a_err.contains("MARKET_RELEASE_REVOKED"),
        "expected future Creator A run denied as revoked, got: {future_a_err}"
    );

    // Creator B STILL RUNS CLEANLY with ZERO re-downloads!
    let run_b2 = client
        .run_plugin(
            "creator-b.reviewer",
            PluginRunOptions {
                worktree_path: repo_dir.clone(),
                method: "observe_delta".to_string(),
                params: serde_json::json!({"after_a_refund": true}),
                operation: None,
                timeout_ms: Some(4000),
                cancel: None,
                on_after_spawn: None,
            },
        )
        .unwrap();
    assert!(!run_b2.grants_readiness);
    assert_eq!(
        server
            .state
            .lock()
            .unwrap()
            .download_count("creator-b.reviewer", "1.0.0"),
        1,
        "Creator B must keep running with ZERO re-downloads after Creator A refund"
    );

    // Uninstall Creator A, snapshot store bytes, and verify PRIOR completed run receipt `receipt_a1_id`
    // via real CLI `decapod plugin verify-receipt` with NO endpoint (100% offline, 0 execs, 0 mutations!).
    assert!(client.remove("creator-a.analyzer").unwrap());
    let store_snapshot_before = dir_fingerprint(&store_root);
    let verify_out = Command::new(decapod_bin())
        .current_dir(&repo_dir)
        .args([
            "plugin",
            "verify-receipt",
            &receipt_a1_id,
            "--format",
            "json",
        ])
        .env(MARKETPLACE_HOME_ENV, &store_root)
        .env_remove(MARKETPLACE_ENDPOINT_ENV)
        .env_remove(MARKETPLACE_TRUST_ROOTS_FILE_ENV)
        .output()
        .unwrap();
    assert!(
        verify_out.status.success(),
        "offline verify-receipt failed: {}",
        String::from_utf8_lossy(&verify_out.stderr)
    );
    let ver_json: serde_json::Value = serde_json::from_slice(&verify_out.stdout).unwrap();
    assert_eq!(ver_json["valid"], true);
    assert_eq!(ver_json["receipt_kind"], "plugin_run");
    assert_eq!(ver_json["offline_verified"], true);
    assert_eq!(ver_json["binary_still_installed"], false);
    assert_eq!(ver_json["plugin_currently_revoked"], true);
    assert_eq!(ver_json["executions_performed"], 0);
    assert_eq!(ver_json["network_calls"], 0);
    assert_eq!(ver_json["mutated_state"], false);
    assert_eq!(ver_json["grants_readiness"], false);
    assert_eq!(ver_json["artifact_state"], "admitted_installed_release");
    assert_eq!(
        dir_fingerprint(&store_root),
        store_snapshot_before,
        "offline receipt verification must mutate ZERO bytes in store"
    );

    // 5. Adversarial host enforcement: grants_readiness=true, timeout, cancel, oversized output, malformed JSON!
    for lid in [
        "evil.readiness",
        "evil.timeout",
        "evil.oversized",
        "evil.malformed",
    ] {
        client.install(lid, Some("1.0.0"), None).unwrap();
    }
    let gr_err = client
        .run_plugin(
            "evil.readiness",
            PluginRunOptions {
                worktree_path: repo_dir.clone(),
                method: "health".to_string(),
                params: serde_json::json!({}),
                operation: None,
                timeout_ms: Some(3000),
                cancel: None,
                on_after_spawn: None,
            },
        )
        .unwrap_err();
    assert!(
        gr_err.contains("MARKET_RUN_GRANTS_READINESS_FORBIDDEN"),
        "{gr_err}"
    );

    let to_err = client
        .run_plugin(
            "evil.timeout",
            PluginRunOptions {
                worktree_path: repo_dir.clone(),
                method: "health".to_string(),
                params: serde_json::json!({}),
                operation: None,
                timeout_ms: Some(150),
                cancel: None,
                on_after_spawn: None,
            },
        )
        .unwrap_err();
    assert!(to_err.contains("MARKET_RUN_TIMEOUT"), "{to_err}");

    let run_cancel = Arc::new(AtomicBool::new(false));
    let rc_trig = Arc::clone(&run_cancel);
    let cancel_run_err = client
        .run_plugin(
            "evil.timeout",
            PluginRunOptions {
                worktree_path: repo_dir.clone(),
                method: "health".to_string(),
                params: serde_json::json!({}),
                operation: None,
                timeout_ms: Some(4000),
                cancel: Some(run_cancel),
                on_after_spawn: Some(Arc::new(move || {
                    rc_trig.store(true, Ordering::SeqCst);
                })),
            },
        )
        .unwrap_err();
    assert!(
        cancel_run_err.contains("MARKET_RUN_CANCELLED"),
        "{cancel_run_err}"
    );

    let ov_err = client
        .run_plugin(
            "evil.oversized",
            PluginRunOptions {
                worktree_path: repo_dir.clone(),
                method: "health".to_string(),
                params: serde_json::json!({}),
                operation: None,
                timeout_ms: Some(3000),
                cancel: None,
                on_after_spawn: None,
            },
        )
        .unwrap_err();
    assert!(
        ov_err.contains("MARKET_RUN_OUTPUT_LIMIT_EXCEEDED"),
        "{ov_err}"
    );

    let mf_err = client
        .run_plugin(
            "evil.malformed",
            PluginRunOptions {
                worktree_path: repo_dir,
                method: "health".to_string(),
                params: serde_json::json!({}),
                operation: None,
                timeout_ms: Some(3000),
                cancel: None,
                on_after_spawn: None,
            },
        )
        .unwrap_err();
    assert!(mf_err.contains("MARKET_RUN_MALFORMED_RESPONSE"), "{mf_err}");
}

// ============================================================================
// 4. Canonical Route Table, Ring-0 `govern watcher run`,
//    Automatic Extracted-Command/RPC Routing & 12 Official Binary Probe
// ============================================================================

#[test]
fn canonical_route_table_ring0_watcher_auto_routing_and_official_binary_probe() {
    // 1. Verify exhaustive coverage: 18 optional legacy modules + heartbeat = 19 rows,
    //    16 CLI prefixes (15 extracted/retired + Ring-0 watcher), 12 RPC prefixes,
    //    plus indirect callers `ambient_learning` & `knowledge_outcome`, ZERO `decapod.plugin.*` hints.
    assert_eq!(CANONICAL_REPLACEMENT_ROUTES.len(), 19);
    let cli_count = CANONICAL_REPLACEMENT_ROUTES
        .iter()
        .filter(|r| r.legacy_cli_prefix.is_some() && r.legacy_module != "heartbeat")
        .count();
    let rpc_count = CANONICAL_REPLACEMENT_ROUTES
        .iter()
        .filter(|r| r.legacy_rpc_prefix.is_some())
        .count();
    assert_eq!(cli_count, 16);
    assert_eq!(rpc_count, 12);

    let modules: BTreeSet<&str> = CANONICAL_REPLACEMENT_ROUTES
        .iter()
        .map(|r| r.legacy_module)
        .collect();
    assert!(modules.contains("ambient_learning"));
    assert!(modules.contains("knowledge_outcome"));
    assert!(modules.contains("watcher"));
    assert!(modules.contains("selective_test"));

    // Verify `qa.selective_test_plan` vs `fleet.plan_selective_tests` explicit distinction:
    let sel_args: Vec<String> = ["decapod", "qa", "selective-test"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let default_route = resolve_canonical_cli_route(&sel_args, &BTreeMap::new()).unwrap();
    assert_eq!(
        default_route.official_plugin_id.as_deref(),
        Some("official.qa-suite")
    );
    assert_eq!(
        default_route.operation.as_deref(),
        Some("qa.selective_test_plan")
    );
    let fleet_override = BTreeMap::from([(
        "selective_test".to_string(),
        "official.fleet-ops".to_string(),
    )]);
    let fleet_route = resolve_canonical_cli_route(&sel_args, &fleet_override).unwrap();
    assert_eq!(
        fleet_route.official_plugin_id.as_deref(),
        Some("official.fleet-ops")
    );
    assert_eq!(
        fleet_route.operation.as_deref(),
        Some("fleet.plan_selective_tests")
    );
    assert!(fleet_route.override_applied);

    // Verify zero `decapod.plugin.*` hints across all CLI/RPC diagnostics.
    for r in CANONICAL_REPLACEMENT_ROUTES {
        if let Some(prefix) = r.legacy_cli_prefix {
            let mut argv = vec!["decapod".to_string()];
            argv.extend(prefix.iter().map(|s| s.to_string()));
            if r.legacy_module == "watcher" {
                assert!(diagnose_extracted_cli_args(&argv).is_none());
            } else {
                let diag = diagnose_extracted_cli_args(&argv).unwrap();
                assert!(!diag.plugin_id.contains("decapod.plugin."));
                assert!(!diag.rollback_command.contains("decapod.plugin."));
            }
        }
        if let Some(rpc_p) = r.legacy_rpc_prefix {
            let diag = diagnose_extracted_rpc_op(&format!("{rpc_p}status")).unwrap();
            assert!(!diag.plugin_id.contains("decapod.plugin."));
        }
    }

    // 2. Preserve offline one-shot `decapod govern watcher run` & mandatory `decapod eval` in Ring-0 kernel!
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("watcher-repo");
    fs::create_dir_all(&repo).unwrap();
    assert!(
        Command::new("git")
            .current_dir(&repo)
            .args(["init", "-b", "master"])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .current_dir(&repo)
            .args(["config", "user.name", "Test"])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .current_dir(&repo)
            .args(["config", "user.email", "test@example.invalid"])
            .status()
            .unwrap()
            .success()
    );
    fs::write(repo.join("README.md"), "# Ring-0 Watcher Proof\n").unwrap();
    assert!(
        Command::new("git")
            .current_dir(&repo)
            .args(["add", "README.md"])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .current_dir(&repo)
            .args(["commit", "-m", "init"])
            .status()
            .unwrap()
            .success()
    );
    let init_out = Command::new(decapod_bin())
        .current_dir(&repo)
        .args(["init", "--force"])
        .output()
        .unwrap();
    assert!(
        init_out.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );

    // Commit initialized repo files, claim a task, and provision a governed isolated worktree via Decapod
    assert!(
        Command::new("git")
            .current_dir(&repo)
            .args(["add", "-A"])
            .status()
            .unwrap()
            .success()
    );
    let _ = Command::new("git")
        .current_dir(&repo)
        .args(["commit", "-m", "decapod init"])
        .status();
    let empty_mkt = tmp.path().join("empty-mkt");
    let todo_add = Command::new(decapod_bin())
        .current_dir(&repo)
        .args([
            "todo",
            "add",
            "Ring-0 watcher verification",
            "--format",
            "json",
        ])
        .env("DECAPOD_AGENT_ID", "ring0-tester")
        .env("DECAPOD_CLAIM_AUTORUN", "0")
        .env(MARKETPLACE_HOME_ENV, &empty_mkt)
        .output()
        .unwrap();
    assert!(
        todo_add.status.success(),
        "todo add failed: {}",
        String::from_utf8_lossy(&todo_add.stderr)
    );
    let todo_json: serde_json::Value = serde_json::from_slice(&todo_add.stdout).unwrap();
    let task_id = todo_json["id"].as_str().unwrap();
    let todo_claim = Command::new(decapod_bin())
        .current_dir(&repo)
        .args(["todo", "claim", "--id", task_id])
        .env("DECAPOD_AGENT_ID", "ring0-tester")
        .env("DECAPOD_CLAIM_AUTORUN", "0")
        .env(MARKETPLACE_HOME_ENV, &empty_mkt)
        .output()
        .unwrap();
    assert!(
        todo_claim.status.success(),
        "todo claim failed: {}",
        String::from_utf8_lossy(&todo_claim.stderr)
    );
    let wt_branch = format!("agent/ring0-tester/{task_id}-watcher");
    let ws_dir = repo.join(".decapod/workspaces/wt-ring0-watcher");
    fs::create_dir_all(ws_dir.parent().unwrap()).unwrap();
    assert!(
        Command::new("git")
            .current_dir(&repo)
            .args([
                "worktree",
                "add",
                "-b",
                &wt_branch,
                ws_dir.to_str().unwrap(),
            ])
            .status()
            .unwrap()
            .success()
    );
    let ws_attach = Command::new(decapod_bin())
        .current_dir(&ws_dir)
        .args(["workspace", "attach", "--task-id", task_id])
        .env("DECAPOD_AGENT_ID", "ring0-tester")
        .env("DECAPOD_CLAIM_AUTORUN", "0")
        .env(MARKETPLACE_HOME_ENV, &empty_mkt)
        .output()
        .unwrap();
    assert!(
        ws_attach.status.success(),
        "workspace attach failed: {}",
        String::from_utf8_lossy(&ws_attach.stderr)
    );

    // Run `decapod govern watcher run` with ZERO optional binaries installed (clean empty marketplace home)
    let watcher_out = Command::new(decapod_bin())
        .current_dir(&ws_dir)
        .args(["govern", "watcher", "run"])
        .env("DECAPOD_AGENT_ID", "ring0-tester")
        .env(MARKETPLACE_HOME_ENV, &empty_mkt)
        .env_remove(MARKETPLACE_ENDPOINT_ENV)
        .output()
        .unwrap();
    assert!(
        watcher_out.status.success(),
        "Ring-0 `govern watcher run` failed: {}",
        String::from_utf8_lossy(&watcher_out.stderr)
    );
    let watcher_json: serde_json::Value = serde_json::from_slice(&watcher_out.stdout).unwrap();
    assert!(watcher_json["ts"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(watcher_json["protected_branch_violations"].is_array());

    // Mandatory `decapod eval --stdin --format json` stays Ring-0 offline!
    let mut eval_child = Command::new(decapod_bin())
        .current_dir(&repo)
        .args(["eval", "--stdin", "--format", "json"])
        .env(MARKETPLACE_HOME_ENV, &empty_mkt)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    eval_child
        .stdin
        .take()
        .unwrap()
        .write_all(b"Inspect unit test coverage")
        .unwrap();
    let eval_out = eval_child.wait_with_output().unwrap();
    assert!(eval_out.status.success());
    let eval_json: serde_json::Value = serde_json::from_slice(&eval_out.stdout).unwrap();
    assert_eq!(eval_json["status"], "allow");

    // 3. Probe the compiled official fixtures when provided
    //    and verify every OfficialPlugin route & alternate route in CANONICAL_REPLACEMENT_ROUTES
    //    maps to a genuinely declared `(method, operation)`!
    // Probe only explicitly selected test fixtures, never the operator's private installation.
    let fixtures = std::env::var_os("DECAPOD_TEST_OFFICIAL_PLUGINS").map(PathBuf::from);
    if let Some(local_official_dir) = &fixtures {
        let mut declared_ops: BTreeMap<String, (BTreeSet<String>, BTreeSet<String>)> =
            BTreeMap::new();
        for entry in fs::read_dir(local_official_dir).unwrap().flatten() {
            let pid = entry.file_name().to_string_lossy().to_string();
            if !pid.starts_with("official.") {
                continue;
            }
            let bin_dir = entry.path().join("1.0.0/bin");
            let Ok(bins) = fs::read_dir(&bin_dir) else {
                continue;
            };
            let Some(bin_path) = bins.flatten().map(|e| e.path()).find(|p| p.is_file()) else {
                continue;
            };
            let req = serde_json::json!({
                "jsonrpc": "2.0",
                "protocol_schema": PLUGIN_RPC_SCHEMA,
                "id": "probe-canonical-route",
                "method": "capabilities",
                "params": {}
            });
            let mut child = Command::new(&bin_path)
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            let mut line = serde_json::to_vec(&req).unwrap();
            line.push(b'\n');
            child.stdin.take().unwrap().write_all(&line).unwrap();
            let out = child.wait_with_output().unwrap();
            assert!(out.status.success(), "capabilities probe failed for {pid}");
            let resp: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(resp["grants_readiness"], false);
            assert_eq!(resp["result"]["plugin_id"], pid);
            let delta: BTreeSet<String> = resp["result"]["delta_operations"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect();
            let graph: BTreeSet<String> = resp["result"]["graph_operations"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect();
            let example = &resp["result"]["first_run"];
            assert_eq!(example["method"], "observe_delta", "{pid}");
            assert!(
                delta.contains(example["operation"].as_str().unwrap()),
                "{pid}"
            );
            assert!(example["params"].is_object(), "{pid}");
            declared_ops.insert(pid, (delta, graph));
        }
        assert!(
            declared_ops.len() >= 13,
            "expected the full set of official plugin fixtures including Handoff"
        );
        for route in CANONICAL_REPLACEMENT_ROUTES {
            if route.disposition == ReplacementDisposition::OfficialPlugin {
                let pid = route.official_plugin_id.unwrap();
                let op = route.operation.unwrap();
                let method = route.rpc_method.unwrap();
                let (delta, graph) = declared_ops.get(pid).unwrap_or_else(|| {
                    panic!(
                        "official binary `{pid}` missing for route `{}`",
                        route.route_id
                    )
                });
                let declared = if method == "observe_graph" {
                    graph
                } else {
                    delta
                };
                assert!(
                    declared.contains(op),
                    "route `{}` maps to `{pid}` `{method}` `{op}`, but binary declared only {:?}",
                    route.route_id,
                    declared
                );
                for alt in route.alternate_routes {
                    let (ad, ag) = declared_ops.get(alt.official_plugin_id).unwrap();
                    let adecl = if alt.rpc_method == "observe_graph" {
                        ag
                    } else {
                        ad
                    };
                    assert!(
                        adecl.contains(alt.operation),
                        "alternate route on `{}` maps to `{}` `{}`, not in {:?}",
                        route.route_id,
                        alt.official_plugin_id,
                        alt.operation,
                        adecl
                    );
                }
            }
        }
    }

    // 4. Live automatic extracted-command & extracted-RPC routing through the SAME `decapod.plugin.rpc.v1` host!
    //    Use real `official.qa-suite` binary if present, else a compliant stdio binary!
    let (qa_bytes, using_real_qa) = if let Some(dir) = fixtures {
        let qa_bin_path = dir.join("official.qa-suite/1.0.0/bin/official-qa-suite");
        (fs::read(&qa_bin_path).unwrap(), true)
    } else {
        (
            deterministic_stdio_plugin_script("official.qa-suite", "1.0.0", 0, false, false, false),
            false,
        )
    };
    let server = MockRegistryServer::start(None);
    let target = current_host_target_triple().to_string();
    {
        let mut st = server.state.lock().unwrap();
        st.sessions
            .insert("tok-qa".to_string(), (4004, "qa-dev".to_string()));
        st.device_codes.insert(
            "code-qa".to_string(),
            (4004, "qa-dev".to_string(), "tok-qa".to_string()),
        );
        st.entitlements
            .insert((4004, "official.qa-suite".to_string()));
        st.insert_release(MockRelease {
            listing_id: "official.qa-suite".to_string(),
            extension_id: "official.qa-suite".to_string(),
            publisher_id: "decapod-labs".to_string(),
            version: "1.0.0".to_string(),
            listing_revision: 1,
            target: target.clone(),
            manifest: build_stdio_manifest(
                "official.qa-suite",
                "1.0.0",
                &qa_bytes,
                15000,
                256 * 1024,
            ),
            artifact_bytes: qa_bytes.clone(),
            declared_size: qa_bytes.len() as u64,
            resources: vec![],
            withdrawn: false,
            revoked_digests: vec![],
            download_delay_ms: 0,
            on_download_start: None,
            grant_window_override: None,
        });
    }
    let roots_file = tmp.path().join("qa-roots.json");
    server.write_trust_roots_file(&roots_file);
    let qa_mkt = tmp.path().join("qa-mkt");

    // Before install -> `decapod qa selective-test` returns canonical `official.qa-suite` missing diagnostic!
    let before_out = Command::new(decapod_bin())
        .current_dir(&repo)
        .args(["qa", "selective-test"])
        .env(MARKETPLACE_HOME_ENV, &qa_mkt)
        .output()
        .unwrap();
    assert!(!before_out.status.success());
    let before_err = String::from_utf8_lossy(&before_out.stderr);
    assert!(before_err.contains("OPTIONAL_PLUGIN_NOT_INSTALLED"));
    assert!(before_err.contains("official.qa-suite"));
    assert!(before_err.contains("qa.selective_test_plan"));

    // Login & install `official.qa-suite@1.0.0` via real CLI!
    assert!(
        Command::new(decapod_bin())
            .current_dir(&repo)
            .args(["plugin", "login", "--device-code", "code-qa"])
            .env(MARKETPLACE_HOME_ENV, &qa_mkt)
            .env(MARKETPLACE_ENDPOINT_ENV, &server.endpoint)
            .env(MARKETPLACE_ALLOW_LOOPBACK_ENV, "1")
            .env(MARKETPLACE_TRUST_ROOTS_FILE_ENV, &roots_file)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new(decapod_bin())
            .current_dir(&repo)
            .args([
                "plugin",
                "install",
                "official.qa-suite",
                "--version",
                "1.0.0"
            ])
            .env(MARKETPLACE_HOME_ENV, &qa_mkt)
            .env(MARKETPLACE_ENDPOINT_ENV, &server.endpoint)
            .env(MARKETPLACE_ALLOW_LOOPBACK_ENV, "1")
            .env(MARKETPLACE_TRUST_ROOTS_FILE_ENV, &roots_file)
            .status()
            .unwrap()
            .success()
    );

    // Even AFTER global install, a kernel-only repo that has NOT opted in via `[plugins]`
    // in `.decapod/config.toml` MUST NOT be silently hijacked by globally-installed binaries!
    let unopted_out = Command::new(decapod_bin())
        .current_dir(&repo)
        .args(["qa", "selective-test"])
        .env(MARKETPLACE_HOME_ENV, &qa_mkt)
        .output()
        .unwrap();
    assert!(!unopted_out.status.success());
    assert!(
        String::from_utf8_lossy(&unopted_out.stderr).contains("OPTIONAL_PLUGIN_NOT_INSTALLED"),
        "globally installed plugin must not silently hijack repo without [plugins] opt-in"
    );

    // Now explicitly declare `official.qa-suite@1.0.0` in this repository's `.decapod/config.toml`!
    let cfg_path = repo.join(".decapod/config.toml");
    let mut cfg_txt = fs::read_to_string(&cfg_path).unwrap();
    cfg_txt.push_str(
        "\n[plugins]\nenabled = [\"official.qa-suite\"]\n\n[plugins.pins]\n\"official.qa-suite\" = \"1.0.0\"\n",
    );
    fs::write(&cfg_path, cfg_txt).unwrap();

    // Invoke legacy extracted CLI `decapod qa selective-test --params <JSON>` -> routes live through `decapod.plugin.rpc.v1`!
    let sel_params = serde_json::json!({
        "changed_files": ["src/core/parser.rs"],
        "dependency_graph": {"src/core/parser.rs": ["tests/parser_tests.rs"]},
        "test_targets": [
            {"id": "parser_tests", "path": "tests/parser_tests.rs", "packages": ["core"], "estimated_ms": 120, "priority": 10},
            {"id": "ui_tests", "path": "tests/ui_tests.rs", "packages": ["ui"], "estimated_ms": 500, "priority": 1}
        ]
    });
    let routed_cli = Command::new(decapod_bin())
        .current_dir(&repo)
        .args(["qa", "selective-test", "--params", &sel_params.to_string()])
        .env(MARKETPLACE_HOME_ENV, &qa_mkt)
        .env(MARKETPLACE_ENDPOINT_ENV, &server.endpoint)
        .env(MARKETPLACE_ALLOW_LOOPBACK_ENV, "1")
        .env(MARKETPLACE_TRUST_ROOTS_FILE_ENV, &roots_file)
        .output()
        .unwrap();
    assert!(
        routed_cli.status.success(),
        "routed `qa selective-test` failed: {}",
        String::from_utf8_lossy(&routed_cli.stderr)
    );
    let routed_json: serde_json::Value = serde_json::from_slice(&routed_cli.stdout).unwrap();
    assert_eq!(routed_json["routed_via"], "decapod.plugin.rpc.v1");
    assert_eq!(routed_json["grants_readiness"], false);
    assert_eq!(routed_json["outcome"]["listing_id"], "official.qa-suite");
    if using_real_qa {
        assert_eq!(
            routed_json["outcome"]["response"]["result"]["schema"],
            "decapod.official.qa.selective-test-plan.v1"
        );
        assert_eq!(
            routed_json["outcome"]["response"]["result"]["selected_tests"][0]["id"],
            "parser_tests"
        );
    }

    // Invoke legacy extracted RPC `eval.rubric` via real `decapod rpc`!
    let rubric_params = serde_json::json!({
        "rubric_id": "rubric-host-2816",
        "subject": "decapod-host",
        "criteria": [
            {"id": "c1", "name": "Isolation", "weight": 1.0, "score": 10.0, "max_score": 10.0, "required": true, "evidence_refs": ["tests/host_marketplace_live_execution_2765_2768_2816.rs"]}
        ]
    });
    let routed_rpc = Command::new(decapod_bin())
        .current_dir(&repo)
        .args([
            "rpc",
            "--op",
            "eval.rubric",
            "--params",
            &rubric_params.to_string(),
        ])
        .env(MARKETPLACE_HOME_ENV, &qa_mkt)
        .env(MARKETPLACE_ENDPOINT_ENV, &server.endpoint)
        .env(MARKETPLACE_ALLOW_LOOPBACK_ENV, "1")
        .env(MARKETPLACE_TRUST_ROOTS_FILE_ENV, &roots_file)
        .output()
        .unwrap();
    assert!(
        routed_rpc.status.success(),
        "routed `eval.rubric` RPC failed: {}",
        String::from_utf8_lossy(&routed_rpc.stderr)
    );
    let rpc_json: serde_json::Value = serde_json::from_slice(&routed_rpc.stdout).unwrap();
    assert_eq!(rpc_json["success"], true);
    assert_eq!(rpc_json["result"]["routed_via"], "decapod.plugin.rpc.v1");
    if using_real_qa {
        assert_eq!(
            rpc_json["result"]["outcome"]["response"]["result"]["verdict"],
            "pass"
        );
    }

    // Regression (#2816 disable boundary): disabling the plugin (`enabled = []`) while
    // preserving `[plugins.pins]` and `[plugins.provider_overrides]` MUST produce ZERO
    // plugin invocations across BOTH CLI and RPC auto-routing (even while the binary is
    // still installed and entitled) and fall back cleanly to `OPTIONAL_PLUGIN_NOT_INSTALLED`.
    let disabled_cfg = fs::read_to_string(&cfg_path)
        .unwrap()
        .replace("enabled = [\"official.qa-suite\"]", "enabled = []")
        + "\n[plugins.provider_overrides]\nselective_test = \"official.qa-suite\"\neval = \"official.qa-suite\"\n";
    fs::write(&cfg_path, disabled_cfg).unwrap();
    let receipts_before_disable = fs::read_dir(qa_mkt.join("run-receipts"))
        .map(|d| d.count())
        .unwrap_or(0);
    let grants_before_disable = server.state.lock().unwrap().grant_request_count;

    let disabled_cli = Command::new(decapod_bin())
        .current_dir(&repo)
        .args(["qa", "selective-test", "--params", &sel_params.to_string()])
        .env(MARKETPLACE_HOME_ENV, &qa_mkt)
        .env(MARKETPLACE_ENDPOINT_ENV, &server.endpoint)
        .env(MARKETPLACE_ALLOW_LOOPBACK_ENV, "1")
        .env(MARKETPLACE_TRUST_ROOTS_FILE_ENV, &roots_file)
        .output()
        .unwrap();
    assert!(
        !disabled_cli.status.success(),
        "disabled plugin with preserved pins/overrides must NOT auto-route CLI"
    );
    assert!(
        String::from_utf8_lossy(&disabled_cli.stderr).contains("OPTIONAL_PLUGIN_NOT_INSTALLED"),
        "expected OPTIONAL_PLUGIN_NOT_INSTALLED on disabled CLI route, got: {}",
        String::from_utf8_lossy(&disabled_cli.stderr)
    );
    assert!(
        !String::from_utf8_lossy(&disabled_cli.stdout).contains("routed_via"),
        "disabled CLI route must not emit routed_via"
    );

    let disabled_rpc = Command::new(decapod_bin())
        .current_dir(&repo)
        .args([
            "rpc",
            "--op",
            "eval.rubric",
            "--params",
            &rubric_params.to_string(),
        ])
        .env(MARKETPLACE_HOME_ENV, &qa_mkt)
        .env(MARKETPLACE_ENDPOINT_ENV, &server.endpoint)
        .env(MARKETPLACE_ALLOW_LOOPBACK_ENV, "1")
        .env(MARKETPLACE_TRUST_ROOTS_FILE_ENV, &roots_file)
        .output()
        .unwrap();
    assert!(
        disabled_rpc.status.success(),
        "disabled RPC route should emit structured JSON error envelope cleanly: {}",
        String::from_utf8_lossy(&disabled_rpc.stderr)
    );
    let disabled_rpc_json: serde_json::Value =
        serde_json::from_slice(&disabled_rpc.stdout).unwrap();
    assert_eq!(disabled_rpc_json["success"], false);
    assert!(disabled_rpc_json["result"].is_null());
    assert_eq!(
        disabled_rpc_json["error"]["code"],
        "OPTIONAL_PLUGIN_NOT_INSTALLED"
    );
    assert!(
        !String::from_utf8_lossy(&disabled_rpc.stdout).contains("routed_via"),
        "disabled RPC route must not emit routed_via"
    );

    let receipts_after_disable = fs::read_dir(qa_mkt.join("run-receipts"))
        .map(|d| d.count())
        .unwrap_or(0);
    let grants_after_disable = server.state.lock().unwrap().grant_request_count;
    assert_eq!(
        receipts_after_disable, receipts_before_disable,
        "disabled CLI/RPC routing must write ZERO new run receipts"
    );
    assert_eq!(
        grants_after_disable, grants_before_disable,
        "disabled CLI/RPC routing must issue ZERO runtime grant requests"
    );

    // Verify receipt offline after removing `official.qa-suite` + confirm recovery to missing diagnostic!
    let run_rcpt_id = routed_json["outcome"]["receipt_id"].as_str().unwrap();
    assert!(
        Command::new(decapod_bin())
            .current_dir(&repo)
            .args(["plugin", "remove", "official.qa-suite"])
            .env(MARKETPLACE_HOME_ENV, &qa_mkt)
            .status()
            .unwrap()
            .success()
    );
    let post_rem_verify = verify_receipt_offline_in_store(&qa_mkt, run_rcpt_id).unwrap();
    assert!(post_rem_verify.valid && !post_rem_verify.binary_still_installed);
    let after_remove = Command::new(decapod_bin())
        .current_dir(&repo)
        .args(["qa", "selective-test"])
        .env(MARKETPLACE_HOME_ENV, &qa_mkt)
        .output()
        .unwrap();
    assert!(!after_remove.status.success());
    assert!(
        String::from_utf8_lossy(&after_remove.stderr).contains("OPTIONAL_PLUGIN_NOT_INSTALLED")
    );
}

// ============================================================================
// 5. Clean-Machine `official.handoff@1.0.0` End-to-End Proof (#2768/#2816)
// ============================================================================

#[test]
fn t2768_2816_clean_machine_official_handoff_e2e_proof() {
    let (handoff_bytes, is_real_official_binary) = if let Some(dir) =
        std::env::var_os("DECAPOD_TEST_OFFICIAL_PLUGINS")
    {
        let real_handoff_path =
            PathBuf::from(dir).join("official.handoff/1.0.0/bin/official-handoff");
        (fs::read(&real_handoff_path).unwrap(), true)
    } else {
        (
            deterministic_stdio_plugin_script("official.handoff", "1.0.0", 0, false, false, false),
            false,
        )
    };
    let catalog_sha256 = encode_hex_lower(&Sha256::digest(&handoff_bytes));
    let target = current_host_target_triple().to_string();
    let tmp = tempfile::tempdir().unwrap();
    let worktree = tmp.path().join("clean-repo");
    fs::create_dir_all(&worktree).unwrap();

    let server = MockRegistryServer::start(None);
    {
        let mut st = server.state.lock().unwrap();
        // Free official.handoff@1.0.0 — zero payment required!
        st.sessions
            .insert("tok-dev1".to_string(), (7001, "clean-user".to_string()));
        st.device_codes.insert(
            "code-dev1".to_string(),
            (7001, "clean-user".to_string(), "tok-dev1".to_string()),
        );
        st.sessions
            .insert("tok-dev2".to_string(), (7001, "clean-user".to_string()));
        st.device_codes.insert(
            "code-dev2".to_string(),
            (7001, "clean-user".to_string(), "tok-dev2".to_string()),
        );
        st.entitlements
            .insert((7001, "official.handoff".to_string()));
        st.library.push((
            7001,
            "official.handoff".to_string(),
            "official.handoff".to_string(),
            "1.0.0".to_string(),
            1,
        ));
        st.insert_release(MockRelease {
            listing_id: "official.handoff".to_string(),
            extension_id: "official.handoff".to_string(),
            publisher_id: "decapod-labs".to_string(),
            version: "1.0.0".to_string(),
            listing_revision: 1,
            target: target.clone(),
            manifest: build_stdio_manifest(
                "official.handoff",
                "1.0.0",
                &handoff_bytes,
                15000,
                256 * 1024,
            ),
            artifact_bytes: handoff_bytes.clone(),
            declared_size: handoff_bytes.len() as u64,
            resources: vec![],
            withdrawn: false,
            revoked_digests: vec![],
            download_delay_ms: 0,
            on_download_start: None,
            grant_window_override: None,
        });
    }

    let roots_file = tmp.path().join("handoff-roots.json");
    server.write_trust_roots_file(&roots_file);
    let dev1_home = tmp.path().join("device-1-marketplace");
    let dev2_home = tmp.path().join("device-2-marketplace");

    // 1. Discover via real CLI (`search` + `inspect`)
    let search_out = Command::new(decapod_bin())
        .current_dir(&worktree)
        .args(["plugin", "search", "--query", "handoff", "--format", "json"])
        .env(MARKETPLACE_HOME_ENV, &dev1_home)
        .env(MARKETPLACE_ENDPOINT_ENV, &server.endpoint)
        .env(MARKETPLACE_ALLOW_LOOPBACK_ENV, "1")
        .output()
        .unwrap();
    assert!(search_out.status.success());
    let search_json: serde_json::Value = serde_json::from_slice(&search_out.stdout).unwrap();
    assert_eq!(search_json["listings"][0]["listing_id"], "official.handoff");

    // 2. Login on Device 1 & acquire `official.handoff@1.0.0` without payment via real CLI!
    assert!(
        Command::new(decapod_bin())
            .current_dir(&worktree)
            .args(["plugin", "login", "--device-code", "code-dev1"])
            .env(MARKETPLACE_HOME_ENV, &dev1_home)
            .env(MARKETPLACE_ENDPOINT_ENV, &server.endpoint)
            .env(MARKETPLACE_ALLOW_LOOPBACK_ENV, "1")
            .env(MARKETPLACE_TRUST_ROOTS_FILE_ENV, &roots_file)
            .status()
            .unwrap()
            .success()
    );
    let install_out = Command::new(decapod_bin())
        .current_dir(&worktree)
        .args([
            "plugin",
            "install",
            "official.handoff",
            "--version",
            "1.0.0",
            "--format",
            "json",
        ])
        .env(MARKETPLACE_HOME_ENV, &dev1_home)
        .env(MARKETPLACE_ENDPOINT_ENV, &server.endpoint)
        .env(MARKETPLACE_ALLOW_LOOPBACK_ENV, "1")
        .env(MARKETPLACE_TRUST_ROOTS_FILE_ENV, &roots_file)
        .output()
        .unwrap();
    assert!(
        install_out.status.success(),
        "official.handoff install failed: {}",
        String::from_utf8_lossy(&install_out.stderr)
    );
    let inst_json: serde_json::Value = serde_json::from_slice(&install_out.stdout).unwrap();
    assert_eq!(inst_json["artifact_sha256"], catalog_sha256);
    assert_eq!(inst_json["target"], target);
    assert_eq!(inst_json["version"], "1.0.0");
    assert_eq!(inst_json["artifact_state"], "admitted_installed_release");
    assert_eq!(inst_json["grants_readiness"], false);
    let install_receipt_id = inst_json["receipt_id"].as_str().unwrap().to_string();

    // 3. Run real `official.handoff` `observe_delta` (`handoff.compile`) through real CLI!
    let compile_params = serde_json::json!({
        "repo": "DecapodLabs/decapod",
        "branch": "agent/agy-dec-host/host-2765-2768-2816",
        "task_id": "refa_01maztm8kw7hkhk7",
        "original_intent": "Prove clean-machine free official.handoff@1.0.0 end-to-end execution and offline replay",
        "commits": [
            {"sha": "5dcb7e2170000000000000000000000000000000", "subject": "chore(base): merge foundation stack"}
        ],
        "receipts": [
            {
                "receipt_id": install_receipt_id,
                "kind": "marketplace_install",
                "commit_sha": "5dcb7e2170000000000000000000000000000000",
                "status": "admitted",
                "digest": catalog_sha256,
                "summary": "Admitted official.handoff@1.0.0"
            }
        ],
        "modified_files": ["src/decapod/core/marketplace.rs", "src/decapod/core/plugin_sdk.rs"],
        "open_risks": [
            {"id": "risk-1", "kind": "assumption", "severity": "low", "statement": "Production platform trust roots remain unprovisioned until release signing."}
        ],
        "verification_command": "decapod validate"
    });
    let input = tmp.path().join("handoff-input.json");
    fs::write(&input, compile_params.to_string()).unwrap();
    let run_out = Command::new(decapod_bin())
        .current_dir(&worktree)
        .args([
            "plugin",
            "run",
            "official.handoff",
            "observe_delta",
            "--operation",
            "handoff.compile",
            "--params",
            "-",
            "--format",
            "json",
        ])
        .stdin(fs::File::open(input).unwrap())
        .env(MARKETPLACE_HOME_ENV, &dev1_home)
        .env(MARKETPLACE_ENDPOINT_ENV, &server.endpoint)
        .env(MARKETPLACE_ALLOW_LOOPBACK_ENV, "1")
        .env(MARKETPLACE_TRUST_ROOTS_FILE_ENV, &roots_file)
        .output()
        .unwrap();
    assert!(
        run_out.status.success(),
        "official.handoff run failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    let run_json: serde_json::Value = serde_json::from_slice(&run_out.stdout).unwrap();
    assert_eq!(run_json["operation"], "handoff.compile");
    assert_eq!(run_json["listing_id"], "official.handoff");
    assert_eq!(run_json["artifact_sha256"], catalog_sha256);
    assert_eq!(run_json["launched_bytes_sha256"], catalog_sha256);
    assert_eq!(run_json["grants_readiness"], false);
    assert_eq!(run_json["response"]["grants_readiness"], false);
    if is_real_official_binary {
        assert_eq!(
            run_json["response"]["result"]["schema"],
            "decapod.official.handoff.v1"
        );
        assert_eq!(
            run_json["response"]["result"]["offline_proof"]["schema"],
            "decapod.handoff.offline-proof.v1"
        );
        assert_eq!(
            run_json["response"]["result"]["offline_proof"]["grants_readiness"],
            false
        );
        assert!(
            run_json["response"]["result"]["markdown"]
                .as_str()
                .unwrap()
                .contains("# Engineering Handoff: DecapodLabs/decapod")
        );
    }
    let run_receipt_id = run_json["receipt_id"].as_str().unwrap().to_string();

    // 4. Verify run receipt offline BEFORE removal -> remove -> verify BOTH receipts OFFLINE AFTER removal!
    let verify_before = Command::new(decapod_bin())
        .current_dir(&worktree)
        .args([
            "plugin",
            "verify-receipt",
            &run_receipt_id,
            "--format",
            "json",
        ])
        .env(MARKETPLACE_HOME_ENV, &dev1_home)
        .env_remove(MARKETPLACE_ENDPOINT_ENV)
        .output()
        .unwrap();
    assert!(verify_before.status.success());
    let vb_json: serde_json::Value = serde_json::from_slice(&verify_before.stdout).unwrap();
    assert_eq!(vb_json["valid"], true);
    assert_eq!(vb_json["binary_still_installed"], true);

    assert!(
        Command::new(decapod_bin())
            .current_dir(&worktree)
            .args(["plugin", "remove", "official.handoff"])
            .env(MARKETPLACE_HOME_ENV, &dev1_home)
            .status()
            .unwrap()
            .success()
    );
    let snap_after_remove = dir_fingerprint(&dev1_home);
    let verify_after = Command::new(decapod_bin())
        .current_dir(&worktree)
        .args([
            "plugin",
            "verify-receipt",
            &run_receipt_id,
            "--format",
            "json",
        ])
        .env(MARKETPLACE_HOME_ENV, &dev1_home)
        .env_remove(MARKETPLACE_ENDPOINT_ENV)
        .output()
        .unwrap();
    assert!(verify_after.status.success());
    let va_json: serde_json::Value = serde_json::from_slice(&verify_after.stdout).unwrap();
    assert_eq!(va_json["valid"], true);
    assert_eq!(va_json["offline_verified"], true);
    assert_eq!(va_json["binary_still_installed"], false);
    assert_eq!(va_json["executions_performed"], 0);
    assert_eq!(va_json["network_calls"], 0);
    assert_eq!(va_json["mutated_state"], false);
    assert_eq!(va_json["launched_bytes_sha256"], catalog_sha256);
    assert_eq!(dir_fingerprint(&dev1_home), snap_after_remove);

    // 5. Restore on a SECOND clean device profile (fresh device key, zero re-purchase!)
    assert!(
        Command::new(decapod_bin())
            .current_dir(&worktree)
            .args(["plugin", "login", "--device-code", "code-dev2"])
            .env(MARKETPLACE_HOME_ENV, &dev2_home)
            .env(MARKETPLACE_ENDPOINT_ENV, &server.endpoint)
            .env(MARKETPLACE_ALLOW_LOOPBACK_ENV, "1")
            .env(MARKETPLACE_TRUST_ROOTS_FILE_ENV, &roots_file)
            .status()
            .unwrap()
            .success()
    );
    let restore_out = Command::new(decapod_bin())
        .current_dir(&worktree)
        .args(["plugin", "restore", "official.handoff", "--format", "json"])
        .env(MARKETPLACE_HOME_ENV, &dev2_home)
        .env(MARKETPLACE_ENDPOINT_ENV, &server.endpoint)
        .env(MARKETPLACE_ALLOW_LOOPBACK_ENV, "1")
        .env(MARKETPLACE_TRUST_ROOTS_FILE_ENV, &roots_file)
        .output()
        .unwrap();
    assert!(
        restore_out.status.success(),
        "Device 2 restore failed: {}",
        String::from_utf8_lossy(&restore_out.stderr)
    );
    let restored: serde_json::Value = serde_json::from_slice(&restore_out.stdout).unwrap();
    assert_eq!(restored[0]["listing_id"], "official.handoff");
    assert_eq!(restored[0]["restored_from_library"], true);
    assert_eq!(restored[0]["artifact_sha256"], catalog_sha256);
    assert_eq!(restored[0]["version"], "1.0.0");

    // Verify Device 1 & Device 2 have distinct Ed25519 device keys!
    let dev1_status: serde_json::Value = serde_json::from_slice(
        &Command::new(decapod_bin())
            .args(["plugin", "status", "--format", "json"])
            .env(MARKETPLACE_HOME_ENV, &dev1_home)
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let dev2_status: serde_json::Value = serde_json::from_slice(
        &Command::new(decapod_bin())
            .args(["plugin", "status", "--format", "json"])
            .env(MARKETPLACE_HOME_ENV, &dev2_home)
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert_ne!(
        dev1_status["device_key_sha256_hex"],
        dev2_status["device_key_sha256_hex"]
    );

    // On a restored installation, discover the first run through the same CLI
    // as the storefront. Review the method and operation before using its data.
    let params = if is_real_official_binary {
        let discovery = Command::new(decapod_bin())
            .current_dir(&worktree)
            .args(["marketplace", "run", "official.handoff", "capabilities"])
            .env(MARKETPLACE_HOME_ENV, &dev2_home)
            .env(MARKETPLACE_ENDPOINT_ENV, &server.endpoint)
            .env(MARKETPLACE_ALLOW_LOOPBACK_ENV, "1")
            .env(MARKETPLACE_TRUST_ROOTS_FILE_ENV, &roots_file)
            .output()
            .unwrap();
        assert!(
            discovery.status.success(),
            "Handoff discovery failed: {}",
            String::from_utf8_lossy(&discovery.stderr)
        );
        let caps: serde_json::Value = serde_json::from_slice(&discovery.stdout).unwrap();
        let example = &caps["response"]["result"]["first_run"];
        assert_eq!(example["method"], "observe_delta");
        assert_eq!(example["operation"], "handoff.compile");
        assert!(example["params"].is_object());
        example["params"].to_string()
    } else {
        compile_params.to_string()
    };
    let run_dev2 = Command::new(decapod_bin())
        .current_dir(&worktree)
        .args([
            "marketplace",
            "run",
            "official.handoff",
            "observe_delta",
            "--operation",
            "handoff.compile",
            "--params",
            &params,
            "--format",
            "json",
        ])
        .env(MARKETPLACE_HOME_ENV, &dev2_home)
        .env(MARKETPLACE_ENDPOINT_ENV, &server.endpoint)
        .env(MARKETPLACE_ALLOW_LOOPBACK_ENV, "1")
        .env(MARKETPLACE_TRUST_ROOTS_FILE_ENV, &roots_file)
        .output()
        .unwrap();
    assert!(
        run_dev2.status.success(),
        "Device 2 handoff run failed: {}",
        String::from_utf8_lossy(&run_dev2.stderr)
    );
    let dev2_run_json: serde_json::Value = serde_json::from_slice(&run_dev2.stdout).unwrap();
    assert_eq!(dev2_run_json["launched_bytes_sha256"], catalog_sha256);
    assert_eq!(dev2_run_json["grants_readiness"], false);
    let _ = PLUGIN_RUN_RECEIPT_SCHEMA;
    let _ = AtomicUsize::new(0);
}

// ============================================================================
// TEST 6 (#2768, #2816, #2849): Emergency Security Holds, Offline Exposure & CLI Parity
//   Emergency Security Hold Enforcement (Pre-Delivery Hold Gate, Two Device Profiles,
//   Rollback-to-Held Refusal, Unaffected Plugin Preservation, Post-Uninstall/Logout/
//   Issuer-Shutdown Offline Receipt Verification, Offline Exposure Disclosure,
//   and Published CLI Capability Parity).
// ============================================================================
#[test]
fn t2768_2816_emergency_security_hold_pre_delivery_gate_two_devices_rollback_and_offline_disclosure()
 {
    let tmp = tempfile::tempdir().unwrap();
    let target = current_host_target_triple().to_string();
    let worktree = tmp.path().join("hold-wt");
    fs::create_dir_all(&worktree).unwrap();

    // 0. Published CLI vs CI Binary Capability Parity (#2849):
    //    Verify the compiled `decapod` binary exposes `marketplace` / `plugin` / `plugins` AND
    //    `ext skill-preview` cleanly, while preserving fail-closed `MARKET_ROOTS_UNPROVISIONED`
    //    when production trust roots are unprovisioned (zero hardcoded test keys!).
    assert!(
        decapod::core::extension_sdk::marketplace::platform_pins().is_none(),
        "production binary must never ship hardcoded test trust roots"
    );
    let top_help = Command::new(decapod_bin()).arg("--help").output().unwrap();
    assert!(top_help.status.success());
    let top_help_txt = String::from_utf8_lossy(&top_help.stdout);
    assert!(top_help_txt.contains("marketplace"));
    assert!(top_help_txt.contains("ext"));
    let plugin_help = Command::new(decapod_bin())
        .args(["plugin", "--help"])
        .output()
        .unwrap();
    assert!(plugin_help.status.success());
    let plugin_help_txt = String::from_utf8_lossy(&plugin_help.stdout);
    for sub in [
        "install",
        "sync",
        "run",
        "rollback",
        "restore",
        "remove",
        "status",
        "verify-receipt",
    ] {
        assert!(
            plugin_help_txt.contains(sub),
            "`decapod plugin --help` missing subcommand `{sub}`"
        );
    }
    let skill_help = Command::new(decapod_bin())
        .args(["ext", "skill-preview", "--help"])
        .output()
        .unwrap();
    assert!(skill_help.status.success());

    let server = MockRegistryServer::start(None);
    let plugin_a_v1 = deterministic_stdio_plugin_script(
        "creator-a.held-target",
        "1.0.0",
        20,
        false,
        false,
        false,
    );
    let plugin_a_v2 = deterministic_stdio_plugin_script(
        "creator-a.held-target",
        "2.0.0",
        250,
        false,
        false,
        false,
    );
    let plugin_b_v1 =
        deterministic_stdio_plugin_script("creator-b.unaffected", "1.0.0", 15, false, false, false);
    let a_v1_sha = encode_hex_lower(&Sha256::digest(&plugin_a_v1));
    let a_v2_sha = encode_hex_lower(&Sha256::digest(&plugin_a_v2));

    {
        let mut st = server.state.lock().unwrap();
        st.sessions
            .insert("tok-dev1".to_string(), (8801, "sec-operator".to_string()));
        st.device_codes.insert(
            "code-dev1".to_string(),
            (8801, "sec-operator".to_string(), "tok-dev1".to_string()),
        );
        st.sessions
            .insert("tok-dev2".to_string(), (8801, "sec-operator".to_string()));
        st.device_codes.insert(
            "code-dev2".to_string(),
            (8801, "sec-operator".to_string(), "tok-dev2".to_string()),
        );
        st.entitlements
            .insert((8801, "creator-a.held-target".to_string()));
        st.entitlements
            .insert((8801, "creator-b.unaffected".to_string()));
        st.library.push((
            8801,
            "creator-a.held-target".to_string(),
            "creator-a.held-target".to_string(),
            "2.0.0".to_string(),
            2,
        ));
        st.library.push((
            8801,
            "creator-b.unaffected".to_string(),
            "creator-b.unaffected".to_string(),
            "1.0.0".to_string(),
            1,
        ));

        for (lid, ver, rev, bytes) in [
            ("creator-a.held-target", "1.0.0", 1u64, &plugin_a_v1),
            ("creator-a.held-target", "2.0.0", 2u64, &plugin_a_v2),
            ("creator-b.unaffected", "1.0.0", 1u64, &plugin_b_v1),
        ] {
            st.insert_release(MockRelease {
                listing_id: lid.to_string(),
                extension_id: lid.to_string(),
                publisher_id: format!("pub-{lid}"),
                version: ver.to_string(),
                listing_revision: rev,
                target: target.clone(),
                manifest: build_stdio_manifest(lid, ver, bytes, 5000, 64 * 1024),
                artifact_bytes: bytes.clone(),
                declared_size: bytes.len() as u64,
                resources: vec![],
                withdrawn: false,
                revoked_digests: vec![],
                download_delay_ms: 0,
                on_download_start: None,
                grant_window_override: None,
            });
        }
    }

    // Device 1 (already-installed device) & Device 2 (clean second device profile)
    let dev1_root = tmp.path().join("dev1-store");
    let dev2_root = tmp.path().join("dev2-store");
    let dev1 = MarketplaceClient::new(
        MarketplaceConfig::for_local_registry(
            dev1_root.clone(),
            server.endpoint.clone(),
            Some(server.pins),
        )
        .unwrap(),
    )
    .unwrap();
    let dev2 = MarketplaceClient::new(
        MarketplaceConfig::for_local_registry(
            dev2_root.clone(),
            server.endpoint.clone(),
            Some(server.pins),
        )
        .unwrap(),
    )
    .unwrap();
    dev1.login_exchange("code-dev1").unwrap();
    dev2.login_exchange("code-dev2").unwrap();

    // Install Plugin A v1.0.0, then upgrade to v2.0.0 (so v1.0.0 is retained as `previous_version`!)
    // and install unaffected Plugin B v1.0.0 on Device 1.
    let inst_a_v1 = dev1
        .install("creator-a.held-target", Some("1.0.0"), None)
        .unwrap();
    assert_eq!(inst_a_v1.artifact_sha256, a_v1_sha);
    let inst_a_v2 = dev1
        .install("creator-a.held-target", Some("2.0.0"), None)
        .unwrap();
    assert_eq!(inst_a_v2.artifact_sha256, a_v2_sha);
    let prior_install_receipt_id = inst_a_v2.receipt_id.clone();
    let inst_b = dev1
        .install("creator-b.unaffected", Some("1.0.0"), None)
        .unwrap();
    assert_eq!(inst_b.version, "1.0.0");

    let state_a = dev1.load_installed_plugin("creator-a.held-target").unwrap();
    assert_eq!(state_a.active_version, "2.0.0");
    assert_eq!(state_a.previous_version.as_deref(), Some("1.0.0"));

    // Run Plugin A v2.0.0 cleanly BEFORE the emergency security hold -> capture prior completed run receipt!
    let prior_run = dev1
        .run_plugin(
            "creator-a.held-target",
            PluginRunOptions {
                worktree_path: worktree.clone(),
                method: "observe_delta".to_string(),
                params: serde_json::json!({"seq": "before-hold"}),
                operation: None,
                timeout_ms: Some(5000),
                cancel: None,
                on_after_spawn: None,
            },
        )
        .unwrap();
    let prior_run_receipt_id = prior_run.receipt_id.clone();
    let run_receipts_before_hold = dev1.status().run_receipts_count;
    assert_eq!(run_receipts_before_hold, 1);

    // 1. PRE-DELIVERY EMERGENCY SECURITY HOLD GATE:
    //    Launch Plugin A v2.0.0; while in flight (`on_after_spawn`), place Emergency Security Hold
    //    on BOTH v2.0.0 AND v1.0.0! Assert late result is WITHHELD and ZERO success receipt is written!
    let srv_state_hold = Arc::clone(&server.state);
    let a_v1_sha_c = a_v1_sha.clone();
    let a_v2_sha_c = a_v2_sha.clone();
    let held_mid_flight_err = dev1
        .run_plugin(
            "creator-a.held-target",
            PluginRunOptions {
                worktree_path: worktree.clone(),
                method: "observe_delta".to_string(),
                params: serde_json::json!({"seq": "during-emergency-hold"}),
                operation: None,
                timeout_ms: Some(5000),
                cancel: None,
                on_after_spawn: Some(Arc::new(move || {
                    let mut st = srv_state_hold.lock().unwrap();
                    st.policy_epoch += 1;
                    st.held_releases.insert(
                        ("creator-a.held-target".to_string(), "2.0.0".to_string()),
                        "emergency_security_hold_cve_2026_0001".to_string(),
                    );
                    st.held_releases.insert(
                        ("creator-a.held-target".to_string(), "1.0.0".to_string()),
                        "emergency_security_hold_cve_2026_0001".to_string(),
                    );
                    st.held_digests.insert(a_v2_sha_c.clone());
                    st.held_digests.insert(a_v1_sha_c.clone());
                })),
            },
        )
        .unwrap_err();
    assert!(
        held_mid_flight_err.contains("MARKET_RUN_HELD_MID_FLIGHT"),
        "expected mid-flight emergency security hold withholding, got: {held_mid_flight_err}"
    );
    assert_eq!(
        dev1.status().run_receipts_count,
        run_receipts_before_hold,
        "withheld mid-flight held run MUST write ZERO success receipt"
    );

    // 2. ALREADY-INSTALLED DEVICE (Device 1): deny ALL subsequent run, rollback-to-held, sync, install, restore!
    let next_run_err = dev1
        .run_plugin(
            "creator-a.held-target",
            PluginRunOptions {
                worktree_path: worktree.clone(),
                method: "health".to_string(),
                params: serde_json::json!({}),
                operation: None,
                timeout_ms: Some(5000),
                cancel: None,
                on_after_spawn: None,
            },
        )
        .unwrap_err();
    assert!(
        next_run_err.contains("MARKET_RELEASE_HELD"),
        "expected MARKET_RELEASE_HELD on subsequent Device 1 run, got: {next_run_err}"
    );

    // Rollback to held v1.0.0 MUST BE FORBIDDEN (`MARKET_ROLLBACK_TARGET_HELD`) and leave active version unchanged!
    let rb_err = dev1.rollback("creator-a.held-target").unwrap_err();
    assert!(
        rb_err.contains("MARKET_ROLLBACK_TARGET_HELD"),
        "expected MARKET_ROLLBACK_TARGET_HELD forbidding rollback to held bytes, got: {rb_err}"
    );
    assert_eq!(
        dev1.load_installed_plugin("creator-a.held-target")
            .unwrap()
            .active_version,
        "2.0.0"
    );

    // Sync on Device 1 MUST report held_quarantined for Plugin A while preserving Plugin B with ZERO downloads!
    let sync_spec = ProjectPluginSyncSpec {
        enabled: vec![
            "creator-a.held-target".to_string(),
            "creator-b.unaffected".to_string(),
        ],
        pins: BTreeMap::from([
            ("creator-a.held-target".to_string(), "2.0.0".to_string()),
            ("creator-b.unaffected".to_string(), "1.0.0".to_string()),
        ]),
        provider_overrides: BTreeMap::new(),
    };
    let dev1_sync = dev1.sync_project_plugins(&sync_spec, None).unwrap();
    assert!(!dev1_sync.synced_ok);
    assert_eq!(dev1_sync.downloads_performed, 0);
    let entry_a = dev1_sync
        .entries
        .iter()
        .find(|e| e.listing_id == "creator-a.held-target")
        .unwrap();
    assert_eq!(entry_a.status, "held_quarantined");
    let entry_b = dev1_sync
        .entries
        .iter()
        .find(|e| e.listing_id == "creator-b.unaffected")
        .unwrap();
    assert_eq!(entry_b.status, "already_synced");
    assert!(!entry_b.downloaded);

    // Install & Restore on Device 1 MUST FAIL CLOSED for held Plugin A!
    assert!(
        dev1.install("creator-a.held-target", Some("2.0.0"), None)
            .unwrap_err()
            .contains("MARKET_RELEASE_HELD")
    );
    assert!(
        dev1.restore(Some("creator-a.held-target"), None)
            .unwrap_err()
            .contains("MARKET_RELEASE_HELD")
    );

    // 3. CLEAN SECOND DEVICE (Device 2): deny install, sync, and restore of held Plugin A; allow Plugin B!
    assert!(
        dev2.install("creator-a.held-target", Some("2.0.0"), None)
            .unwrap_err()
            .contains("MARKET_RELEASE_HELD")
    );
    assert!(
        dev2.load_installed_plugin("creator-a.held-target")
            .is_none()
    );
    assert!(
        dev2.restore(Some("creator-a.held-target"), None)
            .unwrap_err()
            .contains("MARKET_RELEASE_HELD")
    );
    let dev2_sync = dev2.sync_project_plugins(&sync_spec, None).unwrap();
    assert!(!dev2_sync.synced_ok);
    assert_eq!(
        dev2_sync
            .entries
            .iter()
            .find(|e| e.listing_id == "creator-a.held-target")
            .unwrap()
            .status,
        "held_quarantined"
    );
    assert_eq!(
        dev2_sync
            .entries
            .iter()
            .find(|e| e.listing_id == "creator-b.unaffected")
            .unwrap()
            .status,
        "installed"
    );

    // 4. UNAFFECTED PLUGIN B on Device 1 continues executing cleanly with ZERO extra downloads on Device 1!
    let b_downloads_before_dev1_run = server
        .state
        .lock()
        .unwrap()
        .download_count("creator-b.unaffected", "1.0.0");
    let run_b = dev1
        .run_plugin(
            "creator-b.unaffected",
            PluginRunOptions {
                worktree_path: worktree.clone(),
                method: "observe_delta".to_string(),
                params: serde_json::json!({"seq": "unaffected-still-works"}),
                operation: None,
                timeout_ms: Some(5000),
                cancel: None,
                on_after_spawn: None,
            },
        )
        .unwrap();
    assert!(!run_b.grants_readiness);
    assert_eq!(
        server
            .state
            .lock()
            .unwrap()
            .download_count("creator-b.unaffected", "1.0.0"),
        b_downloads_before_dev1_run,
        "unaffected Plugin B must run with zero extra downloads"
    );

    // 5. EXPLICIT OFFLINE EXPOSURE DISCLOSURE on status
    let dev1_st = dev1.status();
    assert!(
        !dev1_st
            .offline_exposure_disclosure
            .instant_airgapped_recall_possible
    );
    assert!(
        dev1_st
            .offline_exposure_disclosure
            .online_grant_required_for_execution
    );
    assert!(dev1_st.held_releases_count >= 1);
    assert!(dev1_st.held_digests_count >= 1);

    // 6. UNINSTALL Plugin A, LOG OUT, AND SHUT DOWN ISSUER SERVER COMPLETELY, then verify BOTH prior
    //    completed install & run receipts offline (zero execution, network, or state mutation)
    //    and confirm prior receipts NEVER satisfy the interrupted run (`satisfies_other_runs == false`)!
    assert!(dev1.remove("creator-a.held-target").unwrap());
    dev1.logout().unwrap();
    drop(server); // Issuer is completely shut down!

    let dev1_offline = MarketplaceClient::new(MarketplaceConfig {
        store_root: dev1_root.clone(),
        endpoint: None,
        allow_loopback_http: false,
        max_artifact_bytes: decapod::core::marketplace::DEFAULT_MAX_ARTIFACT_BYTES,
        host_api: "v1".to_string(),
        pins: None,
        clock: None,
    })
    .unwrap();
    let snap_before_verify = dir_fingerprint(&dev1_root);
    let vr_run = dev1_offline
        .verify_receipt_offline(&prior_run_receipt_id)
        .unwrap();
    let vr_inst = dev1_offline
        .verify_receipt_offline(&prior_install_receipt_id)
        .unwrap();
    assert_eq!(
        dir_fingerprint(&dev1_root),
        snap_before_verify,
        "offline receipt verification must perform ZERO state mutations"
    );
    for vr in [&vr_run, &vr_inst] {
        assert!(vr.valid);
        assert!(vr.offline_verified);
        assert!(!vr.binary_still_installed);
        assert!(vr.plugin_currently_held);
        assert!(!vr.satisfies_other_runs);
        assert_eq!(vr.executions_performed, 0);
        assert_eq!(vr.network_calls, 0);
        assert!(!vr.mutated_state);
        assert!(!vr.grants_readiness);
        assert!(
            !vr.offline_exposure_disclosure
                .instant_airgapped_recall_possible
        );
        assert!(
            vr.offline_exposure_disclosure
                .online_grant_required_for_execution
        );
    }
    assert_eq!(vr_run.receipt_kind, "plugin_run");
    assert_eq!(vr_inst.receipt_kind, "marketplace_install");
    assert_eq!(
        vr_run.launched_bytes_sha256.as_deref(),
        Some(a_v2_sha.as_str())
    );
}
