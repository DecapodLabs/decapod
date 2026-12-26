use super::*;
use tempfile::TempDir;

#[test]
fn dpop_keypair_generation_and_rfc9449_proof_roundtrip() {
    let key = DeviceKeyMaterial::generate(DeviceKeyStorageBackend::PrivateFile0600)
        .expect("generate device key");
    assert_eq!(key.public_jwk.kty, "OKP");
    assert_eq!(key.public_jwk.crv, "Ed25519");
    assert!(!key.jkt.is_empty());

    // Debug output must never leak private key bytes.
    let debug = format!("{key:?}");
    assert!(debug.contains("[REDACTED]"));
    assert!(!debug.contains("pkcs8_b64url"));

    let token = "dpc_at_test_access_token_12345";
    let now = 1_760_000_000;
    let proof = key
        .sign_dpop_proof(
            "post",
            "https://cloud.example.invalid/functions/v1/decapod-onboarding/cloud-query?ignored=1#frag",
            Some(token),
            Some("srv_nonce_abc123"),
            Some("https://cloud.example.invalid"),
            Some(now),
        )
        .expect("sign dpop proof");

    let claims = verify_dpop_proof(
        &proof,
        "POST",
        "https://cloud.example.invalid/functions/v1/decapod-onboarding/cloud-query",
        Some(token),
        Some("srv_nonce_abc123"),
        Some("https://cloud.example.invalid"),
        now + 5,
    )
    .expect("verify dpop proof");

    assert_eq!(claims.jkt, key.jkt);
    assert_eq!(claims.htm, "POST");
    assert_eq!(
        claims.htu,
        "https://cloud.example.invalid/functions/v1/decapod-onboarding/cloud-query"
    );

    // Wrong token must fail ath verification.
    let wrong_tok = verify_dpop_proof(
        &proof,
        "POST",
        "https://cloud.example.invalid/functions/v1/decapod-onboarding/cloud-query",
        Some("dpc_at_wrong_token"),
        Some("srv_nonce_abc123"),
        Some("https://cloud.example.invalid"),
        now + 5,
    );
    assert!(wrong_tok.is_err());

    // Wrong method or skewed timestamp must fail.
    assert!(
        verify_dpop_proof(
            &proof,
            "GET",
            "https://cloud.example.invalid/functions/v1/decapod-onboarding/cloud-query",
            Some(token),
            Some("srv_nonce_abc123"),
            Some("https://cloud.example.invalid"),
            now + 5,
        )
        .is_err()
    );
    assert!(
        verify_dpop_proof(
            &proof,
            "POST",
            "https://cloud.example.invalid/functions/v1/decapod-onboarding/cloud-query",
            Some(token),
            Some("srv_nonce_abc123"),
            Some("https://cloud.example.invalid"),
            now + MAX_DPOP_CLOCK_SKEW_SECONDS + 10,
        )
        .is_err()
    );
}

#[test]
fn dpop_verifier_rejects_private_jwk_parameters() {
    let header = base64url_encode(
        br#"{"typ":"dpop+jwt","alg":"EdDSA","jwk":{"kty":"OKP","crv":"Ed25519","x":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA","d":"secret"}}"#,
    );
    let claims = base64url_encode(
        br#"{"jti":"1234567890abcdef","htm":"POST","htu":"https://example.invalid/x","iat":1760000000}"#,
    );
    let sig = base64url_encode(&[0u8; 64]);
    let forged = format!("{header}.{claims}.{sig}");
    let err = verify_dpop_proof(
        &forged,
        "POST",
        "https://example.invalid/x",
        None,
        None,
        None,
        1_760_000_000,
    )
    .expect_err("private jwk fields must be rejected");
    assert!(err.to_string().contains("private key parameters"));
}

#[test]
fn private_file_keystore_enforces_scope_permissions_and_external_location() {
    let tmp = TempDir::new().expect("tempdir");
    let repo_dir = tmp.path().join("repo");
    let keys_dir = tmp.path().join("xdg-data/decapod/device-keys");
    fs::create_dir_all(&repo_dir).expect("create repo dir");

    // Refuses storing device keys inside repository checkout.
    assert!(
        DeviceKeyStore::with_root_dir(
            "https://cloud.example.invalid",
            "DecapodLabs/decapod",
            &repo_dir,
            &repo_dir.join(".decapod/device-keys"),
        )
        .is_err()
    );

    let store_a = DeviceKeyStore::with_root_dir(
        "https://cloud.example.invalid",
        "DecapodLabs/decapod",
        &repo_dir,
        &keys_dir,
    )
    .expect("store A");
    let store_b = DeviceKeyStore::with_root_dir(
        "https://cloud.example.invalid",
        "DecapodLabs/propodus",
        &repo_dir,
        &keys_dir,
    )
    .expect("store B");

    let key_a = store_a.load_or_create().expect("create key A");
    let key_a_again = store_a.load_or_create().expect("reload key A");
    let key_b = store_b.load_or_create().expect("create key B");
    assert_eq!(key_a.jkt, key_a_again.jkt);
    assert_ne!(key_a.jkt, key_b.jkt);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(store_a.file_path())
            .expect("key metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);

        // Tampered permissive mode must fail closed.
        let mut perms = fs::metadata(store_a.file_path())
            .expect("key metadata")
            .permissions();
        perms.set_mode(0o644);
        fs::set_permissions(store_a.file_path(), perms).expect("chmod 644");
        let err = store_a.load().expect_err("world/group readable must fail");
        assert!(err.to_string().contains("DEVICE_KEY_INSECURE_PERMISSIONS"));
    }

    store_a.delete().expect("delete key A");
    assert!(store_a.load().expect("missing after delete").is_none());
}

#[test]
fn device_dpop_signer_implements_dactyl_request_proof_signer_with_nonce_tracking() {
    use memoria_core::data_handler::{AuthScheme, RequestProofInput, RequestProofSigner};

    let key = DeviceKeyMaterial::generate(DeviceKeyStorageBackend::PrivateFile0600).expect("key");
    let signer = DeviceDpopSigner::new(key);
    let url = "https://cloud.example.invalid/rest/v1/rpc/propodus_repository_access_v1";
    signer.observe_nonce(url, "server-nonce-1");
    let ath = dpop_access_token_hash("dpc_at_synthetic_tok").expect("ath");
    let input = RequestProofInput::new("POST", url, Some(&ath), None);
    let proof = signer.sign_request(&input).expect("sign DPoP request");
    assert_eq!(proof.scheme(), AuthScheme::DPoP);
}

struct MockOsKeystoreDriver {
    available: bool,
    fail_store: bool,
    entries: std::sync::Mutex<std::collections::BTreeMap<String, String>>,
}

impl TestKeystoreDriver for MockOsKeystoreDriver {
    fn available(&self) -> bool {
        self.available
    }

    fn load(&self, scope_key: &str) -> Result<Option<String>, DecapodError> {
        Ok(self.entries.lock().unwrap().get(scope_key).cloned())
    }

    fn store(&self, scope_key: &str, payload: &str) -> Result<(), DecapodError> {
        if self.fail_store {
            return Err(DecapodError::ValidationError(
                "simulated OS keystore failure".into(),
            ));
        }
        self.entries
            .lock()
            .unwrap()
            .insert(scope_key.to_string(), payload.to_string());
        Ok(())
    }

    fn delete(&self, scope_key: &str) -> Result<(), DecapodError> {
        self.entries.lock().unwrap().remove(scope_key);
        Ok(())
    }
}

#[test]
fn cross_platform_keystore_backends_support_os_custody_and_strict_file_fallback() {
    assert!(!linux_secret_service_available_from(
        None,
        Some(Path::new("/usr/bin/secret-tool"))
    ));
    assert!(!linux_secret_service_available_from(
        Some(""),
        Some(Path::new("/usr/bin/secret-tool"))
    ));
    assert!(linux_secret_service_available_from(
        Some("unix:path=/run/user/1000/bus"),
        Some(Path::new("/usr/bin/secret-tool"))
    ));
    assert_eq!(
        secret_tool_lookup_args("scope_1"),
        vec!["lookup", "service", KEYSTORE_SERVICE, "account", "scope_1"]
    );
    assert_eq!(
        secret_tool_store_args("scope_1"),
        vec![
            "store",
            "--label",
            "Darkmatter Device Key (scope_1)",
            "service",
            KEYSTORE_SERVICE,
            "account",
            "scope_1"
        ]
    );
    assert_eq!(
        secret_tool_clear_args("scope_1"),
        vec!["clear", "service", KEYSTORE_SERVICE, "account", "scope_1"]
    );
    assert_eq!(
        windows_credential_target("scope_1"),
        format!("{KEYSTORE_SERVICE}/scope_1")
    );
    assert!(!windows_credential_manager_available_from(None, None));
    assert!(windows_credential_manager_available_from(
        Some(Path::new(
            "C:/Windows/System32/WindowsPowerShell/v1.0/powershell.exe"
        )),
        Some("Console")
    ));

    assert!(command_on_path("__decapod_missing_cmd_xyz__").is_none());

    let tmp = TempDir::new().expect("tempdir");
    let repo_root = tmp.path().join("repo");
    std::fs::create_dir_all(&repo_root).expect("create repo root");
    // 1. Healthy OS keychain driver stores without leaving a plaintext key file,
    // and exposes non-secret inventory + server registration metadata.
    let driver = std::sync::Arc::new(MockOsKeystoreDriver {
        available: true,
        fail_store: false,
        entries: std::sync::Mutex::new(std::collections::BTreeMap::new()),
    });
    let _guard = install_test_keystore_driver(driver.clone());
    let store = DeviceKeyStore::with_root_dir(
        "https://service.example",
        "DecapodLabs/decapod",
        &repo_root,
        &tmp.path().join("keys"),
    )
    .expect("keystore")
    .with_os_keychain(true);
    let created = store.load_or_create().expect("create via OS keychain");
    assert_eq!(created.backend, DeviceKeyStorageBackend::OsKeychain);
    assert!(
        !store.file_path().exists(),
        "plaintext fallback file must not exist when OS keychain succeeds"
    );
    store
        .record_device_key_id(&created.jkt, "11111111-1111-4111-8111-111111111111")
        .expect("record device_key_id");
    let inv = store
        .inspect("https://service.example", "DecapodLabs/decapod")
        .expect("inspect")
        .expect("inventory entry");
    assert_eq!(inv.jkt, created.jkt);
    assert_eq!(inv.backend, "os_keychain");
    assert_eq!(
        inv.device_key_id.as_deref(),
        Some("11111111-1111-4111-8111-111111111111")
    );
    assert!(inv.active);

    // 2. When the OS keychain write fails/is headless, DeviceKeyStore falls back
    // cleanly to strict mode-0600 PrivateFile0600 without losing custody.
    let failing_driver = std::sync::Arc::new(MockOsKeystoreDriver {
        available: true,
        fail_store: true,
        entries: std::sync::Mutex::new(std::collections::BTreeMap::new()),
    });
    let _guard2 = install_test_keystore_driver(failing_driver);
    let fallback_store = DeviceKeyStore::with_root_dir(
        "https://service.example",
        "DecapodLabs/other",
        &repo_root,
        &tmp.path().join("keys-fallback"),
    )
    .expect("fallback keystore")
    .with_os_keychain(true);
    let fallback_key = fallback_store
        .load_or_create()
        .expect("fallback create must succeed");
    assert_eq!(
        fallback_key.backend,
        DeviceKeyStorageBackend::PrivateFile0600
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(fallback_store.file_path())
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }
    let inv2 = fallback_store
        .inspect("https://service.example", "DecapodLabs/other")
        .expect("inspect")
        .expect("inventory");
    assert_eq!(inv2.backend, "private_file_0600");
    let inv_json = serde_json::to_string(&inv2).unwrap();
    assert!(!inv_json.contains("pkcs8"));
    assert!(!inv_json.contains("private_key"));
    assert!(!inv_json.contains("\"d\""));
}

#[test]
fn device_dpop_signer_with_audience_and_token_prefix_helpers() {
    use memoria_core::data_handler::{AuthScheme, RequestProofInput, RequestProofSigner};

    assert!(is_dpop_access_token("dpc_at_abc123"));
    assert!(!is_dpop_access_token("eyJhbGciOi"));
    assert!(is_dpop_refresh_token("dpc_rt_xyz789"));
    assert!(!is_dpop_refresh_token("rt_plain"));

    let key = DeviceKeyMaterial::generate(DeviceKeyStorageBackend::PrivateFile0600).expect("key");
    let expected_jkt = key.jkt.clone();
    let url = "https://cloud.example.invalid/functions/v1/decapod-onboarding/device-enroll";
    let signer = DeviceDpopSigner::with_audience(key, "https://cloud.example.invalid");
    signer.observe_nonce(url, "enroll-challenge-nonce");
    let ath = dpop_access_token_hash("human-jwt-bearer").expect("ath");
    let input = RequestProofInput::new("POST", url, Some(&ath), None);
    let proof = signer.sign_request(&input).expect("sign with audience");
    assert_eq!(proof.scheme(), AuthScheme::DPoP);
    let jwt = signer.sign_dpop_jwt(&input).expect("sign DPoP JWT");

    let verified = verify_dpop_proof(
        &jwt,
        "POST",
        url,
        Some("human-jwt-bearer"),
        Some("enroll-challenge-nonce"),
        Some("https://cloud.example.invalid"),
        current_unix_seconds(),
    )
    .expect("verified DPoP JWT");
    assert_eq!(verified.jkt, expected_jkt);
    assert_eq!(
        verified.aud.as_deref(),
        Some("https://cloud.example.invalid")
    );
    assert_eq!(verified.nonce.as_deref(), Some("enroll-challenge-nonce"));
}

#[test]
fn full_payload_session_bound_dpop_roundtrip_and_negative_controls() {
    let key = DeviceKeyMaterial::generate(DeviceKeyStorageBackend::PrivateFile0600)
        .expect("generate key");
    let other_key = DeviceKeyMaterial::generate(DeviceKeyStorageBackend::PrivateFile0600)
        .expect("generate second key");
    let token = "dpc_at_session_bound_token_2041";
    let now = 1_790_000_000;
    let url = "https://API.DECAPODLABS.AI:443/functions/v1/decapod-onboarding/cloud-query?limit=25&cursor=abc#ignored";
    let json_body = br#"{"version":1,"project_id":"DecapodLabs/decapod","sql":"SELECT 1"}"#;

    // 1. JSON body + query + session + immutable scope roundtrip.
    let proof = key
        .sign_dpop_request_proof(
            &DpopFullRequest::new("post", url, json_body)
                .with_access_token(token)
                .with_nonce("nonce-2041-a")
                .with_audience(FIRST_PARTY_CLOUD_ORIGIN)
                .with_scope("DecapodLabs/decapod")
                .with_now_secs(now),
        )
        .expect("sign full-payload DPoP proof");

    let mut replay_guard = DpopReplayGuard::new();
    let expected = DpopRequestExpectation::new("POST", url, now + 3)
        .with_body(json_body)
        .with_access_token(token)
        .with_expected_jkt(&key.jkt)
        .with_nonce("nonce-2041-a")
        .with_audience(FIRST_PARTY_CLOUD_ORIGIN)
        .with_scope("DecapodLabs/decapod")
        .require_request_integrity()
        .require_session_binding();

    let verified =
        verify_dpop_request_proof(&proof, &expected, Some(&mut replay_guard)).expect("verify ok");
    assert_eq!(verified.jkt, key.jkt);
    assert_eq!(verified.htm, "POST");
    assert_eq!(
        verified.htu,
        "https://api.decapodlabs.ai/functions/v1/decapod-onboarding/cloud-query"
    );
    let integrity = verified.decapod_req.expect("decapod_req present");
    assert_eq!(integrity.version, DPOP_REQUEST_INTEGRITY_VERSION);
    assert_eq!(integrity.target_sha256, dpop_target_sha256(url).unwrap());
    assert_eq!(integrity.body_sha256, dpop_body_sha256(json_body));
    assert_eq!(integrity.scope.as_deref(), Some("DecapodLabs/decapod"));

    // 2. Replayed jti MUST fail closed against DpopReplayGuard.
    let replay_err = verify_dpop_request_proof(&proof, &expected, Some(&mut replay_guard))
        .expect_err("replayed jti must fail");
    assert!(replay_err.to_string().contains("replay"));

    // 3. Fresh proof for identical logical request mints a new jti and passes.
    let fresh_proof = key
        .sign_dpop_request_proof(
            &DpopFullRequest::new("POST", url, json_body)
                .with_access_token(token)
                .with_nonce("nonce-2041-a")
                .with_audience(FIRST_PARTY_CLOUD_ORIGIN)
                .with_scope("DecapodLabs/decapod")
                .with_now_secs(now + 1),
        )
        .expect("sign fresh proof");
    let verified_fresh =
        verify_dpop_request_proof(&fresh_proof, &expected, Some(&mut replay_guard))
            .expect("fresh jti passes");
    assert_ne!(verified_fresh.jti, verified.jti);

    // 4. Empty body binds SHA-256(b"") distinctly from non-empty JSON body.
    let empty_url = "https://api.decapodlabs.ai/auth/v1/logout?scope=local";
    let empty_proof = key
        .sign_dpop_request_proof(
            &DpopFullRequest::new("POST", empty_url, b"")
                .with_access_token(token)
                .with_scope("DecapodLabs/decapod")
                .with_now_secs(now),
        )
        .expect("sign empty-body proof");
    assert_eq!(
        dpop_body_sha256(b""),
        "47DEQpj8HBSa-_TImW-5JCeuQeRkm5NMpJWZG3hSuFU"
    );
    let empty_expected = DpopRequestExpectation::new("POST", empty_url, now)
        .with_body(b"")
        .with_access_token(token)
        .with_expected_jkt(&key.jkt)
        .with_scope("DecapodLabs/decapod")
        .require_request_integrity()
        .require_session_binding();
    verify_dpop_request_proof(&empty_proof, &empty_expected, None).expect("empty body verifies");
    let non_empty_against_empty = DpopRequestExpectation::new("POST", empty_url, now)
        .with_body(b"{}")
        .with_access_token(token)
        .require_request_integrity();
    assert!(verify_dpop_request_proof(&empty_proof, &non_empty_against_empty, None).is_err());

    // 5. Negative controls: mutated byte, truncated body, swapped query/path/method,
    //    wrong session ath, wrong jkt, wrong scope, expired iat, tampered sig.
    let mut mutated_body = json_body.to_vec();
    let mutate_idx = mutated_body.len() - 3;
    mutated_body[mutate_idx] = b'2';
    assert!(
        verify_dpop_request_proof(
            &proof,
            &DpopRequestExpectation::new("POST", url, now)
                .with_body(&mutated_body)
                .with_access_token(token)
                .require_request_integrity(),
            None,
        )
        .unwrap_err()
        .to_string()
        .contains("body_sha256 mismatch")
    );
    assert!(
        verify_dpop_request_proof(
            &proof,
            &DpopRequestExpectation::new("POST", url, now)
                .with_body(&json_body[..json_body.len() - 1])
                .with_access_token(token)
                .require_request_integrity(),
            None,
        )
        .is_err()
    );
    assert!(
        verify_dpop_request_proof(
            &proof,
            &DpopRequestExpectation::new(
                "POST",
                "https://api.decapodlabs.ai/functions/v1/decapod-onboarding/cloud-query?limit=26&cursor=abc",
                now,
            )
            .with_body(json_body)
            .with_access_token(token)
            .require_request_integrity(),
            None,
        )
        .unwrap_err()
        .to_string()
        .contains("target_sha256 mismatch")
    );
    assert!(
        verify_dpop_request_proof(
            &proof,
            &DpopRequestExpectation::new(
                "POST",
                "https://api.decapodlabs.ai/functions/v1/decapod-onboarding/cloud-query",
                now,
            )
            .with_body(json_body)
            .with_access_token(token)
            .require_request_integrity(),
            None,
        )
        .unwrap_err()
        .to_string()
        .contains("target_sha256 mismatch")
    );
    assert!(
        verify_dpop_request_proof(
            &proof,
            &DpopRequestExpectation::new("GET", url, now)
                .with_body(json_body)
                .with_access_token(token)
                .require_request_integrity(),
            None,
        )
        .unwrap_err()
        .to_string()
        .contains("htm mismatch")
    );
    assert!(
        verify_dpop_request_proof(
            &proof,
            &DpopRequestExpectation::new(
                "POST",
                "https://api.decapodlabs.ai/functions/v1/decapod-onboarding/cloud-batch?limit=25&cursor=abc",
                now,
            )
            .with_body(json_body)
            .with_access_token(token)
            .require_request_integrity(),
            None,
        )
        .unwrap_err()
        .to_string()
        .contains("htu mismatch")
    );
    assert!(
        verify_dpop_request_proof(
            &proof,
            &DpopRequestExpectation::new("POST", url, now)
                .with_body(json_body)
                .with_access_token("dpc_at_other_user_session")
                .require_request_integrity(),
            None,
        )
        .unwrap_err()
        .to_string()
        .contains("ath mismatch")
    );
    assert!(
        verify_dpop_request_proof(
            &proof,
            &DpopRequestExpectation::new("POST", url, now)
                .with_body(json_body)
                .with_access_token(token)
                .with_expected_jkt(&other_key.jkt)
                .require_request_integrity(),
            None,
        )
        .unwrap_err()
        .to_string()
        .contains("jkt mismatch")
    );
    assert!(
        verify_dpop_request_proof(
            &proof,
            &DpopRequestExpectation::new("POST", url, now)
                .with_body(json_body)
                .with_access_token(token)
                .with_scope("OtherOrg/other-repo")
                .require_request_integrity(),
            None,
        )
        .unwrap_err()
        .to_string()
        .contains("scope mismatch")
    );
    assert!(
        verify_dpop_request_proof(
            &proof,
            &DpopRequestExpectation::new("POST", url, now + MAX_DPOP_CLOCK_SKEW_SECONDS + 1)
                .with_body(json_body)
                .with_access_token(token)
                .require_request_integrity(),
            None,
        )
        .unwrap_err()
        .to_string()
        .contains("skew")
    );

    // 6. Legacy proof without decapod_req MUST fail when require_request_integrity is set.
    let legacy_proof = key
        .sign_dpop_proof("POST", url, Some(token), None, None, Some(now))
        .expect("legacy proof");
    assert!(
        verify_dpop_request_proof(
            &legacy_proof,
            &DpopRequestExpectation::new("POST", url, now)
                .with_body(json_body)
                .with_access_token(token)
                .require_request_integrity(),
            None,
        )
        .unwrap_err()
        .to_string()
        .contains("decapod_req")
    );

    // 7. Forged signature must fail before touching the replay guard.
    let mut forged_guard = DpopReplayGuard::new();
    let mut parts: Vec<&str> = fresh_proof.split('.').collect();
    parts[2] =
        "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    let forged = parts.join(".");
    assert!(verify_dpop_request_proof(&forged, &expected, Some(&mut forged_guard)).is_err());
    assert!(
        forged_guard.is_empty(),
        "forged proof must never pollute replay cache"
    );

    // 8. Unsupported decapod_req version must fail closed.
    let bad_version = DpopRequestIntegrity {
        version: 2,
        target_sha256: dpop_target_sha256(url).unwrap(),
        body_sha256: dpop_body_sha256(json_body),
        scope: None,
    };
    assert!(bad_version.validate().is_err());
}

#[test]
fn canonical_origin_and_scoped_device_signer_enforce_least_authority() {
    use memoria_core::data_handler::{RequestProofInput, RequestProofSigner};

    assert!(is_first_party_cloud_origin("https://api.decapodlabs.ai"));
    assert!(is_first_party_cloud_origin(
        "https://API.DECAPODLABS.AI:443/"
    ));
    assert!(!is_first_party_cloud_origin("http://api.decapodlabs.ai"));
    assert!(!is_first_party_cloud_origin(
        "https://api.decapodlabs.ai:8443"
    ));
    assert!(!is_first_party_cloud_origin(
        "https://api.decapodlabs.ai.evil.invalid"
    ));
    assert!(!is_first_party_cloud_origin(
        "https://api.decapodlabs.ai/functions/v1"
    ));
    assert!(!is_first_party_cloud_origin(
        "https://user@api.decapodlabs.ai"
    ));
    assert_eq!(
        canonical_dpop_htu("https://API.DECAPODLABS.AI:443/cloud-query?a=1#frag").unwrap(),
        "https://api.decapodlabs.ai/cloud-query"
    );
    assert_eq!(
        dpop_target_sha256("https://api.decapodlabs.ai/cloud-query?").unwrap(),
        dpop_target_sha256("https://api.decapodlabs.ai/cloud-query").unwrap()
    );

    let key = std::sync::Arc::new(
        DeviceKeyMaterial::generate(DeviceKeyStorageBackend::PrivateFile0600).expect("key"),
    );
    let token = "dpc_at_scoped_signer_tok_1";
    let ath = dpop_access_token_hash(token).expect("ath");
    let other_ath = dpop_access_token_hash("dpc_at_other_session_tok_2").expect("other ath");
    let signer = scoped_device_dpop_signer(
        key,
        FIRST_PARTY_CLOUD_ORIGIN,
        "DecapodLabs/decapod",
        token,
        Some(FIRST_PARTY_CLOUD_ORIGIN),
    )
    .expect("scoped signer");

    // Foreign origin and suffix smuggling MUST fail closed with dpop_origin_mismatch.
    for foreign_url in [
        "https://evil.invalid/functions/v1/decapod-onboarding/cloud-query",
        "https://api.decapodlabs.ai.evil.invalid/functions/v1/decapod-onboarding/cloud-query",
        "http://api.decapodlabs.ai/functions/v1/decapod-onboarding/cloud-query",
        "https://api.decapodlabs.ai:8443/functions/v1/decapod-onboarding/cloud-query",
    ] {
        let input = RequestProofInput::new("POST", foreign_url, Some(&ath), None);
        let err = signer
            .sign_request(&input)
            .expect_err("foreign origin must fail closed");
        assert_eq!(err.adapter_code(), Some("dpop_origin_mismatch"));
    }

    // Mismatched session ath MUST fail closed with dpop_ath_mismatch.
    let valid_url = "https://api.decapodlabs.ai/functions/v1/decapod-onboarding/cloud-query";
    let wrong_session = RequestProofInput::new("POST", valid_url, Some(&other_ath), None);
    let err = signer
        .sign_request(&wrong_session)
        .expect_err("wrong session ath must fail closed");
    assert_eq!(err.adapter_code(), Some("dpop_ath_mismatch"));

    // Missing session ath MUST fail closed with dpop_session_binding_required.
    let missing_session = RequestProofInput::new("POST", valid_url, None, None);
    let err = signer
        .sign_request(&missing_session)
        .expect_err("missing session ath must fail closed");
    assert_eq!(err.adapter_code(), Some("dpop_session_binding_required"));

    // Missing RequestProofIntegrity under strict integrity MUST fail closed.
    let missing_integrity = RequestProofInput::new("POST", valid_url, Some(&ath), None);
    let err = signer
        .sign_request(&missing_integrity)
        .expect_err("missing decapod_req integrity must fail closed");
    assert_eq!(err.adapter_code(), Some("dpop_request_integrity_required"));
}
