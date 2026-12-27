#![cfg(feature = "supabase-cloud")]
#![allow(clippy::disallowed_types)]

//! Wire-level qualification tests for Decapod #2041 (full-payload, session-bound
//! Ed25519 DPoP request signing and fail-closed Decapod→Dactyl transport handoff).

use decapod::core::backend::{BackendRoute, CloudDatastore, StorageContext};
use decapod::core::cloud_dpop::{
    ContainerBrokerDpopSigner, DPOP_REQUEST_INTEGRITY_VERSION, DeviceKeyStore, DpopReplayGuard,
    DpopRequestExpectation, FIRST_PARTY_CLOUD_ORIGIN, dpop_body_sha256, dpop_target_sha256,
    resolve_request_proof_signer_for_bearer, scoped_device_dpop_signer, verify_dpop_request_proof,
};
use decapod::core::cloud_proof::DactylProofControlTransport;
use decapod::core::container_signer::{
    ContainerSignerPolicy, HostContainerSignerServer, WorkspaceCredentialsConfig,
};
use decapod::core::dactyl::DactylBridge;
use decapod::core::error::{CloudAuthErrorCode, CloudAuthStatus, DecapodError};
use decapod::core::repo_identity::resolve_repository_identity_from_remote;
use memoria_core::data_handler::{
    AccountOperation, CloudConnector, CloudResponseMetadata, OperationAttempt, OperationKind,
    RequestProof, RequestProofInput, RequestProofSigner, ResourceBudget,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use tempfile::TempDir;

const PROJECT: &str = "DecapodLabs/dpop-2041-repo";
const SESSION_TOKEN: &str = "dpc_at_2041_wire_session_tok";
const REFRESH_TOKEN: &str = "dpc_rt_2041_wire_refresh_tok";
const HUMAN_TOKEN: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.human_2041_fixture.sig";

static ENV_LOCK: Mutex<()> = Mutex::new(());

struct EnvRestoreGuard {
    saved: Vec<(&'static str, Option<std::ffi::OsString>)>,
}

impl EnvRestoreGuard {
    fn set(vars: &[(&'static str, Option<&str>)]) -> Self {
        let mut saved = Vec::with_capacity(vars.len());
        for (key, value) in vars {
            saved.push((*key, std::env::var_os(key)));
            unsafe {
                match value {
                    Some(v) => std::env::set_var(key, v),
                    None => std::env::remove_var(key),
                }
            }
        }
        Self { saved }
    }
}

impl Drop for EnvRestoreGuard {
    fn drop(&mut self) {
        for (key, value) in self.saved.drain(..).rev() {
            unsafe {
                match value {
                    Some(v) => std::env::set_var(key, v),
                    None => std::env::remove_var(key),
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
struct CapturedWireRequest {
    method: String,
    target: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

struct WireVerifierState {
    origin: String,
    expected_jkt: String,
    expected_scope: String,
    challenge_once_with_nonce: Option<String>,
    nonce_challenged: bool,
    replay_guard: DpopReplayGuard,
    captured: Vec<CapturedWireRequest>,
}

struct WireVerifierServer {
    origin: String,
    state: Arc<Mutex<WireVerifierState>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl WireVerifierServer {
    fn start(expected_jkt: String, expected_scope: String) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        listener.set_nonblocking(true).expect("nonblocking");
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let state = Arc::new(Mutex::new(WireVerifierState {
            origin: origin.clone(),
            expected_jkt,
            expected_scope,
            challenge_once_with_nonce: None,
            nonce_challenged: false,
            replay_guard: DpopReplayGuard::new(),
            captured: Vec::new(),
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let state_clone = Arc::clone(&state);
        let stop_clone = Arc::clone(&stop);
        let handle = std::thread::spawn(move || {
            while !stop_clone.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => Self::handle_conn(stream, &state_clone),
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            origin,
            state,
            stop,
            handle: Some(handle),
        }
    }

    fn handle_conn(mut stream: TcpStream, state: &Arc<Mutex<WireVerifierState>>) {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut bytes = Vec::new();
        let mut buf = [0u8; 4096];
        let header_end = loop {
            let Ok(n) = stream.read(&mut buf) else {
                return;
            };
            if n == 0 {
                return;
            }
            bytes.extend_from_slice(&buf[..n]);
            if let Some(pos) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let header_raw = String::from_utf8_lossy(&bytes[..header_end]).to_string();
        let mut headers = BTreeMap::new();
        for line in header_raw.lines().skip(1) {
            if let Some((k, v)) = line.split_once(':') {
                headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
            }
        }
        let content_len: usize = headers
            .get("content-length")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        while bytes.len() < header_end + content_len {
            let Ok(n) = stream.read(&mut buf) else {
                return;
            };
            if n == 0 {
                return;
            }
            bytes.extend_from_slice(&buf[..n]);
        }
        let request_line = header_raw.lines().next().unwrap_or("");
        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or("POST").to_string();
        let target = parts.next().unwrap_or("/").to_string();
        let body = bytes[header_end..header_end + content_len].to_vec();

        let captured = CapturedWireRequest {
            method: method.clone(),
            target: target.clone(),
            headers: headers.clone(),
            body: body.clone(),
        };

        let mut st = state.lock().unwrap();
        let origin = st.origin.clone();
        st.captured.push(captured);

        let mut extra_headers = String::new();
        let (status, resp): (u16, Value) = if target == "/functions/v1/decapod-onboarding/config" {
            (
                200,
                json!({
                    "version": 1,
                    "project_origin": origin,
                    "publishable_key": "sb_publishable_fixture_2041",
                    "schema": "dactyl_api",
                }),
            )
        } else {
            let auth = headers.get("authorization").cloned().unwrap_or_default();
            let dpop = headers.get("dpop").cloned();
            let Some(jwt) = dpop.as_deref() else {
                drop(st);
                Self::write_reply(
                    &mut stream,
                    401,
                    "",
                    &json!({"error": {"code": "device_proof_required", "message": "missing DPoP"}}),
                );
                return;
            };
            let Some(token) = auth.strip_prefix("DPoP ") else {
                drop(st);
                Self::write_reply(
                    &mut stream,
                    401,
                    "",
                    &json!({"error": {"code": "device_proof_required", "message": "expected DPoP auth scheme"}}),
                );
                return;
            };

            if let Some(challenge_nonce) = st.challenge_once_with_nonce.clone()
                && !st.nonce_challenged
                && target == "/functions/v1/decapod-onboarding/cloud-control"
            {
                st.nonce_challenged = true;
                extra_headers = format!("DPoP-Nonce: {challenge_nonce}\r\n");
                (
                    401,
                    json!({"error": {"code": "use_dpop_nonce", "message": "fresh nonce required"}}),
                )
            } else {
                let full_url = format!("{origin}{target}");
                let now_secs = time::OffsetDateTime::now_utc().unix_timestamp();
                let expected_jkt = st.expected_jkt.clone();
                let expected_scope = st.expected_scope.clone();
                let expected_nonce = if st.nonce_challenged {
                    st.challenge_once_with_nonce.clone()
                } else {
                    None
                };
                let mut exp = DpopRequestExpectation::new(&method, &full_url, now_secs)
                    .with_body(&body)
                    .with_access_token(token)
                    .with_expected_jkt(&expected_jkt)
                    .with_scope(&expected_scope)
                    .require_request_integrity()
                    .require_session_binding();
                if let Some(ref nonce) = expected_nonce {
                    exp = exp.with_nonce(nonce);
                }
                match verify_dpop_request_proof(jwt, &exp, Some(&mut st.replay_guard)) {
                    Ok(_) => {
                        if target == "/functions/v1/decapod-onboarding/device-refresh" {
                            (
                                200,
                                json!({
                                    "version": 1,
                                    "token_type": "DPoP",
                                    "access_token": "dpc_at_2041_rotated",
                                    "refresh_token": "dpc_rt_2041_rotated",
                                    "expires_in": 900,
                                }),
                            )
                        } else if target.starts_with("/auth/v1/logout") {
                            (200, json!({}))
                        } else {
                            (
                                200,
                                json!({"version": 1, "decision": "allow", "allowed": true}),
                            )
                        }
                    }
                    Err(err) => (
                        401,
                        json!({"error": {"code": "dpop_request_integrity_mismatch", "message": err.to_string()}}),
                    ),
                }
            }
        };
        drop(st);
        Self::write_reply(&mut stream, status, &extra_headers, &resp);
    }

    fn write_reply(stream: &mut TcpStream, status: u16, extra_headers: &str, resp: &Value) {
        let encoded = resp.to_string();
        let status_text = match status {
            401 => "Unauthorized",
            403 => "Forbidden",
            _ => "OK",
        };
        let reply = format!(
            "HTTP/1.1 {status} {status_text}\r\n{extra_headers}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{encoded}",
            encoded.len()
        );
        let _ = stream.write_all(reply.as_bytes());
    }
}

impl Drop for WireVerifierServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

struct BearerDowngradeSigner;

impl RequestProofSigner for BearerDowngradeSigner {
    fn sign_request(
        &self,
        _input: &RequestProofInput<'_>,
    ) -> Result<RequestProof, memoria_core::data_handler::DactylError> {
        Ok(RequestProof::bearer())
    }
}

#[test]
fn decapod_device_signer_binds_full_payload_query_session_and_nonce_retry_over_dactyl() {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path().join("repo");
    let keys = tmp.path().join("keys");
    fs::create_dir_all(&repo).unwrap();

    let server = WireVerifierServer::start(String::new(), PROJECT.to_string());
    let key_store =
        DeviceKeyStore::with_root_dir(&server.origin, PROJECT, &repo, &keys).expect("keystore");
    let key = Arc::new(key_store.load_or_create().expect("create key"));
    server.state.lock().unwrap().expected_jkt = key.jkt.clone();

    let signer = Arc::new(
        scoped_device_dpop_signer(
            Arc::clone(&key),
            &server.origin,
            PROJECT,
            SESSION_TOKEN,
            None,
        )
        .expect("scoped signer"),
    );

    let connector = CloudConnector::discover(&server.origin)
        .expect("discover")
        .with_device_gateway()
        .with_strict_request_proof()
        .with_proof_signer(signer);
    assert!(connector.requires_request_proof());

    // 1. JSON control write request with OperationAttempt carries exact body_sha256 + target_sha256 + scope.
    let attempt = OperationAttempt::new("att-2041-control-1").expect("attempt");
    let mut meta = CloudResponseMetadata::default();
    let control_resp = connector
        .control_request_with_attempt(
            "propodus_repository_access_v1",
            &json!({"version": 1, "project_id": PROJECT, "action": "check"}),
            Some(SESSION_TOKEN),
            None,
            OperationKind::Read,
            ResourceBudget::default(),
            &attempt,
            &mut meta,
        )
        .expect("full-payload signed control request must pass");
    assert_eq!(control_resp["allowed"], true);

    // 2. Empty-body request WITH query string (`POST /auth/v1/logout?scope=local`) binds both
    //    empty-body SHA-256 and exact `?scope=local` query in target_sha256 while RFC 9449 htu omits query.
    connector
        .revoke_session(SESSION_TOKEN)
        .expect("empty-body query-bound revoke_session must pass");

    // 3. Account DeviceRefresh carries exact serialized JSON payload digest and session ath.
    let refresh_resp = connector
        .account_request(
            AccountOperation::DeviceRefresh,
            &json!({"version": 1, "project_id": PROJECT, "refresh_token": REFRESH_TOKEN}),
            SESSION_TOKEN,
            None,
        )
        .expect("full-payload signed device-refresh must pass");
    assert_eq!(refresh_resp["access_token"], "dpc_at_2041_rotated");

    // 4. 401 use_dpop_nonce challenge retry mints a fresh jti while preserving exact decapod_req digests.
    server.state.lock().unwrap().challenge_once_with_nonce = Some("srv-nonce-2041-retry".into());
    let retry_attempt = OperationAttempt::new("att-2041-nonce-retry").expect("retry attempt");
    let mut retry_meta = CloudResponseMetadata::default();
    let retried = connector
        .control_request_with_attempt(
            "propodus_repository_access_v1",
            &json!({"version": 1, "project_id": PROJECT, "idempotent": true}),
            Some(SESSION_TOKEN),
            None,
            OperationKind::Read,
            ResourceBudget::default(),
            &retry_attempt,
            &mut retry_meta,
        )
        .expect("nonce-challenged retry must re-sign with fresh jti and succeed");
    assert_eq!(retried["allowed"], true);

    // Inspect captured wire requests and verify negative tampering controls against real wire proofs.
    let captured = server.state.lock().unwrap().captured.clone();
    let logout_req = captured
        .iter()
        .find(|r| r.target == "/auth/v1/logout?scope=local")
        .expect("captured logout request");
    assert_eq!(logout_req.method, "POST");
    assert!(logout_req.body.is_empty());
    let logout_jwt = logout_req.headers.get("dpop").expect("logout DPoP header");
    let now_secs = time::OffsetDateTime::now_utc().unix_timestamp();
    let logout_url = format!("{}{}", server.origin, logout_req.target);
    let logout_claims = verify_dpop_request_proof(
        logout_jwt,
        &DpopRequestExpectation::new("POST", &logout_url, now_secs)
            .with_body(b"")
            .with_access_token(SESSION_TOKEN)
            .with_expected_jkt(&key.jkt)
            .with_scope(PROJECT)
            .require_request_integrity()
            .require_session_binding(),
        None,
    )
    .expect("captured logout proof verifies");
    assert_eq!(
        logout_claims.htu,
        format!("{}/auth/v1/logout", server.origin)
    );
    let logout_req_claim = logout_claims.decapod_req.expect("decapod_req");
    assert_eq!(logout_req_claim.version, DPOP_REQUEST_INTEGRITY_VERSION);
    assert_eq!(logout_req_claim.body_sha256, dpop_body_sha256(b""));
    assert_eq!(
        logout_req_claim.target_sha256,
        dpop_target_sha256(&logout_url).unwrap()
    );
    // Swapping query parameter on the captured logout proof MUST fail closed.
    assert!(
        verify_dpop_request_proof(
            logout_jwt,
            &DpopRequestExpectation::new(
                "POST",
                &format!("{}/auth/v1/logout?scope=global", server.origin),
                now_secs,
            )
            .with_body(b"")
            .with_access_token(SESSION_TOKEN)
            .require_request_integrity(),
            None,
        )
        .is_err()
    );

    // Compare the two nonce-retry wire requests: distinct jti, identical decapod_req, rotated nonce.
    let retry_reqs: Vec<&CapturedWireRequest> = captured
        .iter()
        .filter(|r| {
            r.target == "/functions/v1/decapod-onboarding/cloud-control"
                && String::from_utf8_lossy(&r.body).contains("\"idempotent\":true")
        })
        .collect();
    assert_eq!(
        retry_reqs.len(),
        2,
        "expected initial attempt + nonce retry"
    );
    let c1 = verify_dpop_request_proof(
        retry_reqs[0].headers.get("dpop").unwrap(),
        &DpopRequestExpectation::new(
            "POST",
            &format!("{}{}", server.origin, retry_reqs[0].target),
            now_secs,
        )
        .with_body(&retry_reqs[0].body)
        .with_access_token(SESSION_TOKEN)
        .with_scope(PROJECT)
        .require_request_integrity(),
        None,
    )
    .expect("first attempt claims");
    let c2 = verify_dpop_request_proof(
        retry_reqs[1].headers.get("dpop").unwrap(),
        &DpopRequestExpectation::new(
            "POST",
            &format!("{}{}", server.origin, retry_reqs[1].target),
            now_secs,
        )
        .with_body(&retry_reqs[1].body)
        .with_access_token(SESSION_TOKEN)
        .with_nonce("srv-nonce-2041-retry")
        .with_scope(PROJECT)
        .require_request_integrity(),
        None,
    )
    .expect("retry attempt claims");
    assert_ne!(c1.jti, c2.jti, "nonce retry must mint a fresh jti");
    assert_eq!(
        c1.decapod_req, c2.decapod_req,
        "nonce retry must preserve exact decapod_req target/body/scope digests"
    );

    // Tampering a single byte of the captured wire body MUST fail verification.
    let mut tampered = retry_reqs[1].body.clone();
    let idx = tampered.iter().position(|b| *b == b't').unwrap();
    tampered[idx] = b'T';
    assert!(
        verify_dpop_request_proof(
            retry_reqs[1].headers.get("dpop").unwrap(),
            &DpopRequestExpectation::new(
                "POST",
                &format!("{}{}", server.origin, retry_reqs[1].target),
                now_secs,
            )
            .with_body(&tampered)
            .with_access_token(SESSION_TOKEN)
            .with_nonce("srv-nonce-2041-retry")
            .with_scope(PROJECT)
            .require_request_integrity(),
            None,
        )
        .is_err()
    );
}

#[test]
fn container_broker_signer_carries_full_payload_decapod_req_over_dactyl_and_blocks_revocation() {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path().join("repo");
    let keys = tmp.path().join("keys");
    fs::create_dir_all(&repo).unwrap();

    let server = WireVerifierServer::start(String::new(), PROJECT.to_string());
    let key_store =
        DeviceKeyStore::with_root_dir(&server.origin, PROJECT, &repo, &keys).expect("keystore");
    let key = key_store.load_or_create().expect("create key");
    server.state.lock().unwrap().expected_jkt = key.jkt.clone();

    let revoked = Arc::new(AtomicBool::new(false));
    let now_secs = time::OffsetDateTime::now_utc().unix_timestamp();
    let policy = ContainerSignerPolicy {
        allowed_repository: PROJECT.to_string(),
        allowed_origin: server.origin.clone(),
        allowed_agent_id: "container-agent-2041".to_string(),
        credentials: WorkspaceCredentialsConfig {
            propodus_cloud: Some("signer-broker".to_string()),
            ..Default::default()
        },
        session_expires_at: now_secs + 600,
        revoked: Arc::clone(&revoked),
        device_key_store: Some(key_store),
        access_token_digest: Some(SESSION_TOKEN.to_string()),
    };

    let sock_path = tmp.path().join("signer-2041.sock");
    let _broker = HostContainerSignerServer::bind(&sock_path, policy).expect("bind broker");

    let container_signer = Arc::new(
        ContainerBrokerDpopSigner::new(
            sock_path,
            PROJECT.to_string(),
            "container-agent-2041".to_string(),
        )
        .with_bound_origin(&server.origin)
        .expect("bound origin")
        .with_expected_access_token(SESSION_TOKEN)
        .expect("expected token")
        .with_strict_request_integrity(true)
        .with_strict_session_binding(true),
    );

    let connector = CloudConnector::discover(&server.origin)
        .expect("discover")
        .with_device_gateway()
        .with_strict_request_proof()
        .with_proof_signer(container_signer);

    let ok = connector
        .control_request(
            "propodus_repository_access_v1",
            &json!({"version": 1, "project_id": PROJECT, "container": true}),
            Some(SESSION_TOKEN),
            OperationKind::Read,
            ResourceBudget::default(),
        )
        .expect("container broker full-payload signed request must succeed");
    assert_eq!(ok["allowed"], true);

    // Host revoking device session immediately causes container signing to fail closed
    // before any protected request reaches the wire.
    let before_count = server.state.lock().unwrap().captured.len();
    revoked.store(true, Ordering::SeqCst);
    let err = connector
        .control_request(
            "propodus_repository_access_v1",
            &json!({"version": 1, "project_id": PROJECT}),
            Some(SESSION_TOKEN),
            OperationKind::Read,
            ResourceBudget::default(),
        )
        .expect_err("revoked host device must fail closed");
    assert_eq!(err.adapter_code(), Some("CONTAINER_SIGNER_DEVICE_REVOKED"));
    assert_eq!(
        server.state.lock().unwrap().captured.len(),
        before_count,
        "no HTTP bytes may be transmitted after signer refusal"
    );
}

#[test]
fn fail_closed_anti_downgrade_at_decapod_dactyl_boundary_and_local_sqlite_preserved() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path().join("repo");
    let xdg = tmp.path().join("xdg");
    fs::create_dir_all(&repo).unwrap();
    fs::create_dir_all(&xdg).unwrap();

    let server = WireVerifierServer::start("unused".into(), PROJECT.to_string());

    // 1. Missing device key on FIRST_PARTY_CLOUD_ORIGIN fails closed with DeviceProofRequired.
    {
        let _env = EnvRestoreGuard::set(&[
            ("HOME", Some(xdg.to_str().unwrap())),
            ("XDG_DATA_HOME", Some(xdg.to_str().unwrap())),
            ("DECAPOD_CLOUD_AUTH_SCHEME", None),
            ("DECAPOD_CONTAINER_SIGNER_SOCKET", None),
        ]);
        let err = resolve_request_proof_signer_for_bearer(
            FIRST_PARTY_CLOUD_ORIGIN,
            PROJECT,
            &repo,
            HUMAN_TOKEN,
            false,
        )
        .err()
        .expect("first-party origin without enrolled key must fail closed");
        match err {
            DecapodError::CloudAuth(diag) => {
                assert_eq!(diag.status, CloudAuthStatus::KeyLost);
                assert_eq!(
                    diag.error_code,
                    Some(CloudAuthErrorCode::DeviceProofRequired)
                );
            }
            other => panic!("expected CloudAuth KeyLost/DeviceProofRequired, got {other:?}"),
        }
    }

    // 2. DECAPOD_CLOUD_AUTH_SCHEME=bearer MUST NOT downgrade FIRST_PARTY_CLOUD_ORIGIN or dpc_at_.
    {
        let _env = EnvRestoreGuard::set(&[
            ("HOME", Some(xdg.to_str().unwrap())),
            ("XDG_DATA_HOME", Some(xdg.to_str().unwrap())),
            ("DECAPOD_CLOUD_AUTH_SCHEME", Some("bearer")),
            ("DECAPOD_CONTAINER_SIGNER_SOCKET", None),
        ]);
        let err_first_party = resolve_request_proof_signer_for_bearer(
            FIRST_PARTY_CLOUD_ORIGIN,
            PROJECT,
            &repo,
            HUMAN_TOKEN,
            false,
        )
        .err()
        .expect("bearer override must not downgrade first-party origin");
        match err_first_party {
            DecapodError::CloudAuth(diag) => {
                assert_eq!(
                    diag.error_code,
                    Some(CloudAuthErrorCode::DeviceProofRequired)
                );
            }
            other => panic!("expected DeviceProofRequired, got {other:?}"),
        }

        let err_dpop_tok = resolve_request_proof_signer_for_bearer(
            &server.origin,
            PROJECT,
            &repo,
            SESSION_TOKEN,
            false,
        )
        .err()
        .expect("bearer override must not downgrade dpc_at_ session");
        match err_dpop_tok {
            DecapodError::CloudAuth(diag) => {
                assert_eq!(
                    diag.error_code,
                    Some(CloudAuthErrorCode::DeviceProofRequired)
                );
            }
            other => panic!("expected DeviceProofRequired, got {other:?}"),
        }

        // Non-first-party origin with human bearer retains legacy compatibility (first-login safe).
        let legacy = resolve_request_proof_signer_for_bearer(
            &server.origin,
            PROJECT,
            &repo,
            HUMAN_TOKEN,
            false,
        )
        .expect("legacy non-first-party human bearer compatibility");
        assert!(legacy.is_none());
    }

    // 3. DactylBridge::from_storage_context and DactylProofControlTransport::from_storage_context
    //    fail closed without transmitting protected requests when a dpc_at_ session has no device key.
    {
        let _env = EnvRestoreGuard::set(&[
            ("HOME", Some(xdg.to_str().unwrap())),
            ("XDG_DATA_HOME", Some(xdg.to_str().unwrap())),
            ("DECAPOD_CLOUD_AUTH_SCHEME", Some("dpop")),
            ("DECAPOD_CONTAINER_SIGNER_SOCKET", None),
        ]);
        let identity =
            resolve_repository_identity_from_remote(&format!("https://github.com/{PROJECT}.git"))
                .expect("identity");
        let route = BackendRoute::cloud(identity, &server.origin).expect("cloud route");
        // Raw unsigned Supabase datastore route MUST also fail closed under strict DPoP.
        let raw_ctx =
            StorageContext::from_route(route.clone(), Some(SESSION_TOKEN)).expect("raw context");
        let raw_err = DactylBridge::from_storage_context(
            &raw_ctx,
            memoria_core::data_handler::AccessMode::ReadWrite,
        )
        .err()
        .expect("raw unsigned Supabase route must fail closed for dpc_at_ session");
        match raw_err {
            DecapodError::CloudAuth(diag) => {
                assert_eq!(
                    diag.error_code,
                    Some(CloudAuthErrorCode::DeviceProofRequired)
                );
            }
            other => panic!("expected DeviceProofRequired on raw Supabase route, got {other:?}"),
        }

        let ctx = StorageContext::from_route(route, Some(SESSION_TOKEN))
            .expect("storage context")
            .with_cloud_datastore(CloudDatastore::Managed)
            .expect("managed cloud datastore");
        let bridge_err = DactylBridge::from_storage_context(
            &ctx,
            memoria_core::data_handler::AccessMode::ReadWrite,
        )
        .err()
        .expect("missing device key must fail closed in DactylBridge");
        match bridge_err {
            DecapodError::CloudAuth(diag) => {
                assert_eq!(
                    diag.error_code,
                    Some(CloudAuthErrorCode::DeviceProofRequired)
                );
            }
            other => panic!("expected DeviceProofRequired from DactylBridge, got {other:?}"),
        }

        let proof_err = DactylProofControlTransport::from_storage_context(&ctx)
            .err()
            .expect("missing device key must fail closed in DactylProofControlTransport");
        match proof_err {
            DecapodError::CloudAuth(diag) => {
                assert_eq!(
                    diag.error_code,
                    Some(CloudAuthErrorCode::DeviceProofRequired)
                );
            }
            other => {
                panic!(
                    "expected DeviceProofRequired from DactylProofControlTransport, got {other:?}"
                )
            }
        }
        // Only public /config discovery was fetched; zero protected endpoints received any request.
        let non_config_calls: Vec<_> = server
            .state
            .lock()
            .unwrap()
            .captured
            .iter()
            .filter(|c| c.target != "/functions/v1/decapod-onboarding/config")
            .cloned()
            .collect();
        assert!(
            non_config_calls.is_empty(),
            "missing device key must never transmit protected calls: {non_config_calls:?}"
        );
        assert!(!repo.join(".decapod/data/decapod.db").exists());
    }

    // 4. A downgrading signer returning RequestProof::bearer() on a strict connector fails closed
    //    at local preflight before any protected bytes hit the wire.
    let strict_connector = CloudConnector::discover(&server.origin)
        .expect("discover")
        .with_device_gateway()
        .with_strict_request_proof()
        .with_proof_signer(Arc::new(BearerDowngradeSigner));
    let before = server.state.lock().unwrap().captured.len();
    let downgrade_err = strict_connector
        .control_request(
            "propodus_repository_access_v1",
            &json!({"version": 1, "project_id": PROJECT}),
            Some(SESSION_TOKEN),
            OperationKind::Read,
            ResourceBudget::default(),
        )
        .expect_err("RequestProof::bearer() downgrade must fail closed");
    assert_eq!(downgrade_err.adapter_code(), Some("device_proof_required"));
    assert_eq!(
        server.state.lock().unwrap().captured.len(),
        before,
        "RequestProof::bearer() downgrade must transmit zero wire bytes"
    );

    // 5. Local/offline SQLite flows remain completely usable with zero signer or network calls.
    let local_db = tmp.path().join("local-offline.db");
    let local_ctx = StorageContext::from_route(BackendRoute::Local { path: local_db }, None)
        .expect("local storage context");
    let _bridge = DactylBridge::from_storage_context(
        &local_ctx,
        memoria_core::data_handler::AccessMode::ReadWrite,
    )
    .expect("local offline SQLite route must remain usable");
}
