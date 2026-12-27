// Moved from src/decapod/core/propodus.rs
use super::*;
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Clone)]
struct OnboardingStartTransport;

impl PropodusTransport for OnboardingStartTransport {
    fn request(
        &self,
        method: &str,
        url: &str,
        _bearer: &str,
        _body: Option<&[u8]>,
    ) -> Result<PropodusHttpResponse, PropodusClientError> {
        assert_eq!(method, "POST");
        assert!(url.ends_with("/api/onboarding/start"));
        Ok(PropodusHttpResponse {
            status: 200,
            body: br#"{"flow_id":"flow-opaque","bootstrap_url":"https://propodus.example.test/handoff?flow=opaque","expires_at":"2099-01-01T00:00:00Z","poll_after_seconds":2}"#.to_vec(),
        })
    }
}

#[derive(Clone)]
struct RefreshTransport;

impl PropodusTransport for RefreshTransport {
    fn request(
        &self,
        method: &str,
        url: &str,
        _bearer: &str,
        _body: Option<&[u8]>,
    ) -> Result<PropodusHttpResponse, PropodusClientError> {
        assert_eq!(method, "POST");
        assert!(url.ends_with("/api/auth/session/refresh"));
        let response = CloudSessionExchangeResponse {
            credentials: Some(CloudSession {
                access_token: "refreshed-access".to_string(),
                refresh_token: Some("refreshed-refresh".to_string()),
                session_id: Some("refreshed-session".to_string()),
                expires_at: Some("2099-01-01T00:00:00Z".to_string()),
            }),
            session: None,
        };
        Ok(PropodusHttpResponse {
            status: 200,
            body: serde_json::to_vec(&response).unwrap(),
        })
    }
}

#[derive(Clone, Default)]
struct NoRequestTransport {
    calls: Arc<Mutex<usize>>,
}

impl PropodusTransport for NoRequestTransport {
    fn request(
        &self,
        _method: &str,
        _url: &str,
        _bearer: &str,
        _body: Option<&[u8]>,
    ) -> Result<PropodusHttpResponse, PropodusClientError> {
        *self.calls.lock().unwrap() += 1;
        Err(PropodusClientError::Validation(
            "unexpected provider request".to_string(),
        ))
    }
}

#[derive(Clone, Default)]
struct AuthorizedExchangeTransport {
    calls: Arc<Mutex<Vec<String>>>,
}

impl PropodusTransport for AuthorizedExchangeTransport {
    fn request(
        &self,
        method: &str,
        url: &str,
        _bearer: &str,
        _body: Option<&[u8]>,
    ) -> Result<PropodusHttpResponse, PropodusClientError> {
        self.calls.lock().unwrap().push(format!("{method} {url}"));
        if method == "POST" && url.ends_with("/api/onboarding/start") {
            return Ok(PropodusHttpResponse {
                status: 200,
                body: br#"{"flow_id":"flow-authorized","bootstrap_url":"https://propodus.example.test/handoff?flow=authorized","expires_at":"2099-01-01T00:00:00Z","poll_after_seconds":1}"#.to_vec(),
            });
        }
        if method == "GET" && url.contains("/api/onboarding/status") {
            return Ok(PropodusHttpResponse {
                status: 200,
                body: br#"{"flow_id":"flow-authorized","state":"authorized"}"#.to_vec(),
            });
        }
        if method == "POST" && url.ends_with("/api/onboarding/exchange") {
            return Ok(PropodusHttpResponse {
                status: 200,
                body: br#"{"transaction_id":"tx-authorized","repository_id":"DecapodLabs/decapod","code":"opaque-exchange-code"}"#.to_vec(),
            });
        }
        if method == "POST" && url.ends_with("/api/auth/session/exchange") {
            let response = CloudSessionExchangeResponse {
                credentials: Some(CloudSession {
                    access_token: "access-after-exchange".to_string(),
                    refresh_token: Some("refresh-after-exchange".to_string()),
                    session_id: Some("session-after-exchange".to_string()),
                    expires_at: Some("2099-01-01T00:00:00Z".to_string()),
                }),
                session: None,
            };
            return Ok(PropodusHttpResponse {
                status: 200,
                body: serde_json::to_vec(&response).unwrap(),
            });
        }
        Err(PropodusClientError::Validation(
            "unexpected provider request".to_string(),
        ))
    }
}

fn auth_env_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(())).lock().unwrap()
}

#[test]
fn auth_diagnostic_schema_is_stable_and_secret_free() {
    let diagnostic = CloudAuthDiagnostic::new(
        CloudAuthStatus::Unauthorized,
        "the cloud service rejected the machine session",
        cloud_init_action("to renew the machine session"),
    );
    let value = serde_json::to_value(&diagnostic).expect("serialize diagnostic");
    assert_eq!(
        value,
        serde_json::json!({
            "schema_version": "decapod.cloud.auth.v1",
            "status": "unauthorized",
            "message": "the cloud service rejected the machine session",
            "next_action": "run `decapod init --backend darkmatter` to renew the machine session"
        })
    );
    let rendered = serde_json::to_string(&value).unwrap();
    for secret in ["access-token", "refresh-token", "Bearer", "flow-opaque"] {
        assert!(!rendered.contains(secret), "diagnostic leaked {secret}");
    }
}

#[test]
fn auth_request_failures_have_actionable_distinct_states() {
    let offline = map_auth_request_error(PropodusClientError::Transport(
        "connection refused".to_string(),
    ));
    assert_eq!(
        cloud_auth_diagnostic(&offline).unwrap().status,
        CloudAuthStatus::Offline
    );

    let unauthorized = map_auth_request_error(PropodusClientError::Service {
        status: 403,
        code: "repository_not_authorized".to_string(),
        message: "provider message is intentionally discarded".to_string(),
    });
    assert_eq!(
        cloud_auth_diagnostic(&unauthorized).unwrap().status,
        CloudAuthStatus::RepositoryDenied
    );
    assert!(!unauthorized.to_string().contains("provider message"));

    let revoked = map_http_error(PropodusHttpResponse {
        status: 401,
        body: br#"{"error":{"code":"session_revoked","message":"secret provider detail"}}"#
            .to_vec(),
    });
    assert_eq!(
        cloud_auth_diagnostic(&revoked).unwrap().status,
        CloudAuthStatus::Revoked
    );
    assert!(!revoked.to_string().contains("secret provider detail"));

    let provider = map_http_error(PropodusHttpResponse {
        status: 503,
        body: br#"{"error":{"code":"provider_down","message":"secret provider detail"}}"#.to_vec(),
    });
    assert_eq!(
        cloud_auth_diagnostic(&provider).unwrap().status,
        CloudAuthStatus::ProviderUnavailable
    );
    assert!(!provider.to_string().contains("secret provider detail"));

    let identity = map_auth_request_error(PropodusClientError::Service {
        status: 403,
        code: "identity_not_authorized".to_string(),
        message: "secret provider detail".to_string(),
    });
    assert_eq!(
        cloud_auth_diagnostic(&identity).unwrap().status,
        CloudAuthStatus::UnauthorizedIdentity
    );
    assert!(!identity.to_string().contains("secret provider detail"));
}

#[test]
fn valid_machine_session_is_reused_without_onboarding_or_provider_requests() {
    let _lock = auth_env_lock();
    let data_home = tempfile::tempdir().expect("data home");
    let old_data_home = std::env::var_os("XDG_DATA_HOME");
    let old_token = std::env::var_os(auth::CLOUD_ACCESS_TOKEN_ENV);
    unsafe {
        std::env::set_var("XDG_DATA_HOME", data_home.path());
        std::env::remove_var(auth::CLOUD_ACCESS_TOKEN_ENV);
    }

    auth::store_machine_session(&CloudSession {
        access_token: "valid-access".to_string(),
        refresh_token: Some("valid-refresh".to_string()),
        session_id: Some("valid-session".to_string()),
        expires_at: Some("2099-01-01T00:00:00Z".to_string()),
    })
    .expect("store valid machine session");
    let identity = RepositoryIdentity {
        canonical_name: "DecapodLabs/decapod".to_string(),
        owner: "DecapodLabs".to_string(),
        repository: "decapod".to_string(),
        remote_url: "git@github.com:DecapodLabs/decapod.git".to_string(),
    };
    let config = PropodusConfig {
        api_url: "https://propodus.example.test".to_string(),
        repo_id: identity.canonical_name.clone(),
    };
    let transport = NoRequestTransport::default();
    let first = ensure_cloud_session(&config, &identity, transport.clone())
        .expect("valid machine session should be reusable");
    let second = ensure_cloud_session(&config, &identity, transport.clone())
        .expect("restart should reuse the same machine session");
    assert_eq!(first.token, "valid-access");
    assert_eq!(second.token, "valid-access");
    assert_eq!(*transport.calls.lock().unwrap(), 0);

    unsafe {
        match old_data_home {
            Some(value) => std::env::set_var("XDG_DATA_HOME", value),
            None => std::env::remove_var("XDG_DATA_HOME"),
        }
        match old_token {
            Some(value) => std::env::set_var(auth::CLOUD_ACCESS_TOKEN_ENV, value),
            None => std::env::remove_var(auth::CLOUD_ACCESS_TOKEN_ENV),
        }
    }
}

#[test]
fn matching_pending_onboarding_is_reused_without_duplicate_start() {
    let _lock = auth_env_lock();
    let data_home = tempfile::tempdir().expect("data home");
    let old_data_home = std::env::var_os("XDG_DATA_HOME");
    let old_token = std::env::var_os(auth::CLOUD_ACCESS_TOKEN_ENV);
    let old_headless = std::env::var_os("DECAPOD_HEADLESS");
    unsafe {
        std::env::set_var("XDG_DATA_HOME", data_home.path());
        std::env::remove_var(auth::CLOUD_ACCESS_TOKEN_ENV);
        std::env::set_var("DECAPOD_HEADLESS", "1");
    }

    let identity = RepositoryIdentity {
        canonical_name: "DecapodLabs/decapod".to_string(),
        owner: "DecapodLabs".to_string(),
        repository: "decapod".to_string(),
        remote_url: "git@github.com:DecapodLabs/decapod.git".to_string(),
    };
    let config = PropodusConfig {
        api_url: "https://propodus.example.test".to_string(),
        repo_id: identity.canonical_name.clone(),
    };
    auth::store_pending_cloud_onboarding(&auth::PendingCloudOnboarding {
        api_url: config.api_url.clone(),
        repo_id: identity.canonical_name.clone(),
        flow_id: "flow-pending".to_string(),
        url: "https://propodus.example.test/handoff?flow=pending".to_string(),
        expires_at: "2099-01-01T00:00:00Z".to_string(),
    })
    .expect("store pending onboarding");

    let transport = NoRequestTransport::default();
    let error = ensure_cloud_session(&config, &identity, transport.clone())
        .expect_err("headless pending onboarding should return a resumable state");
    assert_eq!(
        cloud_auth_diagnostic(&error).unwrap().status,
        CloudAuthStatus::OnboardingPending
    );
    assert_eq!(*transport.calls.lock().unwrap(), 0);
    assert!(auth::load_pending_cloud_onboarding().unwrap().is_some());

    unsafe {
        match old_data_home {
            Some(value) => std::env::set_var("XDG_DATA_HOME", value),
            None => std::env::remove_var("XDG_DATA_HOME"),
        }
        match old_token {
            Some(value) => std::env::set_var(auth::CLOUD_ACCESS_TOKEN_ENV, value),
            None => std::env::remove_var(auth::CLOUD_ACCESS_TOKEN_ENV),
        }
        match old_headless {
            Some(value) => std::env::set_var("DECAPOD_HEADLESS", value),
            None => std::env::remove_var("DECAPOD_HEADLESS"),
        }
    }
}

#[test]
fn one_time_onboarding_and_session_exchange_persist_machine_session() {
    let _lock = auth_env_lock();
    let data_home = tempfile::tempdir().expect("data home");
    let old_data_home = std::env::var_os("XDG_DATA_HOME");
    let old_token = std::env::var_os(auth::CLOUD_ACCESS_TOKEN_ENV);
    unsafe {
        std::env::set_var("XDG_DATA_HOME", data_home.path());
        std::env::remove_var(auth::CLOUD_ACCESS_TOKEN_ENV);
    }

    let identity = RepositoryIdentity {
        canonical_name: "DecapodLabs/decapod".to_string(),
        owner: "DecapodLabs".to_string(),
        repository: "decapod".to_string(),
        remote_url: "git@github.com:DecapodLabs/decapod.git".to_string(),
    };
    let config = PropodusConfig {
        api_url: "https://propodus.example.test".to_string(),
        repo_id: identity.canonical_name.clone(),
    };
    let transport = AuthorizedExchangeTransport::default();
    let credential = complete_cloud_onboarding_with_mode(
        &config,
        &identity,
        transport.clone(),
        false,
        true,
        &auth::CloudSessionStore::legacy().unwrap(),
    )
    .expect("authorized onboarding should complete");
    assert_eq!(credential.token, "access-after-exchange");
    assert_eq!(
        auth::load_machine_session().unwrap().unwrap().token,
        "access-after-exchange"
    );
    assert!(auth::load_pending_cloud_onboarding().unwrap().is_none());
    let calls = transport.calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 4);
    assert!(calls[0].ends_with("POST https://propodus.example.test/api/onboarding/start"));
    assert!(calls[1].contains("GET https://propodus.example.test/api/onboarding/status"));
    assert!(calls[2].ends_with("POST https://propodus.example.test/api/onboarding/exchange"));
    assert!(calls[3].ends_with("POST https://propodus.example.test/api/auth/session/exchange"));
    let files: Vec<_> = std::fs::read_dir(data_home.path().join("decapod"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert!(
        !files
            .iter()
            .any(|name| name.to_string_lossy().contains("tmp"))
    );

    unsafe {
        match old_data_home {
            Some(value) => std::env::set_var("XDG_DATA_HOME", value),
            None => std::env::remove_var("XDG_DATA_HOME"),
        }
        match old_token {
            Some(value) => std::env::set_var(auth::CLOUD_ACCESS_TOKEN_ENV, value),
            None => std::env::remove_var(auth::CLOUD_ACCESS_TOKEN_ENV),
        }
    }
}

#[test]
fn noninteractive_first_use_persists_handoff_and_returns_pending() {
    let _lock = auth_env_lock();
    let data_home = tempfile::tempdir().expect("data home");
    let old_data_home = std::env::var_os("XDG_DATA_HOME");
    let old_token = std::env::var_os(auth::CLOUD_ACCESS_TOKEN_ENV);
    let old_headless = std::env::var_os("DECAPOD_HEADLESS");
    unsafe {
        std::env::set_var("XDG_DATA_HOME", data_home.path());
        std::env::remove_var(auth::CLOUD_ACCESS_TOKEN_ENV);
        std::env::set_var("DECAPOD_HEADLESS", "1");
    }

    let identity = RepositoryIdentity {
        canonical_name: "DecapodLabs/decapod".to_string(),
        owner: "DecapodLabs".to_string(),
        repository: "decapod".to_string(),
        remote_url: "git@github.com:DecapodLabs/decapod.git".to_string(),
    };
    let config = PropodusConfig {
        api_url: "https://propodus.example.test".to_string(),
        repo_id: identity.canonical_name.clone(),
    };
    let error = ensure_cloud_session(&config, &identity, OnboardingStartTransport)
        .expect_err("noninteractive onboarding must pause for the human handoff");
    assert_eq!(
        cloud_auth_diagnostic(&error).unwrap().status,
        CloudAuthStatus::NonInteractive
    );
    assert!(
        data_home.path().join("decapod/onboarding.json").is_file(),
        "handoff custody must be machine-local"
    );
    assert!(!error.to_string().contains("flow-opaque"));
    assert!(!error.to_string().contains("Bearer"));

    unsafe {
        match old_data_home {
            Some(value) => std::env::set_var("XDG_DATA_HOME", value),
            None => std::env::remove_var("XDG_DATA_HOME"),
        }
        match old_token {
            Some(value) => std::env::set_var(auth::CLOUD_ACCESS_TOKEN_ENV, value),
            None => std::env::remove_var(auth::CLOUD_ACCESS_TOKEN_ENV),
        }
        match old_headless {
            Some(value) => std::env::set_var("DECAPOD_HEADLESS", value),
            None => std::env::remove_var("DECAPOD_HEADLESS"),
        }
    }
}

#[test]
fn expired_machine_session_refreshes_without_human_interaction() {
    let _lock = auth_env_lock();
    let data_home = tempfile::tempdir().expect("data home");
    let old_data_home = std::env::var_os("XDG_DATA_HOME");
    let old_token = std::env::var_os(auth::CLOUD_ACCESS_TOKEN_ENV);
    unsafe {
        std::env::set_var("XDG_DATA_HOME", data_home.path());
        std::env::remove_var(auth::CLOUD_ACCESS_TOKEN_ENV);
    }

    auth::store_machine_session(&CloudSession {
        access_token: "expired-access".to_string(),
        refresh_token: Some("refresh-token".to_string()),
        session_id: Some("session-id".to_string()),
        expires_at: Some("2000-01-01T00:00:00Z".to_string()),
    })
    .expect("store expired machine session");
    let identity = RepositoryIdentity {
        canonical_name: "DecapodLabs/decapod".to_string(),
        owner: "DecapodLabs".to_string(),
        repository: "decapod".to_string(),
        remote_url: "git@github.com:DecapodLabs/decapod.git".to_string(),
    };
    let config = PropodusConfig {
        api_url: "https://propodus.example.test".to_string(),
        repo_id: identity.canonical_name.clone(),
    };
    let credential = ensure_cloud_session(&config, &identity, RefreshTransport)
        .expect("expired machine session should refresh");
    assert_eq!(credential.token, "refreshed-access");
    assert_eq!(credential.source, auth::CredentialSource::MachineFile);
    assert_eq!(auth::load_pending_cloud_onboarding().unwrap(), None);
    let stored = std::fs::read_to_string(data_home.path().join("decapod/session_token.json"))
        .expect("rotated machine session");
    assert!(stored.contains("refreshed-access"));
    assert!(stored.contains("refreshed-refresh"));
    assert!(
        !std::fs::read_dir(data_home.path().join("decapod"))
            .unwrap()
            .any(|entry| entry.unwrap().file_name().to_string_lossy().contains("tmp"))
    );

    unsafe {
        match old_data_home {
            Some(value) => std::env::set_var("XDG_DATA_HOME", value),
            None => std::env::remove_var("XDG_DATA_HOME"),
        }
        match old_token {
            Some(value) => std::env::set_var(auth::CLOUD_ACCESS_TOKEN_ENV, value),
            None => std::env::remove_var(auth::CLOUD_ACCESS_TOKEN_ENV),
        }
    }
}

#[test]
fn supabase_auth_stdin_config_escapes_directives_and_rejects_file_inputs() {
    let body =
        serde_json::json!({"refresh_token": "synthetic-quote\"slash\\newline\nsecret"}).to_string();
    let config = private_curl_config("synthetic-bearer", Some(body.as_bytes())).unwrap();
    assert_eq!(
        config.lines().count(),
        2,
        "secret values cannot add curl directives"
    );
    assert!(config.starts_with("header = \"Authorization: Bearer synthetic-bearer\"\n"));
    assert!(config.contains("\\\"refresh_token\\\""));
    assert!(private_curl_config("token\nheader=injected", None).is_err());
    assert!(private_curl_config("token", Some(b"@/private/file")).is_err());
    assert!(private_curl_config("token", Some(&[0xff])).is_err());
    let transport = CurlTransport::for_datastore(crate::core::backend::CloudDatastore::Supabase);
    assert!(transport.private_stdin);
    assert!(!transport.follow_redirects);
}

#[test]
fn supabase_auth_error_bodies_never_echo_remote_messages_or_unknown_codes() {
    for status in [301, 307, 400, 401, 403, 404, 409, 500] {
        let raw =
            br#"{"error":{"code":"synthetic-secret-code","message":"synthetic-secret-token"}}"#;
        let safe = safe_auth_error_body(raw, status);
        assert!(!String::from_utf8_lossy(&safe).contains("synthetic-secret"));
    }
    let expired = safe_auth_error_body(
        br#"{"error":{"code":"session_expired","message":"synthetic-secret"}}"#,
        401,
    );
    assert!(String::from_utf8_lossy(&expired).contains("session_expired"));
    assert!(!String::from_utf8_lossy(&expired).contains("synthetic-secret"));
}

#[test]
fn legacy_todo_constructors_reject_supabase_before_credential_lookup() {
    let runtime = CloudRuntimeConfig {
        provider: "vercel".to_string(),
        api_url: "https://service.example.test".to_string(),
        datastore: "supabase".to_string(),
    };
    let identity = crate::core::repo_identity::resolve_repository_identity_from_remote(
        "https://github.com/example/project.git",
    )
    .unwrap();
    assert!(matches!(
        PropodusClient::from_cloud_config(&runtime, &identity),
        Err(PropodusClientError::Configuration(_))
    ));
    assert!(matches!(
        PropodusClient::from_dogfood_cloud_config(&runtime, &identity),
        Err(PropodusClientError::Configuration(_))
    ));
}

#[test]
fn supabase_session_helper_validates_its_own_endpoint_before_credential_access() {
    let identity = crate::core::repo_identity::resolve_repository_identity_from_remote(
        "https://github.com/example/project.git",
    )
    .unwrap();
    for endpoint in [
        "http://remote.example.test",
        "https://user:synthetic-secret@service.example.test",
        "postgres://user:synthetic-secret@db.example.test/db",
    ] {
        let config = PropodusConfig {
            api_url: endpoint.to_string(),
            repo_id: identity.canonical_name.clone(),
        };
        let error = ensure_cloud_session_for_datastore(
            &config,
            &identity,
            crate::core::backend::CloudDatastore::Supabase,
        )
        .unwrap_err();
        assert!(matches!(error, PropodusClientError::Configuration(_)));
        assert!(!error.to_string().contains("synthetic-secret"));
    }
}

#[test]
fn client_debug_redacts_credentials_and_endpoint_without_transport_debug() {
    let client = PropodusClient {
        api_url: "https://private-service.example.test".to_string(),
        repo_id: "example/project".to_string(),
        credential: "synthetic-private-session".to_string(),
        transport: NoRequestTransport::default(),
    };
    let diagnostic = format!("{client:?}");
    assert!(diagnostic.contains("example/project"));
    assert!(diagnostic.contains("[REDACTED]"));
    assert!(!diagnostic.contains("synthetic-private-session"));
    assert!(!diagnostic.contains("private-service.example.test"));
}

#[test]
fn malformed_successful_authentication_responses_have_safe_decode_diagnostics() {
    for response in [
        br#""synthetic-private-response""#.as_slice(),
        br#"{"credentials":{"access_token":123,"refresh_token":"synthetic-private-response"}}"#
            .as_slice(),
        br#"{"credentials":"synthetic-private-response"}"#.as_slice(),
    ] {
        let error = match decode_json::<CloudSessionExchangeResponse>(response) {
            Ok(_) => panic!("malformed authentication response must fail"),
            Err(error) => error,
        };
        assert!(matches!(error, PropodusClientError::Decode(_)));
        assert!(!error.to_string().contains("synthetic-private-response"));
        assert!(!format!("{error:?}").contains("synthetic-private-response"));
    }
}

#[derive(Clone, Default)]
struct PaginatedCloudStoreTransport {
    calls: Arc<Mutex<Vec<(String, String)>>>,
}

impl PropodusTransport for PaginatedCloudStoreTransport {
    fn request(
        &self,
        _method: &str,
        _url: &str,
        _bearer: &str,
        _body: Option<&[u8]>,
    ) -> Result<PropodusHttpResponse, PropodusClientError> {
        unreachable!("uses request_with_diagnostics")
    }

    fn request_with_diagnostics(
        &self,
        method: &str,
        url: &str,
        _bearer: &str,
        _body: Option<&[u8]>,
    ) -> Result<(PropodusHttpResponse, CloudDiagnosticHeaders), PropodusClientError> {
        self.calls
            .lock()
            .unwrap()
            .push((method.to_string(), url.to_string()));
        if method == "GET" && url.contains("/api/todos") {
            let body = if url.contains("cursor=page-2") {
                serde_json::json!({
                    "contract": "decapod.cloud.store",
                    "version": "v1",
                    "ok": true,
                    "items": [{
                        "id": "cloud-2",
                        "repo_id": "DecapodLabs/decapod",
                        "title": "Second page item",
                        "status": "completed"
                    }],
                    "cursor": "page-2",
                    "has_more": false
                })
            } else {
                serde_json::json!({
                    "contract": "decapod.cloud.store",
                    "version": "v1",
                    "ok": true,
                    "items": [{
                        "id": "cloud-1",
                        "repo_id": "DecapodLabs/decapod",
                        "title": "First page item",
                        "status": "open"
                    }],
                    "next_cursor": "page-2",
                    "has_more": true
                })
            };
            return Ok((
                PropodusHttpResponse {
                    status: 200,
                    body: serde_json::to_vec(&body).unwrap(),
                },
                CloudDiagnosticHeaders {
                    contract: Some("decapod.cloud.store".to_string()),
                    contract_version: Some("v1".to_string()),
                    request_id: Some("req-page".to_string()),
                    ..Default::default()
                },
            ));
        }
        if method == "POST" && url.ends_with("/api/todos") {
            let body = serde_json::json!({
                "contract": "decapod.cloud.store",
                "version": "v1",
                "ok": true,
                "item": {
                    "id": "cloud-3",
                    "repo_id": "DecapodLabs/decapod",
                    "title": "Created item",
                    "status": "open"
                }
            });
            return Ok((
                PropodusHttpResponse {
                    status: 201,
                    body: serde_json::to_vec(&body).unwrap(),
                },
                CloudDiagnosticHeaders::default(),
            ));
        }
        Err(PropodusClientError::Validation(
            "unexpected request".to_string(),
        ))
    }
}

#[test]
fn cloud_store_v1_cursor_and_contract_envelopes_are_supported() {
    let config = PropodusConfig {
        api_url: "https://cloud.example.test".to_string(),
        repo_id: "DecapodLabs/decapod".to_string(),
    };
    let transport = PaginatedCloudStoreTransport::default();
    let client = PropodusClient::with_transport(&config, "opaque-bearer", transport.clone())
        .expect("client");

    let page1 = client.list_todos_page(None).expect("page 1");
    assert_eq!(page1.contract, CLOUD_STORE_CONTRACT_ID);
    assert_eq!(page1.contract_version, CLOUD_STORE_CONTRACT_VERSION);
    assert_eq!(page1.next_cursor.as_deref(), Some("page-2"));
    assert!(page1.has_more);
    assert_eq!(page1.todos.len(), 1);

    let all = client.list_todos().expect("paginated list");
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].id, "cloud-1");
    assert_eq!(all[1].id, "cloud-2");

    let created = client
        .create_todo("Created item", None, Some("agy-decapod-brand"))
        .expect("create item envelope");
    assert_eq!(created.id, "cloud-3");
    let task = to_storage_task(created);
    assert_eq!(task.category, "cloud");
}

#[test]
fn decapod_cloud_diagnostic_headers_are_parsed_bounded_and_redacted() {
    let long_req_id = "r".repeat(400);
    let raw = format!(
        "HTTP/1.1 307 Redirect\r\nDecapod-Cloud-Request-Id: stale-hop\r\n\r\nHTTP/1.1 200 OK\r\nDecapod-Cloud-Contract: decapod.cloud.store\r\nDecapod-Cloud-Contract-Version: v1\r\nDecapod-Cloud-Deprecation: legacy-route\r\nDecapod-Cloud-Sunset: 2027-01-01T00:00:00Z\r\nDecapod-Cloud-Request-Id: {long_req_id}\r\nDecapod-Cloud-Trace-Id: Bearer should-not-appear\r\nDecapod-Cloud-Status: ok\r\n\r\n"
    );
    let parsed = parse_cloud_diagnostic_header_block(&raw);
    assert_eq!(parsed.contract.as_deref(), Some("decapod.cloud.store"));
    assert_eq!(parsed.contract_version.as_deref(), Some("v1"));
    assert_eq!(parsed.deprecation.as_deref(), Some("legacy-route"));
    assert_eq!(parsed.sunset.as_deref(), Some("2027-01-01T00:00:00Z"));
    assert_eq!(parsed.status.as_deref(), Some("ok"));
    assert_eq!(parsed.request_id.as_ref().map(String::len), Some(256));
    assert_eq!(parsed.trace_id.as_deref(), Some("[REDACTED]"));

    let err = map_http_error_with_headers(
        PropodusHttpResponse {
            status: 403,
            body: br#"{"contract":"decapod.cloud.store","version":"v1","error":{"code":"forbidden","message":"access denied"}}"#.to_vec(),
        },
        &CloudDiagnosticHeaders {
            request_id: Some("req-403".to_string()),
            ..Default::default()
        },
    );
    let rendered = err.to_string();
    assert!(rendered.starts_with("Darkmatter service error"));
    assert!(rendered.contains("req-403"));
    assert!(!rendered.contains("Propodus"));
}

#[cfg(feature = "supabase-cloud")]
#[test]
fn cloud_response_metadata_deprecation_and_sunset_warnings_are_bounded() {
    let meta = memoria_core::data_handler::CloudResponseMetadata::default();
    let empty = warnings_from_cloud_metadata(&meta);
    assert!(empty.is_empty());

    // Without mutating private fields of CloudResponseMetadata, verify direct
    // deprecation/sunset header parsing integration produces bounded messages.
    let parsed = parse_cloud_diagnostic_headers([
        ("Deprecation", "true"),
        ("Sunset", "2027-06-01T00:00:00Z"),
        ("Decapod-Cloud-Deprecation", "v0-compat"),
        ("Decapod-Cloud-Notice", "Bearer should-redact"),
    ]);
    assert_eq!(parsed.deprecation.as_deref(), Some("v0-compat"));
    assert_eq!(parsed.sunset.as_deref(), Some("2027-06-01T00:00:00Z"));
}

#[cfg(feature = "supabase-cloud")]
#[test]
fn cloud_client_transport_error_maps_quota_overage_and_provider_disabled_codes() {
    use crate::core::cloud_client::transport_error;
    use crate::core::error::{CloudAuthStatus, DecapodError};
    use memoria_core::data_handler::{AdapterErrorKind, DactylError};

    let cases = [
        (
            AdapterErrorKind::RateLimited,
            "quota_exceeded",
            CloudAuthStatus::QuotaExceeded,
        ),
        (
            AdapterErrorKind::RateLimited,
            "overage_cap_exhausted",
            CloudAuthStatus::OverageCapExhausted,
        ),
        (
            AdapterErrorKind::Authorization,
            "provider_disabled",
            CloudAuthStatus::ProviderDisabled,
        ),
    ];

    for (kind, code, expected_status) in cases {
        let err = transport_error(DactylError::Adapter {
            kind,
            code: Some(code.to_string()),
            message: "secret internal detail".to_string(),
        });
        match err {
            DecapodError::CloudAuth(diag) => {
                assert_eq!(diag.status, expected_status);
                assert!(!diag.message.contains("secret internal detail"));
                assert!(!diag.next_action.contains("secret internal detail"));
            }
            other => panic!("expected CloudAuth for {code}, got {other:?}"),
        }
    }
}

#[test]
fn cloud_todo_diagnostic_and_failure_kind_propagate_p0_onboarding_states() {
    use crate::core::cloud_todo_operation::{
        Diagnostic, FailureKind, OperationRecord, Outcome, failure_kind, fingerprint,
    };
    use crate::core::error::{CloudAuthDiagnostic, CloudAuthStatus, DecapodError};

    let kind_for = |status| {
        failure_kind(&DecapodError::CloudAuth(CloudAuthDiagnostic::new(
            status, "detail", "next",
        )))
    };

    assert_eq!(
        kind_for(CloudAuthStatus::PaymentRequired),
        FailureKind::Authorization
    );
    assert_eq!(
        kind_for(CloudAuthStatus::AdminApprovalRequired),
        FailureKind::Authorization
    );
    assert_eq!(
        kind_for(CloudAuthStatus::OrganizationAlreadyEnrolled),
        FailureKind::Authorization
    );
    assert_eq!(
        kind_for(CloudAuthStatus::PendingFulfillment),
        FailureKind::OnboardingPending
    );
    assert_eq!(
        kind_for(CloudAuthStatus::RegistrationRequired),
        FailureKind::Authentication
    );
    assert_eq!(
        kind_for(CloudAuthStatus::ProviderLinkStepupRequired),
        FailureKind::Authentication
    );

    let record = OperationRecord::new(
        fingerprint(
            "https://service.example",
            "DecapodLabs/decapod",
            &serde_json::json!({"title": "Enroll"}),
        ),
        None,
    )
    .expect("operation record");
    let mut diag = Diagnostic::new(
        &record,
        Outcome::BlockedBeforeSubmit,
        FailureKind::Authorization,
    );
    diag.enrollment_url =
        Some("https://decapodlabs.ai/darkmatter/?repo=DecapodLabs%2Fdecapod".into());

    let text = diag.to_string();
    assert!(
        text.contains("; enroll: https://decapodlabs.ai/darkmatter/?repo=DecapodLabs%2Fdecapod")
    );
    let json = serde_json::to_value(&diag).expect("diagnostic json");
    assert_eq!(
        json["enrollment_url"],
        "https://decapodlabs.ai/darkmatter/?repo=DecapodLabs%2Fdecapod"
    );
    assert_eq!(json["retryable"], false);

    let pending_diag = Diagnostic::new(
        &record,
        Outcome::BlockedBeforeSubmit,
        FailureKind::OnboardingPending,
    );
    assert!(pending_diag.retryable);
}
