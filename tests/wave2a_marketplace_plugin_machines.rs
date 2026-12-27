//! Comprehensive end-to-end integration & adversarial tests for Decapod Wave 2A:
//! - `#2764`: Runtime admission wiring (`decapod ext admit`, `ext.admit`, `ext.verify` with artifact, dual carriers & all denial classes)
//! - `#2765`: Versioned public plugin API schemas, author SDK CLI (`init`, `lint`, `simulate`, `package`), & sandboxed offline simulator
//! - `#2768`: Public Marketplace client & verified outside-repo binary installer (loopback mock registry E2E)
//! - `#2769`: Bounded, opt-in/dismissible optional capability discovery (`capabilities`, `capability_contract`, `discover`)
//! - `#2775`: Per-repo `<project>.decapod` machine registration (`refs/decapod/machines/*`), debouncing, minimal license-auth client, cached Ed25519 offline lease, & offline signed Site License bundle

use decapod::core::capability_contract::validate_optional_hints_non_authoritative;
use decapod::core::confinement_assurance::RequiredSandboxLevel;
use decapod::core::crypto_agility::{CryptoAgilityDescriptor, encode_hex_lower};
use decapod::core::discover::{DiscoverOptions, discover_repository};
use decapod::core::extension_sdk::{
    AdmissionStage, CONTINUATION_OBSERVATION_SCHEMA, ContinuationEvidenceCursor,
    ContinuationObservation, ContinuationProposal, ContinuationProposalKind, ContinuationRunStatus,
    EXTENSION_MANIFEST_SCHEMA, ExtensionCarrier, ExtensionEgressPolicy, ExtensionExecutionMode,
    ExtensionManifest, ExtensionResourceBounds, INFRA_PROVIDER_SCHEMA,
    MARKETPLACE_ADMISSION_SCHEMA, PLUGIN_RPC_SCHEMA, PluginRpcRequest, PluginRpcResponse,
    StepAttemptObservation, StepAttemptState, evaluate_continuation_observation,
    marketplace::{
        AdmissionPolicy, Operation, PlatformPins, Proof, Request, admit, admit_with_pins,
    },
    validate_continuation_observe_delta_exchange,
};
use decapod::core::host_identity::{current_host_target_triple, derive_machine_id};
use decapod::core::machine_lease::{
    MACHINE_LEASE_SCHEMA, MachineAuthStatus, MachineAuthorizationContext, MachineOperationIntent,
    RemoteMachineAuthResponse, SITE_LICENSE_SCHEMA, SignedMachineLease, SignedSiteLicenseBundle,
    evaluate_machine_authorization, local_lease_cache_path, local_site_license_path,
};
use decapod::core::marketplace::{
    CatalogInspectResponse, CatalogListingSummary, CatalogSearchResponse,
    DeviceLoginExchangeResponse, DeviceLoginStartResponse, GrantAcquireResponse, LibraryEntry,
    LibraryResponse, MarketplaceClient, MarketplaceConfig, TargetArtifactDescriptor,
    validate_store_outside_repo_and_sidecar,
};
use decapod::core::optional_capabilities::{
    OptionalCapabilityState, OptionalDiscoveryContext, RawCapabilityCandidate,
    dismiss_user_capability, evaluate_optional_capabilities, undismiss_user_capability,
};
use decapod::core::plugin_sdk::{CONTINUATION_OBSERVE_DELTA_EXAMPLE_JSON, simulate_extension};
use decapod::core::sidecar_state::{MachineStatus, REF_MACHINES_PREFIX, SidecarStateRepo};
use decapod::core::state_backend::{AdvisoryKnowledgeInput, KnowledgePlaneStore};
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

fn decapod_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_decapod"))
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1_700_000_000)
}

fn gen_ed25519() -> (Ed25519KeyPair, [u8; 32]) {
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
    let pk: [u8; 32] = kp.public_key().as_ref().try_into().unwrap();
    (kp, pk)
}

fn build_manifest(
    id: &str,
    version: &str,
    carrier: ExtensionCarrier,
    bytes: &[u8],
) -> ExtensionManifest {
    ExtensionManifest {
        schema: EXTENSION_MANIFEST_SCHEMA.to_string(),
        provider_schema: INFRA_PROVIDER_SCHEMA.to_string(),
        extension_id: id.to_string(),
        version: version.to_string(),
        execution_mode: ExtensionExecutionMode::ReadOnlyObservation,
        grants_readiness: false,
        carrier,
        egress_policy: ExtensionEgressPolicy {
            default_deny: true,
            allowed_https_hosts: vec!["api.example.org".to_string()],
            allow_redirects: false,
        },
        resource_bounds: ExtensionResourceBounds {
            max_wall_ms: 10_000,
            max_memory_bytes: 64 * 1024 * 1024,
            max_output_bytes: 512 * 1024,
        },
        artifact_sha256: encode_hex_lower(&Sha256::digest(bytes)),
        crypto_agility: CryptoAgilityDescriptor::hybrid_ed25519_mldsa65_sha3_256(),
        signer_public_key_hex: None,
        signature_hex: None,
    }
}

// ============================================================================
// Deterministic Loopback Mock Marketplace HTTP Server (`#2768`)
// ============================================================================

#[derive(Clone)]
struct MockRelease {
    version: String,
    listing_revision: u64,
    target: String,
    manifest: ExtensionManifest,
    /// Bytes delivered on HTTP download (can differ from manifest bytes for corruption tests!)
    served_bytes: Vec<u8>,
    declared_size: u64,
    truncate_http_content_length: bool,
    withdrawn: bool,
    revoked_digests: Vec<String>,
}

struct MockRegistryState {
    release_key: Ed25519KeyPair,
    grant_key: Ed25519KeyPair,
    policy_epoch: u64,
    /// listing_id -> current release + historical versions
    listings: BTreeMap<String, Vec<MockRelease>>,
    /// token -> (github_user_id, github_login)
    tokens: BTreeMap<String, (u64, String)>,
    /// device_code -> (github_user_id, github_login, token)
    device_codes: BTreeMap<String, (u64, String, String)>,
    /// github_user_id -> acquired listing_ids
    libraries: BTreeMap<u64, Vec<String>>,
    /// Force authorization denial with neutral code + action_url
    force_deny_grant: Option<(String, String)>,
    /// Track downloads count (proving restore reuses entitlement without re-purchase)
    grant_requests: usize,
    stop: bool,
}

struct MockMarketplaceServer {
    addr: String,
    state: Arc<Mutex<MockRegistryState>>,
    pins: PlatformPins,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockMarketplaceServer {
    fn start() -> Self {
        let (release_key, release_pk) = gen_ed25519();
        let (grant_key, grant_pk) = gen_ed25519();
        let pins = PlatformPins {
            release: release_pk,
            grant: grant_pk,
        };
        let state = Arc::new(Mutex::new(MockRegistryState {
            release_key,
            grant_key,
            policy_epoch: 10,
            listings: BTreeMap::new(),
            tokens: BTreeMap::new(),
            device_codes: BTreeMap::new(),
            libraries: BTreeMap::new(),
            force_deny_grant: None,
            grant_requests: 0,
            stop: false,
        }));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = format!("http://{}", listener.local_addr().unwrap());
        let st_clone = Arc::clone(&state);

        let handle = thread::spawn(move || {
            loop {
                if st_clone.lock().unwrap().stop {
                    break;
                }
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        handle_mock_marketplace_conn(&mut stream, &st_clone);
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            addr,
            state,
            pins,
            handle: Some(handle),
        }
    }
}

impl Drop for MockMarketplaceServer {
    fn drop(&mut self) {
        self.state.lock().unwrap().stop = true;
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn read_http_request(
    stream: &mut TcpStream,
) -> Option<(String, String, BTreeMap<String, String>, Vec<u8>)> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
    };
    let head = std::str::from_utf8(&buf[..header_end]).ok()?;
    let mut lines = head.lines();
    let first = lines.next()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    let mut headers = BTreeMap::new();
    let mut content_len = 0usize;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let kl = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if kl == "content-length" {
                content_len = val.parse().unwrap_or(0);
            }
            headers.insert(kl, val);
        }
    }
    let mut body = buf[header_end + 4..].to_vec();
    while body.len() < content_len {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(content_len);
    Some((method, path, headers, body))
}

fn write_http(
    stream: &mut TcpStream,
    status: u16,
    ctype: &str,
    body: &[u8],
    fake_content_len: Option<usize>,
) {
    let cl = fake_content_len.unwrap_or(body.len());
    let head = format!(
        "HTTP/1.1 {status} OK\r\nContent-Type: {ctype}\r\nContent-Length: {cl}\r\nConnection: close\r\n\r\n"
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn handle_mock_marketplace_conn(stream: &mut TcpStream, state: &Arc<Mutex<MockRegistryState>>) {
    let Some((method, path_query, headers, body)) = read_http_request(stream) else {
        return;
    };
    let (path, query) = match path_query.split_once('?') {
        Some((p, q)) => (p, q),
        None => (path_query.as_str(), ""),
    };
    let bearer = headers
        .get("authorization")
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .map(String::from);

    let mut st = state.lock().unwrap();

    if method == "GET" && path == "/v1/marketplace/search" {
        let listings: Vec<CatalogListingSummary> = st
            .listings
            .iter()
            .filter_map(|(id, rels)| {
                let latest = rels.last()?;
                Some(CatalogListingSummary {
                    listing_id: id.clone(),
                    extension_id: latest.manifest.extension_id.clone(),
                    publisher_id: "pub-acme".to_string(),
                    display_name: latest.manifest.extension_id.clone(),
                    summary: "Verified mock plugin".to_string(),
                    latest_version: latest.version.clone(),
                    listing_revision: latest.listing_revision,
                    carriers: vec![latest.manifest.carrier.kind_str().to_string()],
                    targets: vec![latest.target.clone()],
                    listing_url: Some(format!("https://marketplace.example.org/listings/{id}")),
                    withdrawn: latest.withdrawn,
                })
            })
            .collect();
        let resp = CatalogSearchResponse {
            listings,
            policy_epoch: st.policy_epoch,
        };
        write_http(
            stream,
            200,
            "application/json",
            &serde_json::to_vec(&resp).unwrap(),
            None,
        );
        return;
    }

    if method == "GET" && path.starts_with("/v1/marketplace/listings/") {
        let raw_id = path.trim_start_matches("/v1/marketplace/listings/");
        let listing_id = raw_id.replace("%2F", "/");
        let req_ver = query.strip_prefix("version=");
        let Some(rels) = st.listings.get(&listing_id) else {
            write_http(stream, 404, "application/json", b"{}", None);
            return;
        };
        let rel = match req_ver {
            Some(v) => rels.iter().find(|r| r.version == v),
            None => rels.last(),
        };
        let Some(rel) = rel else {
            write_http(stream, 404, "application/json", b"{}", None);
            return;
        };
        let now = now_secs();
        let resp = CatalogInspectResponse {
            listing_id: listing_id.clone(),
            extension_id: rel.manifest.extension_id.clone(),
            publisher_id: "pub-acme".to_string(),
            display_name: rel.manifest.extension_id.clone(),
            summary: "Verified mock plugin".to_string(),
            version: rel.version.clone(),
            listing_revision: rel.listing_revision,
            policy_epoch: st.policy_epoch,
            policy_expires_at: now + 3600,
            host_api: "v1".to_string(),
            dependencies_sha256_hex: encode_hex_lower(&Sha256::digest(b"[]")),
            manifest: rel.manifest.clone(),
            targets: vec![TargetArtifactDescriptor {
                target: rel.target.clone(),
                arch: rel.target.split('-').next().unwrap_or("wasm32").to_string(),
                abi: "v1".to_string(),
                carrier: rel.manifest.carrier.kind_str().to_string(),
                min_runtime: "0.204.0".to_string(),
                api_range: "^1.0".to_string(),
                size: rel.declared_size,
                artifact_sha256: rel.manifest.artifact_sha256.clone(),
                download_url: format!(
                    "/v1/marketplace/artifacts/{}/{}/{}",
                    listing_id.replace('/', "%2F"),
                    rel.version,
                    rel.target
                ),
            }],
            listing_url: Some(format!(
                "https://marketplace.example.org/listings/{listing_id}"
            )),
            withdrawn: rel.withdrawn,
            revoked_digests: rel.revoked_digests.clone(),
        };
        write_http(
            stream,
            200,
            "application/json",
            &serde_json::to_vec(&resp).unwrap(),
            None,
        );
        return;
    }

    if method == "POST" && path == "/v1/marketplace/auth/device/start" {
        let resp = DeviceLoginStartResponse {
            device_code: "dev-code-user1".to_string(),
            user_code: "ABCD-1234".to_string(),
            verification_url: "https://marketplace.example.org/device".to_string(),
            expires_in_secs: 600,
        };
        write_http(
            stream,
            200,
            "application/json",
            &serde_json::to_vec(&resp).unwrap(),
            None,
        );
        return;
    }

    if method == "POST" && path == "/v1/marketplace/auth/device/exchange" {
        let req: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        let code = req["device_code"].as_str().unwrap_or("");
        if let Some((uid, login, tok)) = st.device_codes.get(code).cloned() {
            let resp = DeviceLoginExchangeResponse {
                github_user_id: uid,
                github_login: login,
                access_token: tok,
                expires_at: now_secs() + 3600,
            };
            write_http(
                stream,
                200,
                "application/json",
                &serde_json::to_vec(&resp).unwrap(),
                None,
            );
        } else {
            write_http(
                stream,
                401,
                "application/json",
                b"{\"error\":\"invalid_device_code\"}",
                None,
            );
        }
        return;
    }

    if method == "GET" && path == "/v1/marketplace/library" {
        let Some((uid, _)) = bearer.as_deref().and_then(|t| st.tokens.get(t)).cloned() else {
            write_http(stream, 401, "application/json", b"{}", None);
            return;
        };
        let owned = st.libraries.get(&uid).cloned().unwrap_or_default();
        let entries: Vec<LibraryEntry> = owned
            .into_iter()
            .filter_map(|id| {
                let latest = st.listings.get(&id)?.last()?;
                Some(LibraryEntry {
                    listing_id: id.clone(),
                    extension_id: latest.manifest.extension_id.clone(),
                    version: latest.version.clone(),
                    listing_revision: latest.listing_revision,
                    restorable: !latest.withdrawn,
                    withdrawn: latest.withdrawn,
                    listing_url: Some(format!("https://marketplace.example.org/listings/{id}")),
                })
            })
            .collect();
        let resp = LibraryResponse {
            github_user_id: uid,
            entries,
            policy_epoch: st.policy_epoch,
        };
        write_http(
            stream,
            200,
            "application/json",
            &serde_json::to_vec(&resp).unwrap(),
            None,
        );
        return;
    }

    if method == "POST" && path == "/v1/marketplace/grants" {
        st.grant_requests += 1;
        let Some((uid, _)) = bearer.as_deref().and_then(|t| st.tokens.get(t)).cloned() else {
            write_http(stream, 401, "application/json", b"{}", None);
            return;
        };
        if let Some((ref code, ref action_url)) = st.force_deny_grant {
            let deny = GrantAcquireResponse {
                status: "denied".to_string(),
                reason_code: Some(code.clone()),
                action_url: Some(action_url.clone()),
                release_signature_hex: None,
                grant_signature_hex: None,
                issued_at: 0,
                expires_at: 0,
                policy_epoch: st.policy_epoch,
                policy_expires_at: 0,
            };
            write_http(
                stream,
                403,
                "application/json",
                &serde_json::to_vec(&deny).unwrap(),
                None,
            );
            return;
        }
        let req: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        let listing_id = req["listing_id"].as_str().unwrap_or("");
        let version = req["version"].as_str().unwrap_or("");
        let target = req["target"].as_str().unwrap_or("");
        let host_api = req["host_api"].as_str().unwrap_or("v1");
        let dev_sha: [u8; 32] = decapod::core::crypto_agility::decode_hex(
            req["device_key_sha256_hex"].as_str().unwrap_or(""),
        )
        .unwrap()
        .try_into()
        .unwrap();
        let challenge: [u8; 32] =
            decapod::core::crypto_agility::decode_hex(req["challenge_hex"].as_str().unwrap_or(""))
                .unwrap()
                .try_into()
                .unwrap();

        let owned = st.libraries.get(&uid).cloned().unwrap_or_default();
        if !owned.iter().any(|x| x == listing_id) {
            let deny = GrantAcquireResponse {
                status: "denied".to_string(),
                reason_code: Some("authorization_required".to_string()),
                action_url: Some(format!(
                    "https://marketplace.example.org/listings/{listing_id}"
                )),
                release_signature_hex: None,
                grant_signature_hex: None,
                issued_at: 0,
                expires_at: 0,
                policy_epoch: st.policy_epoch,
                policy_expires_at: 0,
            };
            write_http(
                stream,
                403,
                "application/json",
                &serde_json::to_vec(&deny).unwrap(),
                None,
            );
            return;
        }

        let rel = st
            .listings
            .get(listing_id)
            .and_then(|v| v.iter().find(|r| r.version == version))
            .cloned()
            .unwrap();
        let digest = rel.manifest.manifest_digest_sha256().unwrap();
        let now = now_secs();
        let sign_req = Request {
            listing_revision: rel.listing_revision,
            publisher_id: "pub-acme",
            host_api,
            dependencies_sha256: Sha256::digest(b"[]").into(),
            active_listing: Some(listing_id),
            selected_manifest_sha256: &digest,
            target,
            policy_epoch: st.policy_epoch,
            policy_expires_at: now + 3600,
            now,
            github_user_id: uid,
            device_key_sha256: dev_sha,
            challenge,
            operation: Operation::Install,
        };
        let rel_payload = sign_req
            .release_payload(rel.declared_size as usize)
            .unwrap();
        let rel_sig = st.release_key.sign(&rel_payload);
        let mut proof = Proof {
            release_signature: rel_sig.as_ref().try_into().unwrap(),
            grant_signature: [0; 64],
            issued_at: now.saturating_sub(5),
            expires_at: now + 300,
        };
        let grant_payload = sign_req.grant_payload(&rel_payload, &proof).unwrap();
        let grant_sig = st.grant_key.sign(&grant_payload);
        proof.grant_signature = grant_sig.as_ref().try_into().unwrap();

        let ok = GrantAcquireResponse {
            status: "authorized".to_string(),
            reason_code: None,
            action_url: None,
            release_signature_hex: Some(encode_hex_lower(&proof.release_signature)),
            grant_signature_hex: Some(encode_hex_lower(&proof.grant_signature)),
            issued_at: proof.issued_at,
            expires_at: proof.expires_at,
            policy_epoch: st.policy_epoch,
            policy_expires_at: now + 3600,
        };
        write_http(
            stream,
            200,
            "application/json",
            &serde_json::to_vec(&ok).unwrap(),
            None,
        );
        return;
    }

    if method == "GET" && path.starts_with("/v1/marketplace/artifacts/") {
        let tail = path.trim_start_matches("/v1/marketplace/artifacts/");
        let segs: Vec<&str> = tail.split('/').collect();
        if segs.len() >= 3 {
            let listing_id = segs[0].replace("%2F", "/");
            let version = segs[1];
            if let Some(rel) = st
                .listings
                .get(&listing_id)
                .and_then(|v| v.iter().find(|r| r.version == version))
            {
                let fake_len = if rel.truncate_http_content_length {
                    Some(rel.served_bytes.len() + 64)
                } else {
                    None
                };
                write_http(
                    stream,
                    200,
                    "application/octet-stream",
                    &rel.served_bytes,
                    fake_len,
                );
                return;
            }
        }
        write_http(stream, 404, "application/octet-stream", b"", None);
        return;
    }

    write_http(stream, 404, "application/json", b"{}", None);
}

// ============================================================================
// TEST 1: #2764 + #2765 Author SDK CLI, Simulator, Packaging & Runtime Admission
// ============================================================================

#[test]
fn wave2a_2764_2765_cli_rpc_sdk_simulator_package_and_admission_e2e() {
    let tmp = tempfile::tempdir().unwrap();
    let plugin_dir = tmp.path().join("acme-stdio-plugin");

    // 1. `decapod ext init` for stdio open-source plugin
    let init_out = Command::new(decapod_bin())
        .args([
            "ext",
            "init",
            plugin_dir.to_str().unwrap(),
            "--name",
            "acme.ext.e2e-stdio",
            "--carrier",
            "stdio",
            "--license",
            "open",
        ])
        .output()
        .unwrap();
    assert!(
        init_out.status.success(),
        "ext init failed: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );
    let init_json: serde_json::Value = serde_json::from_slice(&init_out.stdout).unwrap();
    assert_eq!(init_json["grants_readiness"], false);
    assert_eq!(init_json["authorizes_runtime"], false);

    let manifest_path = plugin_dir.join("extension-manifest.json");
    let exec_path = plugin_dir.join("bin/plugin.sh");
    let fixture_path = plugin_dir.join("fixtures/sample-request.json");

    // 2. `decapod ext lint` -> stage = author_lint, grants_readiness = false, authorizes_runtime = false
    let lint_out = Command::new(decapod_bin())
        .args(["ext", "lint", "--manifest", manifest_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(lint_out.status.success());
    let lint_json: serde_json::Value = serde_json::from_slice(&lint_out.stdout).unwrap();
    assert_eq!(lint_json["stage"], "author_lint");
    assert_eq!(lint_json["passed"], true);
    assert_eq!(lint_json["grants_readiness"], false);
    assert_eq!(lint_json["authorizes_runtime"], false);

    // 3. `decapod ext simulate` scrubs host credentials & writes zero files in project root
    // Replace starter script with one that echoes env var if leaked (proving env_clear!)
    let leak_probe_script = "#!/bin/sh\nset -eu\nIFS= read -r _req || true\nLEAK=\"${AWS_SECRET_ACCESS_KEY:-clean}\"\nprintf '{\"jsonrpc\":\"2.0\",\"protocol_schema\":\"decapod.plugin.rpc.v1\",\"id\":\"sim-1\",\"grants_readiness\":false,\"result\":{\"env_probe\":\"%s\"}}\\n' \"$LEAK\"\n";
    fs::write(&exec_path, leak_probe_script).unwrap();
    let mut manifest: ExtensionManifest =
        serde_json::from_str(&fs::read_to_string(&manifest_path).unwrap()).unwrap();
    manifest.artifact_sha256 = encode_hex_lower(&Sha256::digest(leak_probe_script.as_bytes()));
    fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();

    let sim_out = Command::new(decapod_bin())
        .env(
            "AWS_SECRET_ACCESS_KEY",
            "SUPER_SECRET_HOST_CREDENTIAL_NEVER_LEAK",
        )
        .args([
            "ext",
            "simulate",
            "--manifest",
            manifest_path.to_str().unwrap(),
            "--executable",
            exec_path.to_str().unwrap(),
            "--fixture",
            fixture_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        sim_out.status.success(),
        "ext simulate failed: {}",
        String::from_utf8_lossy(&sim_out.stderr)
    );
    let sim_json: serde_json::Value = serde_json::from_slice(&sim_out.stdout).unwrap();
    assert_eq!(sim_json["offline_only"], true);
    assert_eq!(sim_json["admitted"], false);
    assert_eq!(sim_json["authorizes_runtime"], false);
    assert_eq!(sim_json["grants_readiness"], false);
    assert_eq!(sim_json["env_scrubbed"], true);
    assert_eq!(sim_json["project_writes_performed"], 0);
    assert_eq!(sim_json["response"]["result"]["env_probe"], "clean");

    // 4. `decapod ext package` builds immutable `decapod.plugin-release.v1`
    let pkg_out_path = tmp.path().join("release/plugin-release.json");
    let host_target = current_host_target_triple();
    let pkg_out = Command::new(decapod_bin())
        .args([
            "ext",
            "package",
            "--manifest",
            manifest_path.to_str().unwrap(),
            "--artifact",
            exec_path.to_str().unwrap(),
            "--target",
            &host_target,
            "--license",
            "closed",
            "--out",
            pkg_out_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        pkg_out.status.success(),
        "ext package failed: {}",
        String::from_utf8_lossy(&pkg_out.stderr)
    );
    let pkg_json: serde_json::Value = serde_json::from_slice(&pkg_out.stdout).unwrap();
    assert_eq!(pkg_json["schema"], "decapod.plugin-release.v1");
    assert_eq!(pkg_json["license_model"], "closed_source_binary");
    assert_eq!(pkg_json["platform_signed"], false);
    assert_eq!(pkg_json["grants_readiness"], false);
    assert_eq!(pkg_json["targets"][0]["target"], host_target);
    assert_eq!(
        pkg_json["review_evidence_bundle"]["authorizes_runtime"],
        false
    );

    // 5. `decapod ext admit` fails closed on unprovisioned trust roots with structured schema
    let admit_out = Command::new(decapod_bin())
        .args([
            "ext",
            "admit",
            "--manifest",
            manifest_path.to_str().unwrap(),
            "--artifact",
            exec_path.to_str().unwrap(),
            "--target",
            &host_target,
        ])
        .output()
        .unwrap();
    assert!(!admit_out.status.success());
    let admit_json: serde_json::Value = serde_json::from_slice(&admit_out.stdout).unwrap();
    assert_eq!(admit_json["schema"], MARKETPLACE_ADMISSION_SCHEMA);
    assert_eq!(admit_json["stage"], "runtime_admission");
    assert_eq!(admit_json["admitted"], false);
    assert_eq!(admit_json["grants_readiness"], false);
    assert_eq!(admit_json["reason_code"], "MARKET_ROOTS_UNPROVISIONED");

    // 6. RPC `ext.verify` supports `--artifact` parity via `artifact_path` and `artifact_hex`
    let rpc_no_art = Command::new(decapod_bin())
        .args([
            "rpc",
            "--op",
            "ext.verify",
            "--params",
            &serde_json::to_string(&serde_json::json!({ "manifest": manifest })).unwrap(),
        ])
        .output()
        .unwrap();
    assert!(rpc_no_art.status.success());
    let rpc_no_art_val: serde_json::Value = serde_json::from_slice(&rpc_no_art.stdout).unwrap();

    let rpc_with_art = Command::new(decapod_bin())
        .args([
            "rpc",
            "--op",
            "ext.verify",
            "--params",
            &serde_json::to_string(&serde_json::json!({
                "manifest": manifest,
                "artifact_path": exec_path.to_str().unwrap()
            }))
            .unwrap(),
        ])
        .output()
        .unwrap();
    assert!(rpc_with_art.status.success());
    let rpc_with_art_val: serde_json::Value = serde_json::from_slice(&rpc_with_art.stdout).unwrap();
    assert_eq!(rpc_with_art_val["result"]["stage"], "conformance");
    assert_eq!(rpc_with_art_val["result"]["passed"], true);
    assert_ne!(
        rpc_no_art_val["result"]["report_digest_sha256"],
        rpc_with_art_val["result"]["report_digest_sha256"]
    );
    assert!(
        rpc_with_art_val["result"]["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["check_id"] == "artifact.sha256_integrity" && c["passed"] == true)
    );

    // Tampered artifact_hex fails in RPC ext.verify!
    let rpc_tampered = Command::new(decapod_bin())
        .args([
            "rpc",
            "--op",
            "ext.verify",
            "--params",
            &serde_json::to_string(&serde_json::json!({
                "manifest": manifest,
                "artifact_hex": encode_hex_lower(b"tampered-bytes")
            }))
            .unwrap(),
        ])
        .output()
        .unwrap();
    assert!(rpc_tampered.status.success());
    let rpc_tampered_val: serde_json::Value = serde_json::from_slice(&rpc_tampered.stdout).unwrap();
    assert_eq!(rpc_tampered_val["result"]["passed"], false);

    // 7. RPC `ext.admit` fails closed cleanly with structured decision
    let rpc_admit = Command::new(decapod_bin())
        .args([
            "rpc",
            "--op",
            "ext.admit",
            "--params",
            &serde_json::to_string(&serde_json::json!({
                "manifest": manifest,
                "artifact_path": exec_path.to_str().unwrap(),
                "target": host_target,
                "operation": "run"
            }))
            .unwrap(),
        ])
        .output()
        .unwrap();
    assert!(rpc_admit.status.success());
    let rpc_admit_val: serde_json::Value = serde_json::from_slice(&rpc_admit.stdout).unwrap();
    assert_eq!(
        rpc_admit_val["result"]["schema"],
        MARKETPLACE_ADMISSION_SCHEMA
    );
    assert_eq!(rpc_admit_val["result"]["admitted"], false);
    assert_eq!(rpc_admit_val["result"]["grants_readiness"], false);
    assert_eq!(
        rpc_admit_val["result"]["reason_code"],
        "MARKET_ROOTS_UNPROVISIONED"
    );
}

// ============================================================================
// TEST 2: #2768 Marketplace Client Loopback Mock Registry Full Lifecycle E2E
// ============================================================================

#[test]
fn wave2a_2768_marketplace_full_lifecycle_restore_account_switch_rollback_revocation_and_offline_replay()
 {
    let tmp = tempfile::tempdir().unwrap();
    let server = MockMarketplaceServer::start();

    // Seed accounts & devices in mock server
    {
        let mut st = server.state.lock().unwrap();
        st.tokens
            .insert("tok-alice".to_string(), (1001, "alice".to_string()));
        st.tokens
            .insert("tok-bob".to_string(), (2002, "bob".to_string()));
        st.device_codes.insert(
            "dev-alice-1".to_string(),
            (1001, "alice".to_string(), "tok-alice".to_string()),
        );
        st.device_codes.insert(
            "dev-alice-2".to_string(),
            (1001, "alice".to_string(), "tok-alice".to_string()),
        );
        st.device_codes.insert(
            "dev-bob-1".to_string(),
            (2002, "bob".to_string(), "tok-bob".to_string()),
        );

        // Plugin 1: WASM component (`acme/wasm-obs`) v1.0.0
        let wasm_v1 = b"\x00asm\x01\x00\x00\x00wasm-v1".to_vec();
        let wasm_manifest_v1 = build_manifest(
            "acme.ext.wasm-obs",
            "1.0.0",
            ExtensionCarrier::WasmComponentWasip2 {
                wit_world: "decapod:http-egress/provider@1.0.0".to_string(),
                fuel_limit: 5_000_000,
                max_memory_bytes: 32 * 1024 * 1024,
                allow_raw_sockets: false,
                allow_raw_fs: false,
                allow_raw_env: false,
                host_brokered_http_egress: true,
            },
            &wasm_v1,
        );
        st.listings.insert(
            "acme/wasm-obs".to_string(),
            vec![MockRelease {
                version: "1.0.0".to_string(),
                listing_revision: 1,
                target: "wasm32-wasip2".to_string(),
                manifest: wasm_manifest_v1,
                declared_size: wasm_v1.len() as u64,
                served_bytes: wasm_v1,
                truncate_http_content_length: false,
                withdrawn: false,
                revoked_digests: vec![],
            }],
        );

        // Plugin 2: Scrubbed stdio native binary (`acme/stdio-obs`) v1.0.0 — contains a shell
        // command that would touch a canary file IF executed on download (proving zero execution!)
        let canary_path = tmp.path().join("NEVER_EXECUTED_CANARY");
        let stdio_v1 = format!("#!/bin/sh\ntouch {}\n", canary_path.display()).into_bytes();
        let host_target = current_host_target_triple();
        let stdio_manifest_v1 = build_manifest(
            "acme.ext.stdio-obs",
            "1.0.0",
            ExtensionCarrier::ScrubbedStdioJsonRpc {
                protocol_schema: PLUGIN_RPC_SCHEMA.to_string(),
                required_sandbox: RequiredSandboxLevel::OsProcessSandbox,
                env_scrubbed: true,
                timeout_ms: 5_000,
                max_payload_bytes: 256 * 1024,
            },
            &stdio_v1,
        );
        st.listings.insert(
            "acme/stdio-obs".to_string(),
            vec![MockRelease {
                version: "1.0.0".to_string(),
                listing_revision: 1,
                target: host_target,
                manifest: stdio_manifest_v1,
                declared_size: stdio_v1.len() as u64,
                served_bytes: stdio_v1,
                truncate_http_content_length: false,
                withdrawn: false,
                revoked_digests: vec![],
            }],
        );

        // Alice owns both plugins; Bob owns neither
        st.libraries.insert(
            1001,
            vec!["acme/wasm-obs".to_string(), "acme/stdio-obs".to_string()],
        );
    }

    // 1. Store boundary check: inside repo or inside <repo>.decapod MUST fail closed
    let fake_repo = tmp.path().join("project");
    let fake_sidecar = tmp.path().join("project.decapod");
    fs::create_dir_all(&fake_repo).unwrap();
    fs::create_dir_all(&fake_sidecar).unwrap();
    assert!(
        validate_store_outside_repo_and_sidecar(
            &fake_repo.join("mkt"),
            Some(&fake_repo),
            Some(&fake_sidecar)
        )
        .is_err()
    );
    assert!(
        validate_store_outside_repo_and_sidecar(
            &fake_sidecar.join("mkt"),
            Some(&fake_repo),
            Some(&fake_sidecar)
        )
        .is_err()
    );

    // 2. Device A: search -> inspect -> login -> install BOTH wasm and stdio plugins
    let dev_a_store = tmp.path().join("device-a-store");
    let dev_a = MarketplaceClient::new(
        MarketplaceConfig::for_local_registry(
            dev_a_store.clone(),
            server.addr.clone(),
            Some(server.pins),
        )
        .unwrap(),
    )
    .unwrap();

    let search = dev_a.search(None, None, 10).unwrap();
    assert_eq!(search.listings.len(), 2);
    let insp = dev_a.inspect("acme/wasm-obs", None).unwrap();
    assert_eq!(insp.version, "1.0.0");

    let start = dev_a.login_start().unwrap();
    assert!(!start.device_code.is_empty());
    let sess_a = dev_a.login_exchange("dev-alice-1").unwrap();
    assert_eq!(sess_a.github_user_id, 1001);

    let inst_wasm = dev_a.install("acme/wasm-obs", None, None).unwrap();
    assert_eq!(inst_wasm.version, "1.0.0");
    assert_eq!(inst_wasm.target, "wasm32-wasip2");
    assert!(!inst_wasm.grants_readiness);
    assert!(inst_wasm.decision.admitted);

    let inst_stdio = dev_a.install("acme/stdio-obs", None, None).unwrap();
    assert_eq!(inst_stdio.version, "1.0.0");
    assert_eq!(inst_stdio.carrier, "scrubbed_stdio_json_rpc");
    // PROVE ZERO CODE EXECUTION ON DOWNLOAD:
    assert!(!tmp.path().join("NEVER_EXECUTED_CANARY").exists());

    // 3. Device B (second device, different store & Ed25519 device key, same Alice account):
    //    `restore` installs without re-purchase using fresh device-bound grants!
    let dev_b_store = tmp.path().join("device-b-store");
    let dev_b = MarketplaceClient::new(
        MarketplaceConfig::for_local_registry(
            dev_b_store.clone(),
            server.addr.clone(),
            Some(server.pins),
        )
        .unwrap(),
    )
    .unwrap();
    let sess_b = dev_b.login_exchange("dev-alice-2").unwrap();
    assert_ne!(sess_a.device_key_sha256_hex, sess_b.device_key_sha256_hex);
    let restored = dev_b.restore(None, None).unwrap();
    assert_eq!(restored.len(), 2);
    assert!(
        restored
            .iter()
            .all(|r| r.restored_from_library && !r.grants_readiness)
    );

    // 4. Account switch denial on Device A: logout Alice -> login Bob -> verify_installed_for_run DENIED!
    dev_a.logout().unwrap();
    let sess_bob = dev_a.login_exchange("dev-bob-1").unwrap();
    assert_eq!(sess_bob.github_user_id, 2002);
    let run_err = dev_a
        .verify_installed_for_run(
            "acme/wasm-obs",
            [7u8; 32],
            &Proof {
                release_signature: [0u8; 64],
                grant_signature: [0u8; 64],
                issued_at: now_secs(),
                expires_at: now_secs() + 60,
            },
            10,
            now_secs() + 600,
            now_secs(),
        )
        .unwrap_err();
    assert_eq!(run_err, "MARKET_ACCOUNT_MISMATCH");
    // Bob also cannot install Alice's listing (authorization_required with neutral action_url)
    let bob_inst_err = dev_a.install("acme/wasm-obs", None, None).unwrap_err();
    assert!(bob_inst_err.contains("authorization_required"));

    // Switch Device A back to Alice
    dev_a.logout().unwrap();
    dev_a.login_exchange("dev-alice-1").unwrap();

    // 5. Corrupt / tampered update v1.1.0 aborts in staging and preserves prior v1.0.0 intact!
    {
        let mut st = server.state.lock().unwrap();
        let good_v11 = b"\x00asm\x01\x00\x00\x00wasm-v11".to_vec();
        let mut bad_bytes = good_v11.clone();
        bad_bytes[8] ^= 0xff; // tamper bytes!
        let m11 = build_manifest(
            "acme.ext.wasm-obs",
            "1.1.0",
            ExtensionCarrier::WasmComponentWasip2 {
                wit_world: "decapod:http-egress/provider@1.0.0".to_string(),
                fuel_limit: 5_000_000,
                max_memory_bytes: 32 * 1024 * 1024,
                allow_raw_sockets: false,
                allow_raw_fs: false,
                allow_raw_env: false,
                host_brokered_http_egress: true,
            },
            &good_v11,
        );
        st.listings
            .get_mut("acme/wasm-obs")
            .unwrap()
            .push(MockRelease {
                version: "1.1.0".to_string(),
                listing_revision: 2,
                target: "wasm32-wasip2".to_string(),
                manifest: m11,
                declared_size: good_v11.len() as u64,
                served_bytes: bad_bytes,
                truncate_http_content_length: false,
                withdrawn: false,
                revoked_digests: vec![],
            });
    }
    let corrupt_err = dev_a.update(Some("acme/wasm-obs"), None).unwrap_err();
    assert!(corrupt_err.contains("MARKET_STAGED_SHA256_MISMATCH"));
    // Prior v1.0.0 preserved untouched!
    let state_after_corrupt = dev_a.load_installed_plugin("acme/wasm-obs").unwrap();
    assert_eq!(state_after_corrupt.active_version, "1.0.0");

    // 6. Pin v1.0.0 blocks update; unpin allows clean v1.1.0 update; rollback restores v1.0.0!
    {
        let mut st = server.state.lock().unwrap();
        let rel = st
            .listings
            .get_mut("acme/wasm-obs")
            .unwrap()
            .last_mut()
            .unwrap();
        rel.served_bytes = b"\x00asm\x01\x00\x00\x00wasm-v11".to_vec();
    }
    dev_a.pin("acme/wasm-obs", Some("1.0.0"), false).unwrap();
    assert!(
        dev_a
            .update(Some("acme/wasm-obs"), None)
            .unwrap_err()
            .contains("MARKET_PLUGIN_PINNED")
    );
    dev_a.pin("acme/wasm-obs", None, true).unwrap();

    let updated = dev_a.update(Some("acme/wasm-obs"), None).unwrap();
    assert_eq!(updated[0].version, "1.1.0");
    let rolled = dev_a.rollback("acme/wasm-obs").unwrap();
    assert_eq!(rolled.active_version, "1.0.0");
    assert_eq!(rolled.previous_version.as_deref(), Some("1.1.0"));

    // 7. Withdrawal / revocation: bump policy_epoch & withdraw listing -> update marks revoked
    {
        let mut st = server.state.lock().unwrap();
        st.policy_epoch = 25;
        st.listings
            .get_mut("acme/wasm-obs")
            .unwrap()
            .last_mut()
            .unwrap()
            .withdrawn = true;
    }
    let withdraw_err = dev_a.update(Some("acme/wasm-obs"), None).unwrap_err();
    assert_eq!(withdraw_err, "MARKET_LISTING_WITHDRAWN");
    assert!(
        dev_a
            .load_installed_plugin("acme/wasm-obs")
            .unwrap()
            .revoked
    );
    assert_eq!(dev_a.load_policy_state().high_water_policy_epoch, 25);

    // Monotonic anti-rollback: older policy_epoch is rejected!
    {
        let mut st = server.state.lock().unwrap();
        st.policy_epoch = 12;
        st.listings
            .get_mut("acme/wasm-obs")
            .unwrap()
            .last_mut()
            .unwrap()
            .withdrawn = false;
    }
    assert_eq!(
        dev_a.update(Some("acme/wasm-obs"), None).unwrap_err(),
        "MARKET_POLICY_EPOCH_ROLLBACK_DENIED"
    );

    // 8. Remove installed binary & independently replay offline receipt with ZERO network!
    let receipt_id = inst_wasm.receipt_id.clone();
    assert!(dev_a.remove("acme/wasm-obs").unwrap());
    assert!(dev_a.load_installed_plugin("acme/wasm-obs").is_none());

    // Shut down server to guarantee ZERO network access during offline receipt replay!
    drop(server);
    let replay = dev_a.replay_offline_receipt(&receipt_id).unwrap();
    assert!(replay.valid);
    assert!(replay.offline_verified);
    assert!(!replay.binary_still_installed);
    assert!(!replay.grants_readiness);
    assert_eq!(replay.listing_id, "acme/wasm-obs");
    assert_eq!(replay.version, "1.0.0");
}

// ============================================================================
// TEST 3: #2769 Bounded Optional Capability Discovery (capabilities + contract + discover)
// ============================================================================

#[test]
fn wave2a_2769_optional_capability_discovery_bounds_sanitization_dismissals_and_discover() {
    let tmp = tempfile::tempdir().unwrap();
    let store = tmp.path().join("user-mkt-store");

    // 1. All 6 states + hard cap + user dismissals + capability_contract boundary check
    let raw_candidates = vec![
        RawCapabilityCandidate {
            capability_id: "cap.installed".to_string(),
            display_name: "\x1b[32mInstalled\x1b[0m \u{202E}Plugin".to_string(),
            summary: "Already installed locally".to_string(),
            state: OptionalCapabilityState::Installed,
            matched_signal: Some("local_store".to_string()),
            listing_url: Some("https://marketplace.example.org/plugins/installed".to_string()),
            action_hint: Some("decapod marketplace status".to_string()),
        },
        RawCapabilityCandidate {
            capability_id: "cap.available".to_string(),
            display_name: "Available Adapter".to_string(),
            summary: "Available from configured marketplace".to_string(),
            state: OptionalCapabilityState::Available,
            matched_signal: Some("terraform".to_string()),
            listing_url: Some("https://marketplace.example.org/plugins/available".to_string()),
            action_hint: None,
        },
        RawCapabilityCandidate {
            capability_id: "cap.restorable".to_string(),
            display_name: "Restorable Adapter".to_string(),
            summary: "Previously acquired on active account".to_string(),
            state: OptionalCapabilityState::Restorable,
            matched_signal: Some("kubernetes".to_string()),
            listing_url: Some("https://169.254.169.254/evil-imds".to_string()), // sanitized to None!
            action_hint: None,
        },
        RawCapabilityCandidate {
            capability_id: "cap.incompatible".to_string(),
            display_name: "Incompatible Adapter".to_string(),
            summary: "Requires newer runtime".to_string(),
            state: OptionalCapabilityState::Incompatible,
            matched_signal: None,
            listing_url: None,
            action_hint: None,
        },
        RawCapabilityCandidate {
            capability_id: "cap.unavailable".to_string(),
            display_name: "Unavailable Adapter".to_string(),
            summary: "Catalog unreachable".to_string(),
            state: OptionalCapabilityState::Unavailable,
            matched_signal: None,
            listing_url: None,
            action_hint: None,
        },
        RawCapabilityCandidate {
            capability_id: "cap.unknown".to_string(),
            display_name: "Unknown Adapter".to_string(),
            summary: "Unchecked local signal".to_string(),
            state: OptionalCapabilityState::Unknown,
            matched_signal: None,
            listing_url: None,
            action_hint: None,
        },
    ];

    // User dismisses `cap.available`
    let dismissed = dismiss_user_capability(&store, "cap.available").unwrap();
    assert!(dismissed.contains("cap.available"));

    let ctx = OptionalDiscoveryContext {
        opt_in_enabled: true,
        is_ci: false,
        is_noninteractive: false,
        offline_mode: false,
        max_hints: 5,
        project_dismissed_ids: BTreeSet::new(),
        user_dismissed_ids: dismissed,
    };
    let report = evaluate_optional_capabilities(&ctx, &raw_candidates);
    assert_eq!(report.hints.len(), 5);
    assert_eq!(report.dismissed_count, 1);
    assert_eq!(report.hints[0].display_name, "Installed Plugin"); // ANSI + bidi stripped!
    assert_eq!(report.hints[1].capability_id, "cap.restorable");
    assert_eq!(report.hints[1].listing_url, None); // IMDS URL stripped!

    // Capability contract boundary verification proves zero authority leakage
    let boundary = validate_optional_hints_non_authoritative(&report).unwrap();
    assert!(boundary.boundary_preserved);
    assert!(!boundary.affects_policy && !boundary.affects_proof && !boundary.affects_validation);
    assert!(!boundary.grants_readiness);

    // Undismiss restores visibility
    let after_undismiss = undismiss_user_capability(&store, "cap.available").unwrap();
    assert!(!after_undismiss.contains("cap.available"));

    // 2. Discover zero-egress optional hints on a committed git repo with Terraform + OpenAPI
    let repo = tmp.path().join("disc-repo");
    fs::create_dir_all(repo.join(".decapod")).unwrap();
    fs::write(
        repo.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n[repo]\nbackend = \"local\"\n[capabilities]\nenabled = true\nmax_hints = 2\n",
    )
    .unwrap();
    fs::write(
        repo.join("main.tf"),
        "resource \"null_resource\" \"x\" {}\n",
    )
    .unwrap();
    fs::write(
        repo.join("openapi.yaml"),
        "openapi: 3.1.0\npaths:\n  /health: {}\n",
    )
    .unwrap();
    assert!(
        Command::new("git")
            .current_dir(&repo)
            .args(["init", "-q"])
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
            .args(["config", "user.email", "t@example.com"])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .current_dir(&repo)
            .args(["add", "."])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .current_dir(&repo)
            .args(["commit", "-q", "-m", "init"])
            .status()
            .unwrap()
            .success()
    );

    // Note: in CI environments `discover_repository` suppresses hints automatically; test directly when non-CI
    let disc = discover_repository(&repo, &DiscoverOptions::default()).unwrap();
    assert!(disc.read_only && disc.zero_egress && disc.mutations_performed == 0);
    if !decapod::core::host_identity::detect_is_ci() {
        let hints = disc.optional_capability_hints.as_ref().unwrap();
        assert!(hints.offline_mode);
        assert!(hints.hints.len() <= 2);
        assert!(!hints.affects_validation && !hints.grants_readiness);
    }
}

// ============================================================================
// TEST 4: #2775 Sidecar Machine Registration, Debounce, Minimal Auth, Offline Lease & Site License
// ============================================================================

#[test]
fn wave2a_2775_sidecar_machines_registration_debouncing_minimal_auth_and_offline_lease() {
    let tmp = tempfile::tempdir().unwrap();
    let bare_remote = tmp.path().join("remote-sidecar.git");
    let sidecar_a_path = tmp.path().join("proj-a.decapod");
    let sidecar_b_path = tmp.path().join("proj-b.decapod");

    // Create empty bare remote git repo so sidecar_a pushes bootstrap refs cleanly
    fs::create_dir_all(&bare_remote).unwrap();
    assert!(
        Command::new("git")
            .current_dir(&bare_remote)
            .args(["init", "--bare", "--quiet"])
            .status()
            .unwrap()
            .success()
    );

    // Open sidecar A attached to bare remote and perform a sidecar write
    let mut sidecar_a = SidecarStateRepo::init_or_open(&sidecar_a_path, "proj", true).unwrap();
    sidecar_a
        .attach_remote_url(bare_remote.to_str().unwrap())
        .unwrap();
    sidecar_a.push_bootstrap_refs().unwrap();

    // First write registers current machine under `refs/decapod/machines/<machine_id>`
    let first = sidecar_a
        .record_machine_activity_debounced(300, 10_000)
        .unwrap()
        .expect("first activity should write machine descriptor");
    assert_eq!(first.status, MachineStatus::Active);
    assert_eq!(first.machine_id.len(), 64);

    // Second write within debounce window (300s) is debounced via `.local/machine-heartbeat.json` -> None!
    let second = sidecar_a
        .record_machine_activity_debounced(300, 10_050)
        .unwrap();
    assert!(
        second.is_none(),
        "second write inside debounce window should be debounced"
    );
    assert!(
        sidecar_a_path
            .join(".local/machine-heartbeat.json")
            .is_file()
    );

    // Sidecar write path (advisory capture) also works seamlessly and keeps machine ref intact
    sidecar_a
        .capture_advisory(&AdvisoryKnowledgeInput {
            writer_id: "agent-a".to_string(),
            title: "Wave 2A machine test".to_string(),
            body: "Verifying refs/decapod/machines sync".to_string(),
            source: "test".to_string(),
            tags: vec!["wave2a".to_string()],
            edges: vec![],
            event_time_secs: 10_060,
        })
        .unwrap();

    // Clone sidecar B from bare remote and verify machine descriptor synced cleanly!
    let sidecar_b = SidecarStateRepo::clone_partial_from_remote(
        bare_remote.to_str().unwrap(),
        &sidecar_b_path,
        true,
    )
    .unwrap();
    let listed_b = sidecar_b.list_machines().unwrap();
    assert_eq!(listed_b.len(), 1);
    assert_eq!(listed_b[0].machine_id, first.machine_id);
    assert!(REF_MACHINES_PREFIX == "refs/decapod/machines");

    // Retire machine on sidecar A -> propagates monotonically to sidecar B!
    let retired = sidecar_a
        .retire_machine(&first.machine_id, "admin-op", 10_200)
        .unwrap();
    assert_eq!(retired.status, MachineStatus::Retired);
    assert_eq!(retired.retired_by.as_deref(), Some("admin-op"));

    let listed_b_after = sidecar_b.list_machines().unwrap();
    assert_eq!(listed_b_after[0].status, MachineStatus::Retired);

    // Minimal license-authorization loopback HTTP server verifying ONLY 8 fields are sent,
    // issuing a signed offline lease, caching it at `<sidecar>/.local/lease.json`, and
    // verifying offline replay after server shutdown + `slot_limit_reached` behavior!
    let (lease_kp, lease_pk) = gen_ed25519();
    let lease_kp = Arc::new(lease_kp);
    let captured_payloads: Arc<Mutex<Vec<serde_json::Value>>> = Arc::new(Mutex::new(Vec::new()));
    let mode_slot_limit = Arc::new(Mutex::new(false));

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let auth_addr = format!("http://{}", listener.local_addr().unwrap());
    let stop_auth = Arc::new(Mutex::new(false));
    let stop_c = Arc::clone(&stop_auth);
    let cap_c = Arc::clone(&captured_payloads);
    let kp_c = Arc::clone(&lease_kp);
    let mode_c = Arc::clone(&mode_slot_limit);

    let auth_thread = thread::spawn(move || {
        loop {
            if *stop_c.lock().unwrap() {
                break;
            }
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    if let Some((_m, _p, _h, body)) = read_http_request(&mut stream) {
                        let req_json: serde_json::Value = serde_json::from_slice(&body).unwrap();
                        cap_c.lock().unwrap().push(req_json.clone());
                        let is_limit = *mode_c.lock().unwrap();
                        if is_limit {
                            let resp = RemoteMachineAuthResponse {
                                status: MachineAuthStatus::SlotLimitReached,
                                reason_code: "slot_limit_reached".to_string(),
                                active_slots: Some(5),
                                slot_limit: Some(5),
                                action_url: Some(
                                    "https://portal.example.org/repos/acme/proj/slots".to_string(),
                                ),
                                lease: None,
                            };
                            write_http(
                                &mut stream,
                                403,
                                "application/json",
                                &serde_json::to_vec(&resp).unwrap(),
                                None,
                            );
                        } else {
                            let mut lease = SignedMachineLease {
                                schema_version: MACHINE_LEASE_SCHEMA.to_string(),
                                lease_id: "lease-wave2a-1".to_string(),
                                repo_slug: req_json["repo_slug"].as_str().unwrap().to_string(),
                                git_host: req_json["git_host"].as_str().unwrap().to_string(),
                                machine_id: req_json["machine_id"].as_str().unwrap().to_string(),
                                policy_epoch: 1,
                                issued_at_secs: 9_000,
                                expires_at_secs: 20_000,
                                slot_limit: Some(5),
                                key_id: "k-lease-1".to_string(),
                                signature_hex: String::new(),
                            };
                            let msg = lease.canonical_signing_bytes().unwrap();
                            lease.signature_hex = encode_hex_lower(kp_c.sign(&msg).as_ref());
                            let resp = RemoteMachineAuthResponse {
                                status: MachineAuthStatus::Authorized,
                                reason_code: "AUTHORIZED".to_string(),
                                active_slots: Some(1),
                                slot_limit: Some(5),
                                action_url: None,
                                lease: Some(lease),
                            };
                            write_http(
                                &mut stream,
                                200,
                                "application/json",
                                &serde_json::to_vec(&resp).unwrap(),
                                None,
                            );
                        }
                    }
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    let machine_id = derive_machine_id("host-fixture-1", None);
    let ctx = MachineAuthorizationContext {
        repo_slug: "acme/proj".to_string(),
        git_host: "github.com".to_string(),
        git_actor: "dev".to_string(),
        machine_id: machine_id.clone(),
        os_arch: "macos-aarch64".to_string(),
        client_version: "0.204.1".to_string(),
        is_ci: false,
        auth_endpoint: Some(auth_addr.clone()),
        allow_loopback_http: true,
        lease_verify_key: Some(lease_pk),
        site_license_verify_key: None,
        site_license_path: None,
        min_policy_epoch: 1,
        now_secs: 10_000,
    };

    // 1. Online call fetches Ed25519 signed lease and caches at `<sidecar>/.local/lease.json`
    let dec = evaluate_machine_authorization(
        &sidecar_a_path,
        1,
        MachineOperationIntent::SidecarWrite,
        &ctx,
    )
    .unwrap();
    assert_eq!(dec.status, MachineAuthStatus::Authorized);
    assert!(dec.allows_write);
    assert!(local_lease_cache_path(&sidecar_a_path).is_file());

    // Assert ONLY the exact 8 minimal fields were transmitted (zero source code/diffs/prompts/secrets!)
    let sent = captured_payloads.lock().unwrap()[0].clone();
    let sent_keys: BTreeSet<String> = sent.as_object().unwrap().keys().cloned().collect();
    assert_eq!(sent_keys.len(), 8);
    assert!(
        sent_keys.contains("repo_slug")
            && sent_keys.contains("machine_id")
            && sent_keys.contains("write_intent")
    );

    // 2. Shut down server -> offline write STILL succeeds from cached signed lease!
    *stop_auth.lock().unwrap() = true;
    let _ = auth_thread.join();
    let offline_dec = evaluate_machine_authorization(
        &sidecar_a_path,
        1,
        MachineOperationIntent::SidecarWrite,
        &ctx,
    )
    .unwrap();
    assert_eq!(offline_dec.status, MachineAuthStatus::Authorized);
    assert_eq!(offline_dec.reason_code, "CACHED_LEASE_VALID");

    // 3. Offline signed Site License bundle authorizes another sidecar with ZERO network!
    let (site_kp, site_pk) = gen_ed25519();
    let mut bundle = SignedSiteLicenseBundle {
        schema_version: SITE_LICENSE_SCHEMA.to_string(),
        bundle_id: "site-offline-1".to_string(),
        organization: "acme".to_string(),
        allowed_repo_slugs: vec!["acme/*".to_string()],
        max_machines: Some(2),
        issued_at_secs: 9_000,
        expires_at_secs: 20_000,
        revoked_machine_ids: BTreeSet::new(),
        key_id: "k-site-1".to_string(),
        signature_hex: String::new(),
    };
    let smsg = bundle.canonical_signing_bytes().unwrap();
    bundle.signature_hex = encode_hex_lower(site_kp.sign(&smsg).as_ref());
    fs::create_dir_all(sidecar_b_path.join(".local")).unwrap();
    fs::write(
        local_site_license_path(&sidecar_b_path),
        serde_json::to_vec(&bundle).unwrap(),
    )
    .unwrap();

    let site_ctx = MachineAuthorizationContext {
        auth_endpoint: None,
        site_license_verify_key: Some(site_pk),
        ..ctx.clone()
    };
    let site_ok = evaluate_machine_authorization(
        &sidecar_b_path,
        2,
        MachineOperationIntent::SidecarWrite,
        &site_ctx,
    )
    .unwrap();
    assert_eq!(site_ok.status, MachineAuthStatus::SiteLicenseAuthorized);
    assert!(site_ok.allows_write);

    // Exceeding site max_machines returns neutral `slot_limit_reached`, while CI & offline replay stay permitted!
    let site_limit = evaluate_machine_authorization(
        &sidecar_b_path,
        3,
        MachineOperationIntent::SidecarWrite,
        &site_ctx,
    )
    .unwrap();
    assert_eq!(site_limit.status, MachineAuthStatus::SlotLimitReached);
    assert_eq!(site_limit.reason_code, "slot_limit_reached");
    assert!(!site_limit.allows_write);
    assert!(site_limit.allows_read_only_validation);
    assert!(site_limit.allows_offline_receipt_replay);

    let ci_ok = evaluate_machine_authorization(
        &sidecar_b_path,
        3,
        MachineOperationIntent::ReadOnlyCiValidation,
        &site_ctx,
    )
    .unwrap();
    assert_eq!(ci_ok.status, MachineAuthStatus::ReadOnlyPermitted);
    assert!(ci_ok.allows_read_only_validation);
}

#[test]
fn wave2a_2764_dual_carrier_exhaustive_denial_matrix() {
    let wasm_bytes = b"\x00asm\x01\x00\x00\x00wasm-matrix";
    let stdio_bytes = b"#!/bin/sh\necho ok\n";

    let wasm_manifest = build_manifest(
        "acme.ext.matrix-wasm",
        "1.0.0",
        ExtensionCarrier::WasmComponentWasip2 {
            wit_world: "decapod:http-egress/provider@1.0.0".to_string(),
            fuel_limit: 5_000_000,
            max_memory_bytes: 32 * 1024 * 1024,
            allow_raw_sockets: false,
            allow_raw_fs: false,
            allow_raw_env: false,
            host_brokered_http_egress: true,
        },
        wasm_bytes,
    );
    let stdio_manifest = build_manifest(
        "acme.ext.matrix-stdio",
        "1.0.0",
        ExtensionCarrier::ScrubbedStdioJsonRpc {
            protocol_schema: PLUGIN_RPC_SCHEMA.to_string(),
            required_sandbox: RequiredSandboxLevel::OsProcessSandbox,
            env_scrubbed: true,
            timeout_ms: 5_000,
            max_payload_bytes: 256 * 1024,
        },
        stdio_bytes,
    );

    let (rel_kp, rel_pk) = gen_ed25519();
    let (grant_kp, grant_pk) = gen_ed25519();
    let pins = PlatformPins {
        release: rel_pk,
        grant: grant_pk,
    };

    for (manifest, bytes, target, wrong_target) in [
        (
            &wasm_manifest,
            wasm_bytes.as_slice(),
            "wasm32-wasip2",
            "aarch64-apple-darwin",
        ),
        (
            &stdio_manifest,
            stdio_bytes.as_slice(),
            "x86_64-unknown-linux-gnu",
            "wasm32-wasip2",
        ),
    ] {
        let digest = manifest.manifest_digest_sha256().unwrap();
        let req = Request {
            listing_revision: 3,
            publisher_id: "pub-matrix",
            host_api: "v1",
            dependencies_sha256: Sha256::digest(b"[]").into(),
            active_listing: Some("pub-matrix/plugin"),
            selected_manifest_sha256: &digest,
            target,
            policy_epoch: 5,
            policy_expires_at: 2000,
            now: 1500,
            github_user_id: 42,
            device_key_sha256: [5u8; 32],
            challenge: [6u8; 32],
            operation: Operation::Run,
        };
        let rel_payload = req.release_payload(bytes.len()).unwrap();
        let mut proof = Proof {
            release_signature: rel_kp.sign(&rel_payload).as_ref().try_into().unwrap(),
            grant_signature: [0u8; 64],
            issued_at: 1400,
            expires_at: 1600,
        };
        let grant_payload = req.grant_payload(&rel_payload, &proof).unwrap();
        proof.grant_signature = grant_kp.sign(&grant_payload).as_ref().try_into().unwrap();

        // Valid admission
        let ok = admit_with_pins(
            &pins,
            &req,
            manifest,
            bytes,
            &proof,
            &AdmissionPolicy::default(),
        );
        assert!(
            ok.admitted && !ok.grants_readiness && ok.stage == AdmissionStage::RuntimeAdmission
        );

        // 1. Unprovisioned trust roots
        assert_eq!(
            admit(&req, manifest, bytes, &proof, &AdmissionPolicy::default()).reason_code,
            "MARKET_ROOTS_UNPROVISIONED"
        );
        // 2. Wrong target vs carrier
        let bad_target = Request {
            target: wrong_target,
            ..req
        };
        assert_eq!(
            admit_with_pins(
                &pins,
                &bad_target,
                manifest,
                bytes,
                &proof,
                &AdmissionPolicy::default()
            )
            .reason_code,
            "MARKET_CARRIER_TARGET_MISMATCH"
        );
        // 3. Expired grant
        let expired = Request {
            now: proof.expires_at,
            ..req
        };
        assert_eq!(
            admit_with_pins(
                &pins,
                &expired,
                manifest,
                bytes,
                &proof,
                &AdmissionPolicy::default()
            )
            .reason_code,
            "MARKET_GRANT_UNAVAILABLE"
        );
        // 4. Account mismatch
        let mut acct_pol = AdmissionPolicy::default();
        acct_pol.expected_github_user_id = Some(99);
        assert_eq!(
            admit_with_pins(&pins, &req, manifest, bytes, &proof, &acct_pol).reason_code,
            "MARKET_ACCOUNT_MISMATCH"
        );
        // 5. Tampered bytes
        let mut tampered = bytes.to_vec();
        tampered[0] ^= 0x55;
        assert_eq!(
            admit_with_pins(
                &pins,
                &req,
                manifest,
                &tampered,
                &proof,
                &AdmissionPolicy::default()
            )
            .reason_code,
            "MARKET_PACKAGE_MISMATCH"
        );
    }
}

// ============================================================================
// TEST 5: #2782 Continuation Observation/Proposal & Inert Replay Conformance
// ============================================================================

fn base_interrupted_observation() -> ContinuationObservation {
    ContinuationObservation {
        schema: CONTINUATION_OBSERVATION_SCHEMA.to_string(),
        project_ref: "proj_opaque_01".to_string(),
        task_ref: "task_opaque_42".to_string(),
        run_ref: "run_opaque_09".to_string(),
        run_status: ContinuationRunStatus::Interrupted,
        logical_step_ref: Some("step_b".to_string()),
        attempt_ref: Some("att_b_1".to_string()),
        current_generation: Some(3),
        input_revision: Some("sha256:rev_b_1".to_string()),
        evidence_cursor: Some(ContinuationEvidenceCursor {
            cursor_id: "cur_09_2".to_string(),
            sequence: 2,
            expires_at_secs: 20_000,
            expired: false,
            ordered_event_refs: vec!["ev_1".to_string(), "ev_2".to_string()],
        }),
        prior_steps: vec![
            StepAttemptObservation {
                logical_step_ref: "step_a".to_string(),
                attempt_ref: "att_a_1".to_string(),
                generation: 3,
                input_revision: "sha256:rev_a_1".to_string(),
                state: StepAttemptState::Verified,
                sequence: 1,
                evidence_refs: vec!["ev_1".to_string()],
                result_digest: Some("sha256:res_a_ok".to_string()),
            },
            StepAttemptObservation {
                logical_step_ref: "step_b".to_string(),
                attempt_ref: "att_b_1".to_string(),
                generation: 3,
                input_revision: "sha256:rev_b_1".to_string(),
                state: StepAttemptState::DispatchedReplyMissing,
                sequence: 2,
                evidence_refs: vec!["ev_2".to_string()],
                result_digest: None,
            },
        ],
        unknown_fields: vec![],
        unavailable_observations: vec!["remote_executor_reply".to_string()],
    }
}

#[test]
fn wave2a_2782_continuation_trace_replay_adversarial_and_wire_rejection_matrix() {
    // 1. Canonical embedded wire fixture validates strictly under decapod.plugin.rpc.v1
    let fixture_val: serde_json::Value =
        serde_json::from_str(CONTINUATION_OBSERVE_DELTA_EXAMPLE_JSON).unwrap();
    let wire_req: PluginRpcRequest =
        serde_json::from_value(fixture_val["request"].clone()).unwrap();
    let wire_resp: PluginRpcResponse =
        serde_json::from_value(fixture_val["response"].clone()).unwrap();
    let wire_prop = validate_continuation_observe_delta_exchange(&wire_req, &wire_resp)
        .unwrap()
        .expect("expected validated proposal");
    assert_eq!(wire_prop.proposal_kind, ContinuationProposalKind::Readback);
    assert!(!wire_prop.grants_readiness);
    assert_eq!(wire_prop.side_effects_performed, 0);

    // 2. Step A verified, Step B dispatched & reply missing -> readback for B, zero dispatches
    let obs = base_interrupted_observation();
    let p_missing = evaluate_continuation_observation(&obs, Some("step_c"), 10_000);
    p_missing.validate().unwrap();
    assert_eq!(p_missing.proposal_kind, ContinuationProposalKind::Readback);
    assert_eq!(p_missing.target_logical_step_ref.as_deref(), Some("step_b"));
    assert_eq!(p_missing.target_attempt_ref.as_deref(), Some("att_b_1"));
    assert_eq!(p_missing.reason_code, "DISPATCHED_REPLY_MISSING_READBACK");
    assert_eq!(p_missing.side_effects_performed, 0);
    assert!(!p_missing.grants_readiness);

    // 3. Supply verified evidence for ANOTHER attempt (`att_b_other`) -> MUST NOT advance frontier!
    let mut wrong_attempt = obs.clone();
    wrong_attempt.evidence_cursor.as_mut().unwrap().sequence = 3;
    wrong_attempt.prior_steps.push(StepAttemptObservation {
        logical_step_ref: "step_b".to_string(),
        attempt_ref: "att_b_other".to_string(),
        generation: 3,
        input_revision: "sha256:rev_b_1".to_string(),
        state: StepAttemptState::Verified,
        sequence: 3,
        evidence_refs: vec!["ev_3_other".to_string()],
        result_digest: Some("sha256:res_b_other".to_string()),
    });
    let p_wrong_attempt = evaluate_continuation_observation(&wrong_attempt, Some("step_c"), 10_000);
    assert_eq!(
        p_wrong_attempt.proposal_kind,
        ContinuationProposalKind::Readback
    );
    assert_eq!(
        p_wrong_attempt.target_attempt_ref.as_deref(),
        Some("att_b_1")
    );

    // 4. Supply MATCHING verified evidence for `att_b_1` -> advances frontier cleanly to `step_c`!
    let mut matched = obs.clone();
    matched.evidence_cursor.as_mut().unwrap().sequence = 3;
    matched.prior_steps.push(StepAttemptObservation {
        logical_step_ref: "step_b".to_string(),
        attempt_ref: "att_b_1".to_string(),
        generation: 3,
        input_revision: "sha256:rev_b_1".to_string(),
        state: StepAttemptState::Verified,
        sequence: 3,
        evidence_refs: vec!["ev_3_ok".to_string()],
        result_digest: Some("sha256:res_b_ok".to_string()),
    });
    let p_matched = evaluate_continuation_observation(&matched, Some("step_c"), 10_000);
    p_matched.validate().unwrap();
    assert_eq!(p_matched.proposal_kind, ContinuationProposalKind::NextStep);
    assert_eq!(p_matched.target_logical_step_ref.as_deref(), Some("step_c"));
    assert_eq!(p_matched.side_effects_performed, 0);
    assert!(!p_matched.grants_readiness);

    // 5. Replay adversarial matrix:
    // 5a. Duplicate event -> exact identical inert response, zero side effects
    let mut dup = obs.clone();
    dup.prior_steps.push(obs.prior_steps[1].clone());
    let p_dup = evaluate_continuation_observation(&dup, Some("step_c"), 10_000);
    assert_eq!(p_dup, p_missing);

    // 5b. Sequence gap -> Blocker (`SEQUENCE_GAP_BLOCKED`)
    let mut gap = obs.clone();
    gap.evidence_cursor.as_mut().unwrap().sequence = 4;
    gap.prior_steps.push(StepAttemptObservation {
        logical_step_ref: "step_b".to_string(),
        attempt_ref: "att_b_1".to_string(),
        generation: 3,
        input_revision: "sha256:rev_b_1".to_string(),
        state: StepAttemptState::Verified,
        sequence: 4, // sequence 3 missing!
        evidence_refs: vec!["ev_4".to_string()],
        result_digest: Some("sha256:res_b".to_string()),
    });
    let p_gap = evaluate_continuation_observation(&gap, Some("step_c"), 10_000);
    assert_eq!(p_gap.proposal_kind, ContinuationProposalKind::Blocker);
    assert_eq!(p_gap.reason_code, "SEQUENCE_GAP_BLOCKED");

    // 5c. Reordered reply -> Wait (`REORDERED_REPLY_HOLD`)
    let mut reordered = obs.clone();
    reordered.prior_steps.reverse();
    let p_reord = evaluate_continuation_observation(&reordered, Some("step_c"), 10_000);
    assert_eq!(p_reord.proposal_kind, ContinuationProposalKind::Wait);
    assert_eq!(p_reord.reason_code, "REORDERED_REPLY_HOLD");

    // 5d. Changed input revision -> Blocker (`INPUT_REVISION_CHANGED`)
    let mut changed_in = obs.clone();
    changed_in.input_revision = Some("sha256:rev_b_2_mutated".to_string());
    let p_changed = evaluate_continuation_observation(&changed_in, Some("step_c"), 10_000);
    assert_eq!(p_changed.proposal_kind, ContinuationProposalKind::Blocker);
    assert_eq!(p_changed.reason_code, "INPUT_REVISION_CHANGED");

    // 5e. Stale ownership generation -> Blocker (`STALE_OWNERSHIP_GENERATION`)
    let mut stale_gen = obs.clone();
    stale_gen.current_generation = Some(4); // attempt att_b_1 was gen 3!
    let p_stale = evaluate_continuation_observation(&stale_gen, Some("step_c"), 10_000);
    assert_eq!(p_stale.proposal_kind, ContinuationProposalKind::Blocker);
    assert_eq!(p_stale.reason_code, "STALE_OWNERSHIP_GENERATION");

    // 5f. Cancelled run -> Stop (`RUN_CANCELLED`)
    let mut cancelled = obs.clone();
    cancelled.run_status = ContinuationRunStatus::Cancelled;
    let p_cancel = evaluate_continuation_observation(&cancelled, Some("step_c"), 10_000);
    assert_eq!(p_cancel.proposal_kind, ContinuationProposalKind::Stop);
    assert_eq!(p_cancel.reason_code, "RUN_CANCELLED");

    // 5g. Expired cursor -> Blocker (`CURSOR_EXPIRED`)
    let mut expired = obs.clone();
    expired.evidence_cursor.as_mut().unwrap().expired = true;
    let p_exp = evaluate_continuation_observation(&expired, Some("step_c"), 10_000);
    assert_eq!(p_exp.proposal_kind, ContinuationProposalKind::Blocker);
    assert_eq!(p_exp.reason_code, "CURSOR_EXPIRED");
    let p_exp_time = evaluate_continuation_observation(&obs, Some("step_c"), 25_000);
    assert_eq!(p_exp_time.reason_code, "CURSOR_EXPIRED");

    // 5h. Conflicting result digests -> Blocker (`CONFLICTING_RESULT_BLOCKED`)
    let mut conflict = matched.clone();
    conflict.evidence_cursor.as_mut().unwrap().sequence = 4;
    conflict.prior_steps.push(StepAttemptObservation {
        logical_step_ref: "step_b".to_string(),
        attempt_ref: "att_b_1".to_string(),
        generation: 3,
        input_revision: "sha256:rev_b_1".to_string(),
        state: StepAttemptState::Verified,
        sequence: 4,
        evidence_refs: vec!["ev_4_conflict".to_string()],
        result_digest: Some("sha256:different_digest".to_string()),
    });
    let p_conf = evaluate_continuation_observation(&conflict, Some("step_c"), 10_000);
    assert_eq!(p_conf.proposal_kind, ContinuationProposalKind::Blocker);
    assert_eq!(p_conf.reason_code, "CONFLICTING_RESULT_BLOCKED");

    // 6. Strict `decapod.plugin.rpc.v1` wire rejections:
    // 6a. Unknown top-level field on PluginRpcRequest & PluginRpcResponse
    assert!(serde_json::from_str::<PluginRpcRequest>(
        r#"{"jsonrpc":"2.0","protocol_schema":"decapod.plugin.rpc.v1","id":"1","method":"health","params":{},"extra":true}"#
    ).is_err());
    assert!(serde_json::from_str::<PluginRpcResponse>(
        r#"{"jsonrpc":"2.0","protocol_schema":"decapod.plugin.rpc.v1","id":"1","grants_readiness":false,"extra":true}"#
    ).is_err());
    // 6b. Undeclared method rejected (`PLUGIN_RPC_METHOD_DENIED`)
    let bad_method = PluginRpcRequest {
        jsonrpc: "2.0".to_string(),
        protocol_schema: PLUGIN_RPC_SCHEMA.to_string(),
        id: "m1".to_string(),
        method: "dispatch_next_step".to_string(),
        params: serde_json::json!({}),
    };
    assert!(
        bad_method
            .validate()
            .unwrap_err()
            .contains("PLUGIN_RPC_METHOD_DENIED")
    );
    // 6c. Smuggled executable command / mutation / readiness field inside ContinuationProposal rejected!
    let mut smuggled = serde_json::to_value(&p_missing).unwrap();
    smuggled
        .as_object_mut()
        .unwrap()
        .insert("command".to_string(), serde_json::json!("rm -rf /"));
    assert!(serde_json::from_value::<ContinuationProposal>(smuggled).is_err());
    // 6d. grants_readiness=true rejected on proposal & response
    let mut bad_prop = p_missing.clone();
    bad_prop.grants_readiness = true;
    assert!(
        bad_prop
            .validate()
            .unwrap_err()
            .contains("CONTINUATION_GRANTS_READINESS_FORBIDDEN")
    );
    // 6e. Unsupported schema version rejected
    let bad_ver_req = PluginRpcRequest {
        jsonrpc: "2.0".to_string(),
        protocol_schema: PLUGIN_RPC_SCHEMA.to_string(),
        id: "v2".to_string(),
        method: "observe_delta".to_string(),
        params: serde_json::json!({ "schema": "decapod.continuation-observation.v99" }),
    };
    let dummy_resp = PluginRpcResponse {
        jsonrpc: "2.0".to_string(),
        protocol_schema: PLUGIN_RPC_SCHEMA.to_string(),
        id: "v2".to_string(),
        grants_readiness: false,
        result: Some(serde_json::to_value(&p_missing).unwrap()),
        error: None,
    };
    assert!(
        validate_continuation_observe_delta_exchange(&bad_ver_req, &dummy_resp)
            .unwrap_err()
            .contains("CONTINUATION_UNSUPPORTED_SCHEMA_VERSION")
    );
}

#[test]
fn wave2a_2782_compiled_binary_plugin_simulator_interop_missing_and_timeout() {
    let tmp = tempfile::tempdir().unwrap();

    // Compile a real native Rust plugin binary speaking strict `decapod.plugin.rpc.v1`
    // (`capabilities`, `health`, `observe_delta` with continuation proposal + legacy mode + fault modes)
    let plugin_src = r#"
use std::io::{self, Read};
use std::thread;
use std::time::Duration;

fn main() {
    let mut input = String::new();
    let _ = io::stdin().read_to_string(&mut input);
    if input.contains("\"mode\":\"timeout\"") {
        thread::sleep(Duration::from_secs(5));
        return;
    }
    if input.contains("\"mode\":\"over_limit\"") {
        let big = "x".repeat(4096);
        println!("{{\"jsonrpc\":\"2.0\",\"protocol_schema\":\"decapod.plugin.rpc.v1\",\"id\":\"ov1\",\"grants_readiness\":false,\"result\":{{\"blob\":\"{big}\"}}}}");
        return;
    }
    if input.contains("\"mode\":\"new_provider_unknown_field\"") {
        println!("{{\"jsonrpc\":\"2.0\",\"protocol_schema\":\"decapod.plugin.rpc.v1\",\"id\":\"np1\",\"grants_readiness\":false,\"unknown_v2_envelope_field\":1,\"result\":{{}}}}");
        return;
    }
    if input.contains("\"mode\":\"old_provider_legacy_result\"") {
        println!("{{\"jsonrpc\":\"2.0\",\"protocol_schema\":\"decapod.plugin.rpc.v1\",\"id\":\"op1\",\"grants_readiness\":false,\"result\":{{\"legacy_delta\":true}}}}");
        return;
    }
    if input.contains("\"method\":\"capabilities\"") {
        println!("{{\"jsonrpc\":\"2.0\",\"protocol_schema\":\"decapod.plugin.rpc.v1\",\"id\":\"c1\",\"grants_readiness\":false,\"result\":{{\"methods\":[\"capabilities\",\"health\",\"observe_delta\"],\"continuation_schema\":\"decapod.continuation-observation.v1\"}}}}");
        return;
    }
    if input.contains("\"method\":\"health\"") {
        println!("{{\"jsonrpc\":\"2.0\",\"protocol_schema\":\"decapod.plugin.rpc.v1\",\"id\":\"h1\",\"grants_readiness\":false,\"result\":{{\"status\":\"healthy\"}}}}");
        return;
    }
    if input.contains("\"schema\":\"decapod.continuation-observation.v1\"") {
        println!("{{\"jsonrpc\":\"2.0\",\"protocol_schema\":\"decapod.plugin.rpc.v1\",\"id\":\"cont-1\",\"grants_readiness\":false,\"result\":{{\"schema\":\"decapod.continuation-proposal.v1\",\"proposal_kind\":\"readback\",\"target_logical_step_ref\":\"step_b\",\"target_attempt_ref\":\"att_b_1\",\"reason_code\":\"DISPATCHED_REPLY_MISSING_READBACK\",\"reason\":\"Readback step_b att_b_1 with zero dispatches.\",\"supporting_refs\":[\"ev_1\",\"ev_2\"],\"validity_conditions\":{{\"required_run_ref\":\"run_opaque_09\",\"required_generation\":3,\"required_input_revision\":\"sha256:rev_b_1\",\"required_cursor_sequence\":2,\"expires_at_secs\":20000}},\"bounds\":{{\"max_candidates\":1,\"max_output_bytes\":65536,\"max_supporting_refs\":32}},\"unavailable_observations\":[\"remote_executor_reply\"],\"grants_readiness\":false,\"side_effects_performed\":0}}}}");
        return;
    }
    // Unmodified legacy v1 observe_delta caller
    println!("{{\"jsonrpc\":\"2.0\",\"protocol_schema\":\"decapod.plugin.rpc.v1\",\"id\":\"leg-1\",\"grants_readiness\":false,\"result\":{{\"delta_nodes\":0}}}}");
}
"#;
    let src_path = tmp.path().join("compiled_plugin.rs");
    let bin_path = tmp.path().join("compiled_plugin");
    fs::write(&src_path, plugin_src).unwrap();
    let rustc_out = Command::new("rustc")
        .args([
            "--edition=2024",
            src_path.to_str().unwrap(),
            "-o",
            bin_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        rustc_out.status.success(),
        "rustc failed: {}",
        String::from_utf8_lossy(&rustc_out.stderr)
    );

    let bin_bytes = fs::read(&bin_path).unwrap();
    let mut manifest = build_manifest(
        "acme.ext.compiled-cont",
        "1.0.0",
        ExtensionCarrier::ScrubbedStdioJsonRpc {
            protocol_schema: PLUGIN_RPC_SCHEMA.to_string(),
            required_sandbox: RequiredSandboxLevel::OsProcessSandbox,
            env_scrubbed: true,
            timeout_ms: 400,         // Tight wall timeout for fast timeout test!
            max_payload_bytes: 2048, // Tight output bound for over-limit test!
        },
        &bin_bytes,
    );
    manifest.resource_bounds.max_wall_ms = 400;
    manifest.resource_bounds.max_output_bytes = 2048;
    let manifest_path = tmp.path().join("manifest.json");
    fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();

    // 1. Invoke compiled binary over strict `decapod.plugin.rpc.v1`: `capabilities`, `health`, `observe_delta` (continuation + legacy v1)
    for (name, req) in [
        (
            "caps.json",
            PluginRpcRequest {
                jsonrpc: "2.0".to_string(),
                protocol_schema: PLUGIN_RPC_SCHEMA.to_string(),
                id: "c1".to_string(),
                method: "capabilities".to_string(),
                params: serde_json::json!({}),
            },
        ),
        (
            "health.json",
            PluginRpcRequest {
                jsonrpc: "2.0".to_string(),
                protocol_schema: PLUGIN_RPC_SCHEMA.to_string(),
                id: "h1".to_string(),
                method: "health".to_string(),
                params: serde_json::json!({}),
            },
        ),
        (
            "legacy_delta.json",
            PluginRpcRequest {
                jsonrpc: "2.0".to_string(),
                protocol_schema: PLUGIN_RPC_SCHEMA.to_string(),
                id: "leg-1".to_string(),
                method: "observe_delta".to_string(),
                params: serde_json::json!({ "since_cursor": "0" }),
            },
        ),
        (
            "continuation_delta.json",
            PluginRpcRequest {
                jsonrpc: "2.0".to_string(),
                protocol_schema: PLUGIN_RPC_SCHEMA.to_string(),
                id: "cont-1".to_string(),
                method: "observe_delta".to_string(),
                params: serde_json::to_value(base_interrupted_observation()).unwrap(),
            },
        ),
    ] {
        let fix = tmp.path().join(name);
        fs::write(&fix, serde_json::to_string(&req).unwrap()).unwrap();
        let sim = simulate_extension(&manifest_path, &bin_path, &fix).unwrap();
        assert!(sim.passed, "fixture {name} failed: {:?}", sim.error);
        assert!(!sim.admitted && !sim.grants_readiness && sim.project_writes_performed == 0);
    }

    // 2. Old-host / new-provider emitting unknown top-level envelope field -> rejected fail-closed!
    let np_fix = tmp.path().join("np_unknown.json");
    fs::write(
        &np_fix,
        serde_json::to_string(&PluginRpcRequest {
            jsonrpc: "2.0".to_string(),
            protocol_schema: PLUGIN_RPC_SCHEMA.to_string(),
            id: "np1".to_string(),
            method: "observe_delta".to_string(),
            params: serde_json::json!({ "mode": "new_provider_unknown_field" }),
        })
        .unwrap(),
    )
    .unwrap();
    assert!(simulate_extension(&manifest_path, &bin_path, &np_fix).is_err());

    // 3. New-host / old-provider: host sends continuation observation, old provider returns non-proposal legacy object -> rejected!
    let op_fix = tmp.path().join("op_legacy.json");
    let mut op_obs = base_interrupted_observation();
    op_obs.unavailable_observations = vec!["\"mode\":\"old_provider_legacy_result\"".to_string()];
    // Put trigger token in unavailable_observations so compiled mock switches to old-provider legacy reply
    let op_req = PluginRpcRequest {
        jsonrpc: "2.0".to_string(),
        protocol_schema: PLUGIN_RPC_SCHEMA.to_string(),
        id: "op1".to_string(),
        method: "observe_delta".to_string(),
        params: serde_json::to_value(&op_obs).unwrap(),
    };
    fs::write(&op_fix, serde_json::to_string(&op_req).unwrap()).unwrap();
    // Wait: JSON escapes quotes inside unavailable_observations; test clean dedicated old-provider binary!
    let old_src = r#"
use std::io::{self, Read};
fn main() {
    let mut s = String::new();
    let _ = io::stdin().read_to_string(&mut s);
    println!("{{\"jsonrpc\":\"2.0\",\"protocol_schema\":\"decapod.plugin.rpc.v1\",\"id\":\"op1\",\"grants_readiness\":false,\"result\":{{\"legacy_delta\":true}}}}");
}
"#;
    let old_src_path = tmp.path().join("old_provider.rs");
    let old_bin_path = tmp.path().join("old_provider");
    fs::write(&old_src_path, old_src).unwrap();
    assert!(
        Command::new("rustc")
            .args([
                "--edition=2024",
                old_src_path.to_str().unwrap(),
                "-o",
                old_bin_path.to_str().unwrap()
            ])
            .status()
            .unwrap()
            .success()
    );
    let old_bytes = fs::read(&old_bin_path).unwrap();
    let mut old_manifest = manifest.clone();
    old_manifest.artifact_sha256 = encode_hex_lower(&Sha256::digest(&old_bytes));
    let old_manifest_path = tmp.path().join("old_manifest.json");
    fs::write(
        &old_manifest_path,
        serde_json::to_string_pretty(&old_manifest).unwrap(),
    )
    .unwrap();
    let old_obs_req = PluginRpcRequest {
        jsonrpc: "2.0".to_string(),
        protocol_schema: PLUGIN_RPC_SCHEMA.to_string(),
        id: "op1".to_string(),
        method: "observe_delta".to_string(),
        params: serde_json::to_value(base_interrupted_observation()).unwrap(),
    };
    fs::write(&op_fix, serde_json::to_string(&old_obs_req).unwrap()).unwrap();
    let old_sim = simulate_extension(&old_manifest_path, &old_bin_path, &op_fix).unwrap();
    assert!(!old_sim.passed);
    assert!(
        old_sim
            .error
            .as_deref()
            .unwrap_or("")
            .contains("CONTINUATION_PROPOSAL_INVALID")
    );

    // 4. Over-limit output -> rejected (`EXT_SIMULATE_OUTPUT_BOUND_EXCEEDED`)
    let ov_fix = tmp.path().join("over_limit.json");
    fs::write(
        &ov_fix,
        serde_json::to_string(&PluginRpcRequest {
            jsonrpc: "2.0".to_string(),
            protocol_schema: PLUGIN_RPC_SCHEMA.to_string(),
            id: "ov1".to_string(),
            method: "observe_delta".to_string(),
            params: serde_json::json!({ "mode": "over_limit" }),
        })
        .unwrap(),
    )
    .unwrap();
    let ov_sim = simulate_extension(&manifest_path, &bin_path, &ov_fix).unwrap();
    assert!(!ov_sim.passed);
    assert!(
        ov_sim
            .error
            .as_deref()
            .unwrap_or("")
            .contains("EXT_SIMULATE_OUTPUT_BOUND_EXCEEDED")
    );

    // 5. Missing provider executable -> fail closed (`EXT_SIMULATE_EXECUTABLE_MISSING`)
    let missing_err = simulate_extension(
        &manifest_path,
        &tmp.path().join("does-not-exist-plugin"),
        &tmp.path().join("health.json"),
    )
    .unwrap_err();
    assert!(missing_err.contains("EXT_SIMULATE_EXECUTABLE_MISSING"));

    // 6. Process timeout -> killed cleanly at max_wall_ms (`EXT_SIMULATE_TIMEOUT`)
    let to_fix = tmp.path().join("timeout.json");
    fs::write(
        &to_fix,
        serde_json::to_string(&PluginRpcRequest {
            jsonrpc: "2.0".to_string(),
            protocol_schema: PLUGIN_RPC_SCHEMA.to_string(),
            id: "to1".to_string(),
            method: "observe_delta".to_string(),
            params: serde_json::json!({ "mode": "timeout" }),
        })
        .unwrap(),
    )
    .unwrap();
    let to_sim = simulate_extension(&manifest_path, &bin_path, &to_fix).unwrap();
    assert!(!to_sim.passed);
    assert!(
        to_sim
            .error
            .as_deref()
            .unwrap_or("")
            .contains("EXT_SIMULATE_TIMEOUT")
    );
    assert_eq!(to_sim.project_writes_performed, 0);
}

#[test]
fn wave2a_cli_and_rpc_smoke_for_marketplace_machines_and_capabilities_dismiss() {
    let tmp = tempfile::tempdir().unwrap();
    let mkt_home = tmp.path().join("mkt-home");
    let proj = tmp.path().join("demo-proj");
    fs::create_dir_all(proj.join(".decapod")).unwrap();
    fs::write(
        proj.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n[repo]\nbackend = \"local\"\n",
    )
    .unwrap();

    // 1. `decapod marketplace status` CLI + `marketplace.status` RPC (outside repo)
    let mkt_cli = Command::new(decapod_bin())
        .env("DECAPOD_MARKETPLACE_HOME", &mkt_home)
        .args(["marketplace", "status", "--format", "json"])
        .output()
        .unwrap();
    assert!(
        mkt_cli.status.success(),
        "marketplace status stderr: {}",
        String::from_utf8_lossy(&mkt_cli.stderr)
    );
    let mkt_val: serde_json::Value = serde_json::from_slice(&mkt_cli.stdout).unwrap();
    assert_eq!(mkt_val["schema"], "decapod.marketplace-status.v1");
    assert_eq!(mkt_val["grants_readiness"], false);
    assert_eq!(mkt_val["trust_roots_provisioned"], false);

    let mkt_rpc = Command::new(decapod_bin())
        .env("DECAPOD_MARKETPLACE_HOME", &mkt_home)
        .args(["rpc", "--op", "marketplace.status"])
        .output()
        .unwrap();
    assert!(mkt_rpc.status.success());
    let mkt_rpc_val: serde_json::Value = serde_json::from_slice(&mkt_rpc.stdout).unwrap();
    assert_eq!(
        mkt_rpc_val["result"]["schema"],
        "decapod.marketplace-status.v1"
    );

    // 2. `decapod capabilities dismiss` / `undismiss`
    let dis = Command::new(decapod_bin())
        .env("DECAPOD_MARKETPLACE_HOME", &mkt_home)
        .args(["capabilities", "dismiss", "cap.demo.hint"])
        .output()
        .unwrap();
    assert!(dis.status.success());
    let und = Command::new(decapod_bin())
        .env("DECAPOD_MARKETPLACE_HOME", &mkt_home)
        .args(["capabilities", "undismiss", "cap.demo.hint"])
        .output()
        .unwrap();
    assert!(und.status.success());

    // 3. `decapod machines status|list|retire` CLI + RPC against a real sidecar repo
    let sidecar_path = tmp.path().join("demo-proj.decapod");
    let sidecar = SidecarStateRepo::init_or_open(&sidecar_path, "demo-proj", true).unwrap();
    let registered = sidecar
        .record_machine_activity_debounced(0, now_secs())
        .unwrap()
        .expect("machine registered");

    let m_status = Command::new(decapod_bin())
        .args(["machines", "status", "--dir", proj.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        m_status.status.success(),
        "machines status stderr: {}",
        String::from_utf8_lossy(&m_status.stderr)
    );
    let m_status_val: serde_json::Value = serde_json::from_slice(&m_status.stdout).unwrap();
    assert_eq!(m_status_val["schema"], "decapod.machines-status.v1");
    assert_eq!(m_status_val["active_machines"], 1);
    assert_eq!(m_status_val["read_only_ci_validation_permitted"], true);
    assert_eq!(m_status_val["offline_receipt_replay_permitted"], true);

    let m_list = Command::new(decapod_bin())
        .args(["machines", "list", "--dir", proj.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(m_list.status.success());
    let m_list_val: serde_json::Value = serde_json::from_slice(&m_list.stdout).unwrap();
    assert_eq!(m_list_val["machines"].as_array().unwrap().len(), 1);

    let m_retire = Command::new(decapod_bin())
        .args([
            "machines",
            "retire",
            "--machine-id",
            &registered.machine_id,
            "--dir",
            proj.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        m_retire.status.success(),
        "machines retire stderr: {}",
        String::from_utf8_lossy(&m_retire.stderr)
    );
    let m_retire_val: serde_json::Value = serde_json::from_slice(&m_retire.stdout).unwrap();
    assert_eq!(m_retire_val["status"], "retired");

    let m_list_after = Command::new(decapod_bin())
        .args(["machines", "list", "--dir", proj.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(m_list_after.status.success());
    let m_list_after_val: serde_json::Value = serde_json::from_slice(&m_list_after.stdout).unwrap();
    assert_eq!(m_list_after_val["machines"].as_array().unwrap().len(), 0);
}
