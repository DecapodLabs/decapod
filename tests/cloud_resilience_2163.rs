//! Comprehensive Cloud resilience proofs for DecapodLabs/decapod#2163:
//! preserve governed work through temporary Cloud unavailability and recovery.
//!
//! Uses only portable service terminology and local loopback fixtures.
// Dedicated fixture threads intentionally use bounded synchronous sockets.
#![allow(clippy::disallowed_types)]

use decapod::core::cloud_client::{transport_error_for_operation, transport_error_for_read};
use decapod::core::error::{CloudAuthErrorCode, CloudAuthStatus, CloudFailureClass, DecapodError};
use decapod::core::propodus::{
    CloudDiagnosticHeaders, PropodusClient, PropodusClientError, PropodusConfig,
    PropodusHttpResponse, PropodusTransport, parse_bounded_retry_after_seconds,
    parse_cloud_diagnostic_header_block,
};
use decapod::core::rpc;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const FORBIDDEN_INTERNAL_TERMS: &[&str] = &[
    "\u{2014}",
    "pooler.supabase",
    "secret-internal-provider",
    "margin_formula",
];

fn assert_sanitized_portable_text(text: &str) {
    for forbidden in FORBIDDEN_INTERNAL_TERMS {
        assert!(
            !text.contains(forbidden),
            "diagnostic leaked forbidden term `{forbidden}`: {text}"
        );
    }
}

#[test]
fn retry_after_header_bounds_and_malformed_rejection() {
    assert_eq!(parse_bounded_retry_after_seconds("30"), Some(30));
    assert_eq!(
        parse_bounded_retry_after_seconds("999999"),
        Some(memoria_core::data_handler::MAX_RETRY_AFTER_SECONDS)
    );
    assert_eq!(parse_bounded_retry_after_seconds("0"), None);
    assert_eq!(parse_bounded_retry_after_seconds("-5"), None);
    assert_eq!(parse_bounded_retry_after_seconds("not-a-number"), None);
    assert_eq!(parse_bounded_retry_after_seconds(""), None);

    let parsed = parse_cloud_diagnostic_header_block(
        "HTTP/1.1 503 Service Unavailable\r\nRetry-After: 45\r\nDecapod-Cloud-Request-Id: req-maint-45\r\n\r\n",
    );
    assert_eq!(parsed.retry_after_seconds, Some(45));
    assert_eq!(parsed.request_id.as_deref(), Some("req-maint-45"));

    let malformed = parse_cloud_diagnostic_header_block(
        "HTTP/1.1 503 Service Unavailable\r\nRetry-After: bogus-header\r\n\r\n",
    );
    assert_eq!(malformed.retry_after_seconds, None);
}

#[test]
fn uncertain_mutations_require_readback_for_transient_service_statuses() {
    use memoria_core::data_handler::{
        AdapterErrorKind, DactylError, OperationKind, ServiceOutcomeClass,
    };

    for operation in [OperationKind::Write, OperationKind::Schema] {
        for status in ["maintenance", "service_unavailable"] {
            let error = DactylError::Adapter {
                kind: AdapterErrorKind::Unavailable,
                code: Some(status.into()),
                message: "remote post-send failure (commit outcome uncertain): fixture operation"
                    .into(),
            };
            assert_eq!(
                error
                    .operational_disposition_with_context(operation, None, None)
                    .outcome_class(),
                ServiceOutcomeClass::UncertainOutcome
            );
            let result = transport_error_for_operation(error, None, operation);
            let DecapodError::CloudAuth(diagnostic) = result else {
                panic!("expected a structured Cloud diagnostic for {status}");
            };
            assert_eq!(
                diagnostic.effective_failure_class(),
                CloudFailureClass::UnknownMutationOutcome,
                "{status}"
            );
            assert_eq!(diagnostic.readback_required, Some(true), "{status}");
        }
    }
}

#[test]
fn transport_and_rpc_error_classification_parity_across_all_six_classes() {
    use memoria_core::data_handler::{AdapterErrorKind, DactylError, OperationKind};

    // 1. Resource limit (quota/capacity): never blind retry.
    let resource_limit = transport_error_for_operation(
        DactylError::Adapter {
            kind: AdapterErrorKind::Quota,
            code: Some("quota_exceeded".into()),
            message: "secret-internal-provider quota detail".into(),
        },
        Some("example/repo"),
        OperationKind::Write,
    );
    let DecapodError::CloudAuth(diag) = resource_limit else {
        panic!("expected CloudAuth diagnostic");
    };
    assert_eq!(
        diag.effective_failure_class(),
        CloudFailureClass::ResourceLimit
    );
    assert_eq!(diag.error_code, Some(CloudAuthErrorCode::ResourceLimit));
    assert_sanitized_portable_text(&diag.message);
    assert_sanitized_portable_text(&diag.next_action);
    assert!(diag.enrollment_url.is_none());

    let rpc_limit = rpc::error_response(
        "req-limit".into(),
        "cloud.invites".into(),
        json!({}),
        "resource_limit".into(),
        diag.message.clone(),
        None,
        vec![],
    );
    let limit_details = rpc_limit.error.as_ref().unwrap().details.as_ref().unwrap();
    assert_eq!(limit_details["failure_class"], "resource_limit");
    assert_eq!(limit_details["retry_safe"], false);
    assert!(rpc_limit.allowed_next_ops.is_empty());

    // 2. Authorization denied vs authentication required: fail closed, no auto-renewal.
    let authz = transport_error_for_operation(
        DactylError::Adapter {
            kind: AdapterErrorKind::Authorization,
            code: Some("repository_not_authorized".into()),
            message: "secret-internal-provider authz".into(),
        },
        Some("example/repo"),
        OperationKind::Write,
    );
    let DecapodError::CloudAuth(authz_diag) = authz else {
        panic!("expected CloudAuth diagnostic");
    };
    assert_eq!(
        authz_diag.effective_failure_class(),
        CloudFailureClass::AuthorizationDenied
    );
    assert_sanitized_portable_text(&authz_diag.message);

    let authn = transport_error_for_operation(
        DactylError::Adapter {
            kind: AdapterErrorKind::Authentication,
            code: Some("session_revoked".into()),
            message: "secret-internal-provider revoked".into(),
        },
        Some("example/repo"),
        OperationKind::Read,
    );
    let DecapodError::CloudAuth(authn_diag) = authn else {
        panic!("expected CloudAuth diagnostic");
    };
    assert_eq!(
        authn_diag.effective_failure_class(),
        CloudFailureClass::AuthenticationRequired
    );
    assert_eq!(authn_diag.status, CloudAuthStatus::Revoked);

    // 3. Maintenance & service unavailable: preserve Cloud backend & session, never prompt re-enrollment.
    let maint = transport_error_for_operation(
        DactylError::Adapter {
            kind: AdapterErrorKind::Unavailable,
            code: Some("maintenance".into()),
            message: "scheduled maintenance".into(),
        },
        Some("example/repo"),
        OperationKind::Write,
    );
    let DecapodError::CloudAuth(maint_diag) = maint else {
        panic!("expected CloudAuth diagnostic");
    };
    assert_eq!(
        maint_diag.effective_failure_class(),
        CloudFailureClass::Maintenance
    );
    assert_eq!(maint_diag.error_code, Some(CloudAuthErrorCode::Maintenance));
    assert!(maint_diag.enrollment_url.is_none());
    assert!(maint_diag.authorization_url.is_none());
    assert!(maint_diag.message.contains("preserved"));
    assert_sanitized_portable_text(&maint_diag.message);
    assert_sanitized_portable_text(&maint_diag.next_action);

    // 4. Retryable read: read timeout/unavailable maps to RetryableRead, never OutcomeUnknown.
    let read_unavail = transport_error_for_read(
        DactylError::Adapter {
            kind: AdapterErrorKind::Unavailable,
            code: None,
            message: "temporary upstream unavailable".into(),
        },
        Some("example/repo"),
    );
    let DecapodError::CloudAuth(read_diag) = read_unavail else {
        panic!("expected CloudAuth diagnostic");
    };
    assert_eq!(
        read_diag.effective_failure_class(),
        CloudFailureClass::RetryableRead
    );
    assert!(read_diag.readback_required.is_none());

    // 5. State conflict: fails closed with StateConflict.
    let conflict = transport_error_for_operation(
        DactylError::Adapter {
            kind: AdapterErrorKind::Conflict,
            code: Some("version_conflict".into()),
            message: "optimistic version conflict".into(),
        },
        Some("example/repo"),
        OperationKind::Write,
    );
    let DecapodError::CloudAuth(conflict_diag) = conflict else {
        panic!("expected CloudAuth diagnostic");
    };
    assert_eq!(
        conflict_diag.effective_failure_class(),
        CloudFailureClass::StateConflict
    );

    // 6. Unknown mutation outcome: post-dispatch failure sets UnknownMutationOutcome + readback_required.
    let unknown = transport_error_for_operation(
        DactylError::Adapter {
            kind: AdapterErrorKind::Timeout,
            code: None,
            message: "remote post-send failure (commit outcome uncertain): connection reset".into(),
        },
        Some("example/repo"),
        OperationKind::Write,
    );
    let DecapodError::CloudAuth(unknown_diag) = unknown else {
        panic!("expected CloudAuth diagnostic");
    };
    assert_eq!(unknown_diag.status, CloudAuthStatus::OutcomeUnknown);
    assert_eq!(
        unknown_diag.effective_failure_class(),
        CloudFailureClass::UnknownMutationOutcome
    );
    assert_eq!(unknown_diag.readback_required, Some(true));
    assert_sanitized_portable_text(&unknown_diag.message);
    assert_sanitized_portable_text(&unknown_diag.next_action);
}

type ScriptedPropodusReply =
    Result<(PropodusHttpResponse, CloudDiagnosticHeaders), PropodusClientError>;

#[derive(Clone)]
struct ScriptedPropodusTransport {
    calls: Arc<AtomicUsize>,
    replies: Arc<Mutex<Vec<ScriptedPropodusReply>>>,
}

impl PropodusTransport for ScriptedPropodusTransport {
    fn request(
        &self,
        _method: &str,
        _url: &str,
        _bearer: &str,
        _body: Option<&[u8]>,
    ) -> Result<PropodusHttpResponse, PropodusClientError> {
        unreachable!("request_with_diagnostics is used")
    }

    fn request_with_diagnostics(
        &self,
        _method: &str,
        _url: &str,
        _bearer: &str,
        _body: Option<&[u8]>,
    ) -> Result<(PropodusHttpResponse, CloudDiagnosticHeaders), PropodusClientError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.replies.lock().unwrap().remove(0)
    }
}

#[test]
fn propodus_client_retries_safe_reads_on_503_but_never_retries_mutations_or_limits() {
    let read_calls = Arc::new(AtomicUsize::new(0));
    let read_transport = ScriptedPropodusTransport {
        calls: Arc::clone(&read_calls),
        replies: Arc::new(Mutex::new(vec![
            Ok((
                PropodusHttpResponse {
                    status: 503,
                    body: br#"{"error":{"code":"service_unavailable","message":"temporary"}}"#
                        .to_vec(),
                },
                CloudDiagnosticHeaders::default(),
            )),
            Ok((
                PropodusHttpResponse {
                    status: 200,
                    body: br#"{"ok":true,"todos":[]}"#.to_vec(),
                },
                CloudDiagnosticHeaders::default(),
            )),
        ])),
    };
    let cfg = PropodusConfig {
        api_url: "https://cloud.example".into(),
        repo_id: "example/repo".into(),
    };
    let client = PropodusClient::with_transport(&cfg, "tok", read_transport).unwrap();
    let todos = client.list_todos().expect("GET recovers on bounded retry");
    assert!(todos.is_empty());
    assert_eq!(read_calls.load(Ordering::SeqCst), 2);

    // POST mutation must NEVER retry on 503.
    let write_calls = Arc::new(AtomicUsize::new(0));
    let write_transport = ScriptedPropodusTransport {
        calls: Arc::clone(&write_calls),
        replies: Arc::new(Mutex::new(vec![Ok((
            PropodusHttpResponse {
                status: 503,
                body: br#"{"error":{"code":"maintenance","message":"window"}}"#.to_vec(),
            },
            CloudDiagnosticHeaders {
                retry_after_seconds: Some(30),
                request_id: Some("req-maint-post".into()),
                ..CloudDiagnosticHeaders::default()
            },
        ))])),
    };
    let write_client = PropodusClient::with_transport(&cfg, "tok", write_transport).unwrap();
    let err = write_client
        .create_todo("task title", None, Some("agent"))
        .unwrap_err();
    assert_eq!(write_calls.load(Ordering::SeqCst), 1);
    let PropodusClientError::Authentication(diag) = err else {
        panic!("expected Authentication diagnostic, got {err:?}");
    };
    assert_eq!(
        diag.effective_failure_class(),
        CloudFailureClass::Maintenance
    );
    assert_eq!(diag.retry_after_seconds(), Some(30));
    assert_eq!(diag.request_id(), Some("req-maint-post"));
    assert_sanitized_portable_text(&diag.message);

    // 429 quota_exceeded on GET must NEVER retry (ResourceLimit).
    let limit_calls = Arc::new(AtomicUsize::new(0));
    let limit_transport = ScriptedPropodusTransport {
        calls: Arc::clone(&limit_calls),
        replies: Arc::new(Mutex::new(vec![Ok((
            PropodusHttpResponse {
                status: 429,
                body: br#"{"error":{"code":"quota_exceeded","message":"limit reached"}}"#.to_vec(),
            },
            CloudDiagnosticHeaders::default(),
        ))])),
    };
    let limit_client = PropodusClient::with_transport(&cfg, "tok", limit_transport).unwrap();
    let limit_err = limit_client.list_todos().unwrap_err();
    assert_eq!(limit_calls.load(Ordering::SeqCst), 1);
    let PropodusClientError::Authentication(limit_diag) = limit_err else {
        panic!("expected ResourceLimit diagnostic, got {limit_err:?}");
    };
    assert_eq!(
        limit_diag.effective_failure_class(),
        CloudFailureClass::ResourceLimit
    );
}

#[cfg(feature = "supabase-cloud")]
#[path = "common/cloud_managed.rs"]
mod managed;

#[cfg(feature = "supabase-cloud")]
mod cloud_resilience_e2e {
    use super::{assert_sanitized_portable_text, managed};
    use decapod::core::cloud_proof::{
        CloudControlDenialKind, CustodyBindRequest, CustodyGetRequest, DactylProofControlTransport,
        ProofControlTransport, custody_bind, custody_get,
    };
    use decapod::core::cloud_session::Session;
    use serde_json::{Value, json};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::path::Path;
    use std::process::{Command, Output, Stdio};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;
    use std::time::Duration;
    use tempfile::TempDir;

    const ACCOUNT_ID: &str = "11111111-1111-4111-8111-111111111111";
    const ORG_ID: &str = "22222222-2222-4222-8222-222222222222";
    const REPO_SLUG: &str = "example/resilience-proof";

    #[allow(dead_code)]
    #[derive(Clone, Debug)]
    struct RecordedRequest {
        path: String,
        body: Value,
    }

    struct MockReply {
        status: u16,
        headers: Vec<(String, String)>,
        body: Option<Value>,
        drop_connection: bool,
    }

    impl MockReply {
        fn json(status: u16, body: Value) -> Self {
            Self {
                status,
                headers: Vec::new(),
                body: Some(body),
                drop_connection: false,
            }
        }

        fn with_header(mut self, name: &str, value: &str) -> Self {
            self.headers.push((name.to_owned(), value.to_owned()));
            self
        }

        fn drop_after_read() -> Self {
            Self {
                status: 0,
                headers: Vec::new(),
                body: None,
                drop_connection: true,
            }
        }
    }

    struct MockServer {
        origin: String,
        recorded: Arc<Mutex<Vec<RecordedRequest>>>,
        stop: Arc<AtomicBool>,
        handle: Option<JoinHandle<()>>,
    }

    impl MockServer {
        fn start<F>(handler: F) -> Self
        where
            F: FnMut(&str, &Value, &str) -> MockReply + Send + 'static,
        {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let origin = format!("http://{}", listener.local_addr().unwrap());
            let profile_origin = origin.clone();
            let recorded = Arc::new(Mutex::new(Vec::new()));
            let recorded_ref = Arc::clone(&recorded);
            let stop = Arc::new(AtomicBool::new(false));
            let stop_ref = Arc::clone(&stop);

            let mut handler = handler;
            let handle = std::thread::spawn(move || {
                while !stop_ref.load(Ordering::Relaxed) {
                    let mut stream = match listener.accept() {
                        Ok((stream, _)) => stream,
                        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(5));
                            continue;
                        }
                        Err(err) => panic!("mock listener error: {err}"),
                    };
                    stream.set_nonblocking(false).unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(5)))
                        .unwrap();

                    let mut bytes = Vec::new();
                    let header_end = loop {
                        let mut buf = [0u8; 4096];
                        let n = stream.read(&mut buf).unwrap_or(0);
                        if n == 0 {
                            break None;
                        }
                        bytes.extend_from_slice(&buf[..n]);
                        if let Some(pos) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                            break Some(pos + 4);
                        }
                    };
                    let Some(header_end) = header_end else {
                        continue;
                    };
                    let headers_text = String::from_utf8_lossy(&bytes[..header_end]).to_string();
                    let first_line = headers_text.lines().next().unwrap_or("");
                    let mut parts = first_line.split_whitespace();
                    let method = parts.next().unwrap_or("");
                    let path = parts.next().unwrap_or("");

                    let content_length = headers_text
                        .lines()
                        .find_map(|line| {
                            let (name, val) = line.split_once(':')?;
                            if name.trim().eq_ignore_ascii_case("content-length") {
                                val.trim().parse::<usize>().ok()
                            } else {
                                None
                            }
                        })
                        .unwrap_or(0);
                    while bytes.len() < header_end + content_length {
                        let mut buf = [0u8; 4096];
                        let n = stream.read(&mut buf).unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        bytes.extend_from_slice(&buf[..n]);
                    }
                    let body_slice =
                        &bytes[header_end..(header_end + content_length).min(bytes.len())];

                    if method == "GET"
                        && (path == "/functions/v1/decapod-onboarding/config"
                            || path == "/functions/v1/propodus-onboarding/config")
                    {
                        let body = json!({
                            "version": 1,
                            "project_origin": profile_origin,
                            "publishable_key": "sb_publishable_mock",
                            "schema": "dactyl_api",
                        })
                        .to_string();
                        let _ = write!(
                            stream,
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        continue;
                    }

                    let parsed_body: Value = if body_slice.is_empty() {
                        Value::Null
                    } else {
                        serde_json::from_slice(body_slice).unwrap_or(Value::Null)
                    };
                    recorded_ref.lock().unwrap().push(RecordedRequest {
                        path: path.to_owned(),
                        body: parsed_body.clone(),
                    });

                    let reply = handler(path, &parsed_body, &headers_text);
                    if reply.drop_connection {
                        drop(stream);
                        continue;
                    }
                    let encoded = reply
                        .body
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "{}".to_owned());
                    let mut raw = format!(
                        "HTTP/1.1 {} Mock\r\nContent-Type: application/json\r\nContent-Length: {}\r\n",
                        reply.status,
                        encoded.len()
                    );
                    for (name, val) in reply.headers {
                        raw.push_str(&format!("{name}: {val}\r\n"));
                    }
                    raw.push_str("Connection: close\r\n\r\n");
                    raw.push_str(&encoded);
                    let _ = stream.write_all(raw.as_bytes());
                }
            });

            Self {
                origin,
                recorded,
                stop,
                handle: Some(handle),
            }
        }

        fn recorded(&self) -> Vec<RecordedRequest> {
            self.recorded.lock().unwrap().clone()
        }
    }

    impl Drop for MockServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn setup_cloud_repo() -> TempDir {
        let root = tempfile::tempdir().unwrap();
        for args in [
            vec!["init", "-q"],
            vec![
                "remote",
                "add",
                "origin",
                "https://github.com/example/resilience-proof.git",
            ],
        ] {
            assert!(
                Command::new("git")
                    .args(args)
                    .current_dir(root.path())
                    .status()
                    .unwrap()
                    .success()
            );
        }
        std::fs::create_dir_all(root.path().join(".decapod")).unwrap();
        std::fs::write(
            root.path().join(".decapod/config.toml"),
            "schema_version = \"1.0.0\"\n[init]\ndiagram_style = \"mermaid\"\nentrypoints = []\n[repo]\nbackend = \"cloud\"\n",
        )
        .unwrap();
        root
    }

    fn seed_valid_session(project: &Path, machine: &Path, origin: &str) {
        let future = time::OffsetDateTime::now_utc().unix_timestamp() + 3600;
        managed::seed_ready(
            project,
            machine,
            origin,
            REPO_SLUG,
            Session {
                access_token: managed::ACCESS.into(),
                refresh_token: Some(managed::REFRESH.into()),
                expires_at: future,
            },
        );
    }

    fn seed_expiring_session(project: &Path, machine: &Path, origin: &str) {
        // Within REFRESH_LEAD_SECONDS (60s) so acquire_for_journey attempts token refresh.
        let soon = time::OffsetDateTime::now_utc().unix_timestamp() + 20;
        managed::seed_ready(
            project,
            machine,
            origin,
            REPO_SLUG,
            Session {
                access_token: managed::ACCESS.into(),
                refresh_token: Some(managed::REFRESH.into()),
                expires_at: soon,
            },
        );
    }

    fn run_cli(root: &Path, machine: &Path, origin: &str, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_decapod"))
            .args(args)
            .current_dir(root)
            .env("HOME", machine)
            .env("XDG_CONFIG_HOME", machine.join("config"))
            .env("XDG_DATA_HOME", machine.join("data"))
            .env("DECAPOD_HEADLESS", "1")
            .env("DECAPOD_TEST_MODE", "1")
            .env("DECAPOD_CLOUD_TEST_ORIGIN", origin)
            .env("DECAPOD_CLOUD_AUTH_SCHEME", "bearer")
            .env_remove("DECAPOD_ACCESS_TOKEN")
            .output()
            .unwrap()
    }

    fn run_rpc(root: &Path, machine: &Path, origin: &str, op: &str, params: Value) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_decapod"))
            .args(["rpc", "--stdin"])
            .current_dir(root)
            .env("HOME", machine)
            .env("XDG_CONFIG_HOME", machine.join("config"))
            .env("XDG_DATA_HOME", machine.join("data"))
            .env("DECAPOD_HEADLESS", "1")
            .env("DECAPOD_TEST_MODE", "1")
            .env("DECAPOD_CLOUD_TEST_ORIGIN", origin)
            .env("DECAPOD_CLOUD_AUTH_SCHEME", "bearer")
            .env_remove("DECAPOD_ACCESS_TOKEN")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let req = json!({
            "id": "resilience-rpc-1",
            "op": op,
            "params": params,
        });
        child
            .stdin
            .take()
            .unwrap()
            .write_all(req.to_string().as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }

    fn assert_no_local_sqlite(root: &Path) {
        assert!(
            !root.join(".decapod/data/decapod.db").exists(),
            "Cloud mode must never create .decapod/data/decapod.db"
        );
        assert!(
            !root.join(".decapod/data/todo.db").exists(),
            "Cloud mode must never create .decapod/data/todo.db"
        );
    }

    fn active_orgs_payload() -> Value {
        json!({
            "version": 1,
            "account_id": ACCOUNT_ID,
            "status": "active",
            "backend_authorized": true,
            "project_id": REPO_SLUG,
            "organization_id": ORG_ID,
            "organizations": [{
                "id": ORG_ID,
                "name": "Resilience Org",
                "slug": "resilience-org",
                "role": "owner",
                "admin": true,
                "status": "active"
            }],
            "projects": [{
                "project_id": REPO_SLUG,
                "name": REPO_SLUG,
                "organization_id": ORG_ID
            }]
        })
    }

    #[test]
    fn service_unavailable_before_dispatch_preserves_session_recovers_reads_and_never_creates_sqlite()
     {
        let root = setup_cloud_repo();
        let machine = tempfile::tempdir().unwrap();
        let phase = Arc::new(AtomicUsize::new(0));
        let phase_ref = Arc::clone(&phase);

        let server = MockServer::start(move |path, _body, _headers| {
            let step = phase_ref.fetch_add(1, Ordering::SeqCst);
            if path.contains("account-status") {
                match step {
                    // Attempt 0: transient 503 with malformed Retry-After -> Dactyl bounded read retry recovers on attempt 1!
                    0 => MockReply::json(
                        503,
                        json!({"error":{"code":"service_unavailable","message":"transient transition"}}),
                    )
                    .with_header("Retry-After", "not-a-valid-date"),
                    // Attempt 1: service recovered -> succeeds automatically with existing session!
                    1 => MockReply::json(200, active_orgs_payload()),
                    // Attempts 2..5: sustained maintenance window with oversized Retry-After (clamped to 3600)
                    2..=5 => MockReply::json(
                        503,
                        json!({"error":{"code":"service_unavailable","message":"scheduled maintenance window"}}),
                    )
                    .with_header("Decapod-Cloud-Status", "maintenance")
                    .with_header("Retry-After", "999999")
                    .with_header("Decapod-Cloud-Request-Id", "req-maint-999"),
                    // Recovery after maintenance: existing session resumes automatically!
                    _ => MockReply::json(200, active_orgs_payload()),
                }
            } else {
                MockReply::json(200, active_orgs_payload())
            }
        });

        seed_valid_session(root.path(), machine.path(), &server.origin);

        // 1. Transient 503 on read recovers automatically via Dactyl ReadRetryPolicy::bounded().
        let recovered = run_cli(
            root.path(),
            machine.path(),
            &server.origin,
            &["cloud", "orgs", "--format", "json"],
        );
        assert!(
            recovered.status.success(),
            "expected bounded read retry recovery, stdout={} stderr={}",
            String::from_utf8_lossy(&recovered.stdout),
            String::from_utf8_lossy(&recovered.stderr)
        );
        assert_no_local_sqlite(root.path());

        // 2. Sustained maintenance returns structured Maintenance diagnostic with clamped Retry-After
        //    and ZERO enrollment/purchase/project-reselection prompts.
        let maint_cli = run_cli(
            root.path(),
            machine.path(),
            &server.origin,
            &["cloud", "orgs", "--format", "json"],
        );
        assert!(!maint_cli.status.success());
        let maint_json: Value = serde_json::from_slice(&maint_cli.stdout).unwrap_or_else(|_| {
            panic!(
                "expected JSON diagnostic, stdout={} stderr={}",
                String::from_utf8_lossy(&maint_cli.stdout),
                String::from_utf8_lossy(&maint_cli.stderr)
            )
        });
        assert_eq!(maint_json["failure_class"], "maintenance");
        assert_eq!(
            maint_json["retry_after_seconds"],
            json!(memoria_core::data_handler::MAX_RETRY_AFTER_SECONDS)
        );
        assert!(maint_json.get("enrollment_url").is_none());
        assert!(maint_json.get("authorization_url").is_none());
        assert_sanitized_portable_text(&maint_json.to_string());
        assert_no_local_sqlite(root.path());

        // 3. Once maintenance ends, the EXISTING valid session resumes automatically (no re-login!).
        phase.store(10, Ordering::SeqCst);
        let resumed = run_rpc(
            root.path(),
            machine.path(),
            &server.origin,
            "cloud.orgs",
            json!({}),
        );
        assert!(
            resumed.status.success(),
            "expected automatic session resume after maintenance, stdout={} stderr={}",
            String::from_utf8_lossy(&resumed.stdout),
            String::from_utf8_lossy(&resumed.stderr)
        );
        let resumed_json: Value = serde_json::from_slice(&resumed.stdout).unwrap();
        assert_eq!(resumed_json["success"], true);
        assert_no_local_sqlite(root.path());
    }

    #[test]
    fn refresh_post_dispatch_503_fails_closed_without_replay_while_pre_dispatch_outage_preserves_session()
     {
        let root = setup_cloud_repo();
        let machine = tempfile::tempdir().unwrap();

        // Part A: Pre-dispatch outage (discover/service temporarily down before
        // any refresh token bytes leave the client) MUST preserve the saved
        // session so it refreshes and resumes automatically on recovery!
        let probe = TcpListener::bind("127.0.0.1:0").unwrap();
        let reserved_addr = probe.local_addr().unwrap();
        let offline_origin = format!("http://{reserved_addr}");
        drop(probe);

        seed_expiring_session(root.path(), machine.path(), &offline_origin);
        let offline = run_cli(
            root.path(),
            machine.path(),
            &offline_origin,
            &["cloud", "orgs", "--format", "json"],
        );
        assert!(!offline.status.success());
        let offline_json: Value = serde_json::from_slice(&offline.stdout).unwrap();
        assert_eq!(offline_json["failure_class"], "retryable_read");
        assert_ne!(offline_json["status"], "restart_required");
        assert_no_local_sqlite(root.path());

        // Part B: Post-dispatch 503 on a one-time rotating refresh token MUST
        // fail closed as unknown_mutation_outcome without replaying the token.
        let refresh_attempts = Arc::new(AtomicUsize::new(0));
        let refresh_ref = Arc::clone(&refresh_attempts);
        let server = MockServer::start(move |path, _body, _headers| {
            if path.contains("/auth/v1/token") {
                refresh_ref.fetch_add(1, Ordering::SeqCst);
                MockReply::json(
                    503,
                    json!({"error":{"code":"service_unavailable","message":"gateway timeout"}}),
                )
            } else {
                MockReply::json(200, active_orgs_payload())
            }
        });
        seed_expiring_session(root.path(), machine.path(), &server.origin);
        let uncertain = run_cli(
            root.path(),
            machine.path(),
            &server.origin,
            &["cloud", "orgs", "--format", "json"],
        );
        assert!(!uncertain.status.success());
        let uncertain_json: Value = serde_json::from_slice(&uncertain.stdout).unwrap();
        assert_eq!(uncertain_json["failure_class"], "unknown_mutation_outcome");
        assert_eq!(uncertain_json["readback_required"], true);
        assert_eq!(
            refresh_attempts.load(Ordering::SeqCst),
            1,
            "one-time refresh token must never be blindly replayed after dispatch"
        );
        assert_no_local_sqlite(root.path());
    }

    #[test]
    fn post_commit_lost_ack_fails_closed_as_unknown_outcome_and_reconciles_single_effect() {
        let root = setup_cloud_repo();
        let machine = tempfile::tempdir().unwrap();
        let committed_invites: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
        let invites_ref = Arc::clone(&committed_invites);
        let write_count = Arc::new(AtomicUsize::new(0));
        let write_ref = Arc::clone(&write_count);

        let server = MockServer::start(move |path, body, _headers| {
            if path.contains("account-status") {
                return MockReply::json(200, active_orgs_payload());
            }
            if path.contains("account-register") || path.contains("org-invitations") {
                let op = body.get("operation").and_then(|v| v.as_str()).unwrap_or("");
                if op == "invite" || op == "create_invitation" || op == "create" {
                    write_ref.fetch_add(1, Ordering::SeqCst);
                    invites_ref.lock().unwrap().push(json!({
                        "id": "33333333-3333-4333-8333-333333333333",
                        "organization_id": ORG_ID,
                        "recipient_account_id": body.get("recipient_account_id").cloned().unwrap_or(json!(ACCOUNT_ID)),
                        "status": "pending"
                    }));
                    // Simulate commit followed by lost acknowledgement!
                    return MockReply::drop_after_read();
                }
                if op == "invitations" || op == "list_invitations" || op == "list" {
                    return MockReply::json(
                        200,
                        json!({
                            "version": 1,
                            "organization_id": ORG_ID,
                            "invitations": invites_ref.lock().unwrap().clone(),
                        }),
                    );
                }
            }
            MockReply::json(200, active_orgs_payload())
        });

        seed_valid_session(root.path(), machine.path(), &server.origin);

        // RPC mutation drops after commit -> MUST NOT blind-retry, MUST report unknown_mutation_outcome!
        let rpc_out = run_rpc(
            root.path(),
            machine.path(),
            &server.origin,
            "cloud.invites",
            json!({
                "operation": "create",
                "organization_id": ORG_ID,
                "recipient_account_id": "44444444-4444-4444-8444-444444444444"
            }),
        );
        assert!(!rpc_out.status.success());
        let rpc_json: Value = serde_json::from_slice(&rpc_out.stdout).unwrap();
        assert_eq!(rpc_json["success"], false);
        assert_eq!(rpc_json["error"]["code"], "outcome_unknown");
        assert_eq!(
            rpc_json["error"]["details"]["failure_class"],
            "unknown_mutation_outcome"
        );
        assert_eq!(rpc_json["error"]["details"]["readback_required"], true);
        assert_eq!(
            write_count.load(Ordering::SeqCst),
            1,
            "mutating invite creation must be sent at most once (zero blind replay)"
        );
        assert_sanitized_portable_text(&rpc_json.to_string());
        assert_no_local_sqlite(root.path());

        // Independent authoritative readback confirms exact single committed effect!
        let readback = run_rpc(
            root.path(),
            machine.path(),
            &server.origin,
            "cloud.invites",
            json!({
                "operation": "list",
                "organization_id": ORG_ID
            }),
        );
        assert!(
            readback.status.success(),
            "authoritative readback failed: {}",
            String::from_utf8_lossy(&readback.stderr)
        );
        let readback_json: Value = serde_json::from_slice(&readback.stdout).unwrap();
        let invites = readback_json["result"]["invitations"].as_array().unwrap();
        assert_eq!(invites.len(), 1, "exactly one committed effect must exist");
        assert_eq!(
            invites[0]["recipient_account_id"],
            "44444444-4444-4444-8444-444444444444"
        );
        assert_no_local_sqlite(root.path());
    }

    #[test]
    fn lease_renewal_and_custody_readback_through_interruption_and_recovery() {
        let root = setup_cloud_repo();
        let read_attempts = Arc::new(AtomicUsize::new(0));
        let write_attempts = Arc::new(AtomicUsize::new(0));
        let read_ref = Arc::clone(&read_attempts);
        let write_ref = Arc::clone(&write_attempts);

        let server = MockServer::start(move |path, body, _headers| {
            let req = body
                .get("p_request")
                .or_else(|| body.get("request"))
                .unwrap_or(body);
            if path.ends_with("/propodus_proof_acceptance_v1") {
                let n = write_ref.fetch_add(1, Ordering::SeqCst);
                if n == 0 {
                    // Lost ack after lease bind/renewal commit -> MUST NOT auto-retry!
                    MockReply::drop_after_read()
                } else {
                    MockReply::json(
                        200,
                        json!({
                            "version": 1,
                            "profile": "candidate-acceptance-v1",
                            "status": "custody_bound",
                            "operation_id": req["operation_id"],
                            "project_id": req["project_id"],
                            "task_id": req["task_id"],
                            "workspace_id": req["workspace_id"],
                            "custody_id": req["custody_id"],
                            "task_revision": 2,
                            "fencing_generation": 3,
                            "authority_generation": 1,
                            "expires_at": "2027-01-01T00:00:00Z"
                        }),
                    )
                }
            } else if path.ends_with("/propodus_proof_acceptance_get_v1") {
                let n = read_ref.fetch_add(1, Ordering::SeqCst);
                if n == 0 {
                    // Transient 503 on readback -> bounded ReadRetryPolicy retries & succeeds!
                    MockReply::json(
                        503,
                        json!({"error":{"code":"service_unavailable","message":"transient"}}),
                    )
                } else {
                    MockReply::json(
                        200,
                        json!({
                            "version": 1,
                            "profile": "candidate-acceptance-v1",
                            "status": "custody_current",
                            "project_id": req["project_id"],
                            "task_id": req["task_id"],
                            "workspace_id": req["workspace_id"],
                            "custody_id": req["custody_id"],
                            "task_revision": 2,
                            "fencing_generation": 3,
                            "authority_generation": 1,
                            "expires_at": "2027-01-01T00:00:00Z"
                        }),
                    )
                }
            } else {
                MockReply::json(
                    400,
                    json!({"error":{"code":"invalid_request","message":"unknown"}}),
                )
            }
        });

        let connector = memoria_core::data_handler::CloudConnector::discover(&server.origin)
            .unwrap()
            .with_http_budget(decapod::core::cloud_client::cloud_read_retry_budget())
            .unwrap();
        let transport = DactylProofControlTransport::new(connector, managed::ACCESS.into());

        // 1. Lease bind drops after send -> OutcomeUnknown, sent strictly ONCE.
        let bind_req = CustodyBindRequest {
            project_id: REPO_SLUG.into(),
            operation_id: "op-lease-2163-1".into(),
            task_id: "task-2163".into(),
            workspace_id: "ws-2163".into(),
            custody_id: "cust-2163".into(),
            native_task_version: 1,
            ttl_seconds: 600,
        };
        let bind_err = transport
            .write_control(
                decapod::core::cloud_proof::PROOF_ACCEPTANCE_CONTROL_OP,
                &json!({
                    "version": 1,
                    "action": "custody_bind",
                    "project_id": bind_req.project_id,
                    "operation_id": bind_req.operation_id,
                    "task_id": bind_req.task_id,
                    "workspace_id": bind_req.workspace_id,
                    "custody_id": bind_req.custody_id,
                    "native_task_version": bind_req.native_task_version,
                    "ttl_seconds": bind_req.ttl_seconds,
                }),
            )
            .unwrap_err();
        assert_eq!(bind_err.kind, CloudControlDenialKind::OutcomeUnknown);
        assert_eq!(
            write_attempts.load(Ordering::SeqCst),
            1,
            "lease write must never blind-retry"
        );

        // 2. Authoritative custody readback hits transient 503 and recovers automatically via bounded read retry!
        let receipt = custody_get(
            &transport,
            &CustodyGetRequest {
                project_id: REPO_SLUG.into(),
                task_id: "task-2163".into(),
                workspace_id: "ws-2163".into(),
                custody_id: "cust-2163".into(),
                task_revision: 2,
                fencing_generation: 3,
            },
        )
        .expect("custody readback recovers on bounded read retry");
        assert_eq!(receipt.fencing_generation, 3);
        assert_eq!(read_attempts.load(Ordering::SeqCst), 2);

        // 3. Subsequent lease renewal succeeds cleanly once service is healthy!
        let renewed = custody_bind(&transport, &bind_req).expect("lease renewal recovers");
        assert_eq!(renewed.fencing_generation, 3);
        assert_no_local_sqlite(root.path());
    }

    #[test]
    fn revoked_authority_and_resource_limit_and_conflict_fail_closed_with_cli_rpc_parity() {
        let root = setup_cloud_repo();
        let machine = tempfile::tempdir().unwrap();

        for (case_name, status, code, expected_class, expect_retry_after) in [
            (
                "revoked_session",
                401u16,
                "session_revoked",
                "authentication_required",
                false,
            ),
            (
                "denied_repo",
                403u16,
                "repository_not_authorized",
                "authorization_denied",
                false,
            ),
            (
                "quota_limit",
                429u16,
                "quota_exceeded",
                "resource_limit",
                false,
            ),
            (
                "version_conflict",
                409u16,
                "version_conflict",
                "state_conflict",
                false,
            ),
            (
                "rate_limit_hint",
                429u16,
                "rate_limited",
                "retryable_read",
                true,
            ),
        ] {
            let calls = Arc::new(AtomicUsize::new(0));
            let calls_ref = Arc::clone(&calls);
            let code_owned = code.to_owned();
            let server = MockServer::start(move |_path, _body, _headers| {
                calls_ref.fetch_add(1, Ordering::SeqCst);
                let mut reply = MockReply::json(
                    status,
                    json!({
                        "error": {
                            "code": code_owned,
                            "message": "secret-internal-provider noise"
                        }
                    }),
                );
                if expect_retry_after {
                    reply = reply.with_header("Retry-After", "25");
                }
                reply
            });

            seed_valid_session(root.path(), machine.path(), &server.origin);
            let cli_out = run_cli(
                root.path(),
                machine.path(),
                &server.origin,
                &["cloud", "orgs", "--format", "json"],
            );
            assert!(
                !cli_out.status.success(),
                "{case_name} CLI must fail closed"
            );
            let cli_json: Value = serde_json::from_slice(&cli_out.stdout).unwrap_or_else(|_| {
                panic!(
                    "{case_name} invalid CLI JSON: stdout={} stderr={}",
                    String::from_utf8_lossy(&cli_out.stdout),
                    String::from_utf8_lossy(&cli_out.stderr)
                )
            });
            assert_eq!(
                cli_json["failure_class"], expected_class,
                "CLI failure_class mismatch for {case_name}: {cli_json}"
            );
            assert_sanitized_portable_text(&cli_json.to_string());

            if !expect_retry_after {
                assert_eq!(
                    calls.load(Ordering::SeqCst),
                    1,
                    "{case_name} must fail closed in 1 attempt with zero retries or auto-renewal"
                );
            } else {
                assert_eq!(cli_json["retry_after_seconds"], 25);
            }

            // Re-seed session for RPC parity check (since 401 revoked transitions saved session to RestartRequired).
            seed_valid_session(root.path(), machine.path(), &server.origin);
            let rpc_out = run_rpc(
                root.path(),
                machine.path(),
                &server.origin,
                "cloud.orgs",
                json!({}),
            );
            assert!(
                !rpc_out.status.success(),
                "{case_name} RPC must fail closed"
            );
            let rpc_json: Value = serde_json::from_slice(&rpc_out.stdout).unwrap();
            assert_eq!(rpc_json["success"], false);
            assert_eq!(
                rpc_json["error"]["details"]["failure_class"], expected_class,
                "RPC failure_class parity mismatch for {case_name}: {rpc_json}"
            );
            if expect_retry_after {
                assert_eq!(rpc_json["error"]["details"]["retry_after_seconds"], 25);
            }
            assert_sanitized_portable_text(&rpc_json.to_string());
            assert_no_local_sqlite(root.path());
        }
    }

    #[test]
    fn concurrent_human_and_agent_workflows_bound_retries_and_preserve_zero_sqlite() {
        let root = setup_cloud_repo();
        let machine = tempfile::tempdir().unwrap();
        let outage_active = Arc::new(AtomicBool::new(true));
        let outage_ref = Arc::clone(&outage_active);
        let read_count = Arc::new(AtomicUsize::new(0));
        let read_ref = Arc::clone(&read_count);
        let write_count = Arc::new(AtomicUsize::new(0));
        let write_ref = Arc::clone(&write_count);

        let server = MockServer::start(move |path, body, _headers| {
            let is_write = body
                .get("operation")
                .and_then(|v| v.as_str())
                .is_some_and(|op| op == "create");
            if is_write {
                write_ref.fetch_add(1, Ordering::SeqCst);
                if outage_ref.load(Ordering::SeqCst) {
                    return MockReply::json(
                        503,
                        json!({"error":{"code":"service_unavailable","message":"migration window"}}),
                    )
                    .with_header("Decapod-Cloud-Status", "maintenance")
                    .with_header("Retry-After", "10");
                }
                return MockReply::json(
                    200,
                    json!({
                        "version": 1,
                        "organization_id": ORG_ID,
                        "invitation": {
                            "id": "44444444-4444-4444-8444-444444444444",
                            "status": "pending"
                        }
                    }),
                );
            }
            if path.contains("account-status") {
                read_ref.fetch_add(1, Ordering::SeqCst);
                if outage_ref.load(Ordering::SeqCst) {
                    return MockReply::json(
                        503,
                        json!({"error":{"code":"service_unavailable","message":"migration window"}}),
                    )
                    .with_header("Decapod-Cloud-Status", "maintenance")
                    .with_header("Retry-After", "10");
                }
            }
            MockReply::json(200, active_orgs_payload())
        });

        seed_valid_session(root.path(), machine.path(), &server.origin);

        // Phase 1: Parallel callers hit maintenance outage simultaneously.
        let mut handles = Vec::new();
        for idx in 0..4 {
            let root_path = root.path().to_path_buf();
            let machine_path = machine.path().to_path_buf();
            let origin = server.origin.clone();
            handles.push(std::thread::spawn(move || {
                if idx % 2 == 0 {
                    run_cli(
                        &root_path,
                        &machine_path,
                        &origin,
                        &["cloud", "orgs", "--format", "json"],
                    )
                } else {
                    run_rpc(&root_path, &machine_path, &origin, "cloud.orgs", json!({}))
                }
            }));
        }
        for handle in handles {
            let out = handle.join().unwrap();
            assert!(!out.status.success());
            let parsed: Value = serde_json::from_slice(&out.stdout).unwrap();
            let class = parsed
                .get("failure_class")
                .or_else(|| parsed.pointer("/error/details/failure_class"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            assert_eq!(class, "maintenance");
        }
        // Retry-After=10s exceeds Dactyl's inline read backoff cap, so parallel callers must NOT storm the server!
        assert!(
            read_count.load(Ordering::SeqCst) <= 8,
            "parallel maintenance retries must remain bounded, saw {}",
            read_count.load(Ordering::SeqCst)
        );
        assert_no_local_sqlite(root.path());

        // Phase 2: Service recovers -> parallel human CLI & agent RPC resume automatically with preserved session!
        outage_active.store(false, Ordering::SeqCst);
        let mut recovery_handles = Vec::new();
        for idx in 0..4 {
            let root_path = root.path().to_path_buf();
            let machine_path = machine.path().to_path_buf();
            let origin = server.origin.clone();
            recovery_handles.push(std::thread::spawn(move || {
                if idx % 2 == 0 {
                    run_cli(
                        &root_path,
                        &machine_path,
                        &origin,
                        &["cloud", "orgs", "--format", "json"],
                    )
                } else {
                    run_rpc(&root_path, &machine_path, &origin, "cloud.orgs", json!({}))
                }
            }));
        }
        for handle in recovery_handles {
            let out = handle.join().unwrap();
            assert!(
                out.status.success(),
                "workflow should resume cleanly after recovery, stdout={} stderr={}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
        }
        assert_eq!(write_count.load(Ordering::SeqCst), 0);
        assert!(!server.recorded().is_empty());
        assert_no_local_sqlite(root.path());
    }
}
