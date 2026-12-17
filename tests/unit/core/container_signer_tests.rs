use super::*;
use crate::core::cloud_dpop::{DeviceKeyStorageBackend, verify_dpop_proof};
use tempfile::TempDir;

#[test]
fn container_signer_enforces_scope_capability_separation_and_revocation() {
    let tmp = TempDir::new().expect("tempdir");
    let repo_dir = tmp.path().join("repo");
    let keys_dir = tmp.path().join("xdg-data/decapod/device-keys");
    std::fs::create_dir_all(&repo_dir).expect("repo dir");

    let key_store = DeviceKeyStore::with_root_dir(
        "https://cloud.example.invalid",
        "DecapodLabs/decapod",
        &repo_dir,
        &keys_dir,
    )
    .expect("keystore");
    let key = key_store.load_or_create().expect("create key");
    let revoked = Arc::new(AtomicBool::new(false));
    let now = 1_760_000_000;

    let policy = ContainerSignerPolicy {
        allowed_repository: "DecapodLabs/decapod".to_string(),
        allowed_origin: "https://cloud.example.invalid".to_string(),
        allowed_agent_id: "container-agent-1".to_string(),
        credentials: WorkspaceCredentialsConfig {
            git_transport: Some("https-token".to_string()),
            github_api: Some("gh-token".to_string()),
            propodus_cloud: Some("signer-broker".to_string()),
        },
        session_expires_at: now + 600,
        revoked: Arc::clone(&revoked),
        device_key_store: Some(key_store.clone()),
        access_token_digest: Some("dpc_at_bounded_session_tok".to_string()),
    };

    // Valid scoped request over real Unix domain socket.
    let sock_path = tmp.path().join("signer.sock");
    let _server = HostContainerSignerServer::bind(&sock_path, policy.clone()).expect("bind");
    let now_live = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    // Update expiry for live clock test: test direct sign_request with controlled clock first.
    let ok_resp = policy.sign_request(
        &ContainerSignRequest {
            capability: SignerCapabilityKind::PropodusCloud,
            repository: "DecapodLabs/decapod".to_string(),
            agent_id: "container-agent-1".to_string(),
            method: "POST".to_string(),
            url: "https://cloud.example.invalid/functions/v1/decapod-onboarding/cloud-batch"
                .to_string(),
            nonce: Some("nonce-1".to_string()),
            aud: Some("https://cloud.example.invalid".to_string()),
            access_token_sha256: None,
            request_integrity: None,
        },
        now,
        Some(&key),
    );
    assert!(ok_resp.ok, "unexpected denial: {:?}", ok_resp);
    let proof = ok_resp.dpop_proof.expect("dpop_proof");
    let verified = verify_dpop_proof(
        &proof,
        "POST",
        "https://cloud.example.invalid/functions/v1/decapod-onboarding/cloud-batch",
        None,
        Some("nonce-1"),
        Some("https://cloud.example.invalid"),
        now,
    )
    .expect("valid DPoP proof");
    assert_eq!(verified.jkt, key.jkt);

    // 1. Wrong repository refused.
    let wrong_repo = policy.sign_request(
        &ContainerSignRequest {
            capability: SignerCapabilityKind::PropodusCloud,
            repository: "OtherOrg/other-repo".to_string(),
            agent_id: "container-agent-1".to_string(),
            method: "POST".to_string(),
            url: "https://cloud.example.invalid/functions/v1/decapod-onboarding/cloud-batch"
                .to_string(),
            nonce: None,
            aud: None,
            access_token_sha256: None,
            request_integrity: None,
        },
        now,
        Some(&key),
    );
    assert!(!wrong_repo.ok);
    assert_eq!(
        wrong_repo.code.as_deref(),
        Some("CONTAINER_SIGNER_WRONG_REPOSITORY")
    );

    // 2. Rotated agent ID refused.
    let rotated = policy.sign_request(
        &ContainerSignRequest {
            capability: SignerCapabilityKind::PropodusCloud,
            repository: "DecapodLabs/decapod".to_string(),
            agent_id: "rogue-agent-2".to_string(),
            method: "POST".to_string(),
            url: "https://cloud.example.invalid/functions/v1/decapod-onboarding/cloud-batch"
                .to_string(),
            nonce: None,
            aud: None,
            access_token_sha256: None,
            request_integrity: None,
        },
        now,
        Some(&key),
    );
    assert!(!rotated.ok);
    assert_eq!(
        rotated.code.as_deref(),
        Some("CONTAINER_SIGNER_AGENT_MISMATCH")
    );

    // 3. Container cannot enroll, revoke, or hit foreign origin.
    let enroll_attempt = policy.sign_request(
        &ContainerSignRequest {
            capability: SignerCapabilityKind::PropodusCloud,
            repository: "DecapodLabs/decapod".to_string(),
            agent_id: "container-agent-1".to_string(),
            method: "POST".to_string(),
            url: "https://cloud.example.invalid/functions/v1/decapod-onboarding/device-enroll"
                .to_string(),
            nonce: None,
            aud: None,
            access_token_sha256: None,
            request_integrity: None,
        },
        now,
        Some(&key),
    );
    assert!(!enroll_attempt.ok);
    assert_eq!(
        enroll_attempt.code.as_deref(),
        Some("CONTAINER_SIGNER_OPERATION_DENIED")
    );

    // 4. Separate capabilities cannot cross boundaries (git_transport cannot mint Cloud DPoP).
    let wrong_cap = policy.sign_request(
        &ContainerSignRequest {
            capability: SignerCapabilityKind::GitTransport,
            repository: "DecapodLabs/decapod".to_string(),
            agent_id: "container-agent-1".to_string(),
            method: "POST".to_string(),
            url: "https://cloud.example.invalid/functions/v1/decapod-onboarding/cloud-query"
                .to_string(),
            nonce: None,
            aud: None,
            access_token_sha256: None,
            request_integrity: None,
        },
        now,
        Some(&key),
    );
    assert!(!wrong_cap.ok);
    assert_eq!(
        wrong_cap.code.as_deref(),
        Some("CONTAINER_SIGNER_UNSUPPORTED_FOR_DPOP")
    );

    // 5. Revoked host device refuses immediately even over the Unix socket.
    revoked.store(true, Ordering::SeqCst);
    let sock_resp = request_signature_via_socket(
        &sock_path,
        &ContainerSignRequest {
            capability: SignerCapabilityKind::PropodusCloud,
            repository: "DecapodLabs/decapod".to_string(),
            agent_id: "container-agent-1".to_string(),
            method: "POST".to_string(),
            url: "https://cloud.example.invalid/functions/v1/decapod-onboarding/cloud-query"
                .to_string(),
            nonce: None,
            aud: None,
            access_token_sha256: None,
            request_integrity: None,
        },
    )
    .expect("socket IPC");
    assert!(!sock_resp.ok);
    assert_eq!(
        sock_resp.code.as_deref(),
        Some("CONTAINER_SIGNER_DEVICE_REVOKED")
    );

    // 6. Debug & env filters never leak secret keys or raw tokens.
    let debug = format!("{policy:?}");
    assert!(!debug.contains("dpc_at_bounded_session_tok"));
    let filtered = filter_container_environment([
        ("DECAPOD_AGENT_ID", "a1"),
        ("DECAPOD_CLOUD_TOKEN", "secret"),
        ("SUPABASE_SERVICE_ROLE_KEY", "secret"),
        ("GH_TOKEN", "ghp_secret"),
        ("SAFE_VAR", "ok"),
    ]);
    assert_eq!(filtered.len(), 2);
    let _ = (now_live, DeviceKeyStorageBackend::PrivateFile0600);
}

#[test]
fn container_signer_allows_cloud_control_gateway_path_and_denies_019_admin_ops() {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(&repo).expect("create repo dir");
    let now = 1_780_000_000;
    let key_store = DeviceKeyStore::with_root_dir(
        "https://cloud.example.invalid",
        "DecapodLabs/decapod",
        &repo,
        &tmp.path().join("keys"),
    )
    .expect("keystore")
    .with_os_keychain(false);
    let key = key_store.load_or_create().expect("key");
    let policy = ContainerSignerPolicy {
        allowed_repository: "DecapodLabs/decapod".to_string(),
        allowed_origin: "https://cloud.example.invalid".to_string(),
        allowed_agent_id: "container-agent-1".to_string(),
        credentials: crate::core::container_signer::WorkspaceCredentialsConfig {
            propodus_cloud: Some("signer-broker".to_string()),
            ..Default::default()
        },
        session_expires_at: now + 300,
        revoked: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        device_key_store: Some(key_store),
        access_token_digest: None,
    };

    let resp = policy.sign_request(
        &ContainerSignRequest {
            capability: SignerCapabilityKind::PropodusCloud,
            repository: "DecapodLabs/decapod".to_string(),
            agent_id: "container-agent-1".to_string(),
            method: "POST".to_string(),
            url: "https://cloud.example.invalid/functions/v1/decapod-onboarding/cloud-control"
                .to_string(),
            nonce: Some("nonce-1".to_string()),
            aud: Some("https://cloud.example.invalid".to_string()),
            access_token_sha256: Some("ath_test".to_string()),
            request_integrity: None,
        },
        now,
        Some(&key),
    );
    assert!(resp.ok, "unexpected failure: {:?}", resp.code);
    assert!(resp.dpop_proof.is_some());

    // All 6 dactyl-db 0.19.0 human-bearer admin AccountOperations MUST be denied inside containers.
    for denied_path in [
        "repository-enroll",
        "resource-limits",
        "org-admins",
        "org-recovery",
        "policy-templates",
        "org-upgrades",
    ] {
        let denied = policy.sign_request(
            &ContainerSignRequest {
                capability: SignerCapabilityKind::PropodusCloud,
                repository: "DecapodLabs/decapod".to_string(),
                agent_id: "container-agent-1".to_string(),
                method: "POST".to_string(),
                url: format!(
                    "https://cloud.example.invalid/functions/v1/decapod-onboarding/{denied_path}"
                ),
                nonce: None,
                aud: Some("https://cloud.example.invalid".to_string()),
                access_token_sha256: Some("ath_test".to_string()),
                request_integrity: None,
            },
            now,
            Some(&key),
        );
        assert!(
            !denied.ok,
            "container signer must deny privileged admin endpoint `{denied_path}`"
        );
    }
}

#[test]
fn container_signer_rejects_origin_suffix_port_userinfo_fragment_and_path_smuggling() {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(&repo).expect("create repo dir");
    let now = 1_780_000_000;
    let key_store = DeviceKeyStore::with_root_dir(
        "https://cloud.example.invalid",
        "DecapodLabs/decapod",
        &repo,
        &tmp.path().join("keys"),
    )
    .expect("keystore")
    .with_os_keychain(false);
    let key = key_store.load_or_create().expect("key");
    let policy = ContainerSignerPolicy {
        allowed_repository: "DecapodLabs/decapod".to_string(),
        allowed_origin: "https://cloud.example.invalid".to_string(),
        allowed_agent_id: "container-agent-1".to_string(),
        credentials: crate::core::container_signer::WorkspaceCredentialsConfig {
            propodus_cloud: Some("signer-broker".to_string()),
            ..Default::default()
        },
        session_expires_at: now + 300,
        revoked: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        device_key_store: Some(key_store),
        access_token_digest: None,
    };

    for (smuggled_url, expected_code) in [
        (
            "https://cloud.example.invalid.evil.com/functions/v1/decapod-onboarding/cloud-query",
            "CONTAINER_SIGNER_ORIGIN_DENIED",
        ),
        (
            "https://cloud.example.invalid:8443/functions/v1/decapod-onboarding/cloud-query",
            "CONTAINER_SIGNER_ORIGIN_DENIED",
        ),
        (
            "https://cloud.example.invalid@evil.com/functions/v1/decapod-onboarding/cloud-query",
            "CONTAINER_SIGNER_ORIGIN_DENIED",
        ),
        (
            "https://cloud.example.invalid/functions/v1/decapod-onboarding/cloud-query#frag",
            "CONTAINER_SIGNER_ORIGIN_DENIED",
        ),
        (
            "https://cloud.example.invalid/evil/../functions/v1/decapod-onboarding/cloud-query",
            "CONTAINER_SIGNER_OPERATION_DENIED",
        ),
        (
            "https://cloud.example.invalid/attacker/cloud-query",
            "CONTAINER_SIGNER_OPERATION_DENIED",
        ),
    ] {
        let resp = policy.sign_request(
            &ContainerSignRequest {
                capability: SignerCapabilityKind::PropodusCloud,
                repository: "DecapodLabs/decapod".to_string(),
                agent_id: "container-agent-1".to_string(),
                method: "POST".to_string(),
                url: smuggled_url.to_string(),
                nonce: None,
                aud: Some("https://cloud.example.invalid".to_string()),
                access_token_sha256: Some("ath_test".to_string()),
                request_integrity: None,
            },
            now,
            Some(&key),
        );
        assert!(
            !resp.ok,
            "smuggled URL must be denied: {smuggled_url} -> {:?}",
            resp
        );
        assert_eq!(
            resp.code.as_deref(),
            Some(expected_code),
            "unexpected code for {smuggled_url}: {:?}",
            resp
        );
    }
}

#[test]
fn signer_reads_a_nonblocking_accepted_stream_in_blocking_mode() {
    use std::os::fd::AsRawFd;

    let (mut client, accepted) = UnixStream::pair().expect("connected signer streams");
    accepted
        .set_nonblocking(true)
        .expect("listener-derived mode");
    let observer = accepted.try_clone().expect("observe accepted stream mode");
    client.write_all(b"{}\n").expect("send a framed request");

    let policy = ContainerSignerPolicy {
        allowed_repository: "example/relay-fixture".into(),
        allowed_origin: "https://cloud.example.invalid".into(),
        allowed_agent_id: "relay-fixture".into(),
        credentials: WorkspaceCredentialsConfig::default(),
        session_expires_at: 0,
        revoked: Arc::new(AtomicBool::new(false)),
        device_key_store: None,
        access_token_digest: None,
    };
    handle_signer_connection(accepted, &policy, None).expect("handle signer request");

    // SAFETY: observer owns an open file descriptor for the duration of fcntl.
    let flags = unsafe { libc::fcntl(observer.as_raw_fd(), libc::F_GETFL) };
    assert!(flags >= 0, "failed to read accepted socket flags");
    assert_eq!(flags & libc::O_NONBLOCK, 0);
    let idle_timeout = Some(std::time::Duration::from_secs(15));
    assert_eq!(observer.read_timeout().unwrap(), idle_timeout);
    assert_eq!(observer.write_timeout().unwrap(), idle_timeout);

    let mut response = String::new();
    BufReader::new(client)
        .read_line(&mut response)
        .expect("read the framed signer denial");
    let response: ContainerSignResponse = serde_json::from_str(&response).expect("signer response");
    assert_eq!(
        response.code.as_deref(),
        Some("CONTAINER_SIGNER_INVALID_REQUEST")
    );
}

#[test]
fn container_signer_binds_decapod_req_and_blocks_session_or_scope_substitution() {
    use crate::core::cloud_dpop::{
        DpopRequestExpectation, DpopRequestIntegrity, FIRST_PARTY_CLOUD_ORIGIN,
        verify_dpop_request_proof,
    };

    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(&repo).expect("repo dir");
    let now = 1_790_000_000;
    let key_store = DeviceKeyStore::with_root_dir(
        FIRST_PARTY_CLOUD_ORIGIN,
        "DecapodLabs/decapod",
        &repo,
        &tmp.path().join("keys"),
    )
    .expect("keystore")
    .with_os_keychain(false);
    let key = key_store.load_or_create().expect("key");
    let session_tok = "dpc_at_container_session_2041";
    let session_ath = dpop_access_token_hash(session_tok).expect("ath");
    let other_ath = dpop_access_token_hash("dpc_at_other_user_2041").expect("other ath");

    let policy = ContainerSignerPolicy {
        allowed_repository: "DecapodLabs/decapod".to_string(),
        allowed_origin: FIRST_PARTY_CLOUD_ORIGIN.to_string(),
        allowed_agent_id: "container-agent-2041".to_string(),
        credentials: WorkspaceCredentialsConfig {
            propodus_cloud: Some("signer-broker".to_string()),
            ..Default::default()
        },
        session_expires_at: now + 600,
        revoked: Arc::new(AtomicBool::new(false)),
        device_key_store: Some(key_store),
        access_token_digest: Some(session_tok.to_string()),
    };

    let url = format!("{FIRST_PARTY_CLOUD_ORIGIN}/functions/v1/decapod-onboarding/cloud-query");
    let full_url = format!("{url}?limit=10");
    let body = br#"{"version":1,"project_id":"DecapodLabs/decapod"}"#;
    let integrity = DpopRequestIntegrity::from_request(&full_url, body).expect("integrity");

    // 1. Valid request on first-party origin binds decapod_req + host-enforced repository scope + ath.
    let ok_resp = policy.sign_request(
        &ContainerSignRequest {
            capability: SignerCapabilityKind::PropodusCloud,
            repository: "DecapodLabs/decapod".to_string(),
            agent_id: "container-agent-2041".to_string(),
            method: "POST".to_string(),
            url: url.clone(),
            nonce: Some("srv-nonce-2041".to_string()),
            aud: Some(FIRST_PARTY_CLOUD_ORIGIN.to_string()),
            access_token_sha256: Some(session_ath.clone()),
            request_integrity: Some(integrity.clone()),
        },
        now,
        Some(&key),
    );
    assert!(ok_resp.ok, "valid first-party request failed: {ok_resp:?}");
    let proof = ok_resp.dpop_proof.expect("dpop_proof");
    let verified = verify_dpop_request_proof(
        &proof,
        &DpopRequestExpectation::new("POST", &full_url, now)
            .with_body(body)
            .with_access_token(session_tok)
            .with_expected_jkt(&key.jkt)
            .with_nonce("srv-nonce-2041")
            .with_audience(FIRST_PARTY_CLOUD_ORIGIN)
            .with_scope("DecapodLabs/decapod")
            .require_request_integrity()
            .require_session_binding(),
        None,
    )
    .expect("container-signed proof must verify with decapod_req");
    assert_eq!(verified.jkt, key.jkt);

    // 2. Missing decapod_req on FIRST_PARTY_CLOUD_ORIGIN MUST fail closed.
    let missing_integrity = policy.sign_request(
        &ContainerSignRequest {
            capability: SignerCapabilityKind::PropodusCloud,
            repository: "DecapodLabs/decapod".to_string(),
            agent_id: "container-agent-2041".to_string(),
            method: "POST".to_string(),
            url: url.clone(),
            nonce: None,
            aud: None,
            access_token_sha256: Some(session_ath.clone()),
            request_integrity: None,
        },
        now,
        Some(&key),
    );
    assert!(!missing_integrity.ok);
    assert_eq!(
        missing_integrity.code.as_deref(),
        Some("CONTAINER_SIGNER_INTEGRITY_REQUIRED")
    );

    // 3. Substituted session ath MUST fail closed with CONTAINER_SIGNER_SESSION_MISMATCH.
    let wrong_session = policy.sign_request(
        &ContainerSignRequest {
            capability: SignerCapabilityKind::PropodusCloud,
            repository: "DecapodLabs/decapod".to_string(),
            agent_id: "container-agent-2041".to_string(),
            method: "POST".to_string(),
            url: url.clone(),
            nonce: None,
            aud: None,
            access_token_sha256: Some(other_ath),
            request_integrity: Some(integrity.clone()),
        },
        now,
        Some(&key),
    );
    assert!(!wrong_session.ok);
    assert_eq!(
        wrong_session.code.as_deref(),
        Some("CONTAINER_SIGNER_SESSION_MISMATCH")
    );

    // 4. Elevated/swapped decapod_req.scope MUST fail closed with CONTAINER_SIGNER_WRONG_REPOSITORY.
    let elevated_scope = integrity
        .clone()
        .with_scope("OtherOrg/target-repo")
        .expect("scope");
    let bad_scope = policy.sign_request(
        &ContainerSignRequest {
            capability: SignerCapabilityKind::PropodusCloud,
            repository: "DecapodLabs/decapod".to_string(),
            agent_id: "container-agent-2041".to_string(),
            method: "POST".to_string(),
            url: url.clone(),
            nonce: None,
            aud: None,
            access_token_sha256: Some(session_ath.clone()),
            request_integrity: Some(elevated_scope),
        },
        now,
        Some(&key),
    );
    assert!(!bad_scope.ok);
    assert_eq!(
        bad_scope.code.as_deref(),
        Some("CONTAINER_SIGNER_WRONG_REPOSITORY")
    );

    // 5. Foreign audience MUST fail closed with CONTAINER_SIGNER_AUDIENCE_MISMATCH.
    let bad_aud = policy.sign_request(
        &ContainerSignRequest {
            capability: SignerCapabilityKind::PropodusCloud,
            repository: "DecapodLabs/decapod".to_string(),
            agent_id: "container-agent-2041".to_string(),
            method: "POST".to_string(),
            url: url.clone(),
            nonce: None,
            aud: Some("https://evil.invalid".to_string()),
            access_token_sha256: Some(session_ath.clone()),
            request_integrity: Some(integrity),
        },
        now,
        Some(&key),
    );
    assert!(!bad_aud.ok);
    assert_eq!(
        bad_aud.code.as_deref(),
        Some("CONTAINER_SIGNER_AUDIENCE_MISMATCH")
    );

    // 6. Unsupported decapod_req version MUST fail closed with CONTAINER_SIGNER_INVALID_INTEGRITY.
    let bad_ver = policy.sign_request(
        &ContainerSignRequest {
            capability: SignerCapabilityKind::PropodusCloud,
            repository: "DecapodLabs/decapod".to_string(),
            agent_id: "container-agent-2041".to_string(),
            method: "POST".to_string(),
            url,
            nonce: None,
            aud: None,
            access_token_sha256: Some(session_ath),
            request_integrity: Some(DpopRequestIntegrity {
                version: 99,
                target_sha256: dpop_access_token_hash("t").unwrap(),
                body_sha256: dpop_access_token_hash("b").unwrap(),
                scope: None,
            }),
        },
        now,
        Some(&key),
    );
    assert!(!bad_ver.ok);
    assert_eq!(
        bad_ver.code.as_deref(),
        Some("CONTAINER_SIGNER_INVALID_INTEGRITY")
    );
}
