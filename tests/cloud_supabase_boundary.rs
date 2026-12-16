//! Local HTTP fixtures. These prove client composition, never PostgreSQL or
//! service authorization. The real service profile lives in supabase_service.rs.
#[path = "common/cloud_managed.rs"]
mod managed;

// The accepted source-CI executor names this existing target explicitly.
// Keep the managed scenarios in its required execution, as well as their
// independently runnable integration target.
#[cfg(feature = "supabase-cloud")]
#[path = "common/cloud_managed_scenarios.rs"]
mod managed_session;

use std::path::Path;
use std::process::{Command, Output};
use tempfile::TempDir;

fn project() -> TempDir {
    let root = tempfile::tempdir().unwrap();
    for args in [
        vec!["init", "-q"],
        vec![
            "remote",
            "add",
            "origin",
            "https://github.com/example/supabase-proof.git",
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
    std::fs::create_dir_all(root.path().join(".decapod/data")).unwrap();
    std::fs::write(root.path().join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n[init]\ndiagram_style = \"mermaid\"\nentrypoints = []\n[repo]\nbackend = \"cloud\"\n"
    ).unwrap();
    root
}

fn command(root: &Path, selector: &str, endpoint: &str, token: Option<&str>) -> Output {
    command_with_args(root, selector, endpoint, token, &["list"])
}

fn command_with_args(
    root: &Path,
    selector: &str,
    endpoint: &str,
    token: Option<&str>,
    args: &[&str],
) -> Output {
    command_with_optional_datastore(root, Some(selector), endpoint, token, args)
}

fn command_with_optional_datastore(
    root: &Path,
    selector: Option<&str>,
    endpoint: &str,
    token: Option<&str>,
    args: &[&str],
) -> Output {
    let machine = TempDir::new().expect("private fixture machine");
    if let Some(token) = token {
        managed::seed_ready(
            root,
            machine.path(),
            endpoint,
            "example/supabase-proof",
            decapod::core::cloud_session::Session {
                access_token: token.into(),
                refresh_token: Some(managed::REFRESH.into()),
                expires_at: time::OffsetDateTime::now_utc().unix_timestamp() + 900,
            },
        );
    }
    let mut command = Command::new(
        std::fs::canonicalize(env!("CARGO_BIN_EXE_decapod"))
            .expect("resolve decapod binary before changing working directory"),
    );
    command
        .arg("todo")
        .args(args)
        .args(["--format", "json"])
        .current_dir(root)
        .env("HOME", machine.path())
        .env("XDG_CONFIG_HOME", machine.path().join("config"))
        .env("XDG_DATA_HOME", machine.path().join("data"))
        .env("DECAPOD_HEADLESS", "1")
        .env("DECAPOD_AGENT_ID", "supabase-proof")
        .env_remove("DECAPOD_CLOUD_AUTH_MODE")
        .env_remove("DECAPOD_VALIDATE_SKIP_GIT_GATES")
        .env_remove("DECAPOD_CLOUD_DATASTORE")
        .env(
            "DECAPOD_PROPODUS_API_URL",
            "https://ignored-legacy.example.test",
        )
        .env("DECAPOD_CLOUD_TEST_ORIGIN", endpoint)
        .env("DECAPOD_TEST_MODE", "1")
        .env_remove("DECAPOD_ACCESS_TOKEN");
    if let Some(selector) = selector {
        command.env("DECAPOD_CLOUD_DATASTORE", selector);
    }
    if token.is_some() {
        command.env(
            "DECAPOD_ACCESS_TOKEN",
            "ambient-token-must-not-be-forwarded",
        );
    }
    command.output().unwrap()
}

fn assert_no_fallback(root: &Path) {
    assert!(!root.join(".decapod/data/decapod.db").exists());
    assert!(!root.join(".decapod/data/todo.db").exists());
}

#[test]
fn legacy_physical_selector_does_not_override_the_logical_cloud_connector() {
    let root = project();
    let output = command(
        root.path(),
        "unsupported-secret-selector",
        "http://127.0.0.1:1",
        Some("synthetic-bearer-secret"),
    );
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    #[cfg(feature = "supabase-cloud")]
    assert!(
        stderr.contains("Darkmatter authentication ProviderUnavailable:"),
        "{stderr}"
    );
    #[cfg(not(feature = "supabase-cloud"))]
    assert!(stderr.contains("supabase-cloud"), "{stderr}");
    assert!(!stderr.contains("unsupported-secret-selector"));
    assert!(!stderr.contains("synthetic-bearer-secret"));
    assert_no_fallback(root.path());
}

#[cfg(not(feature = "supabase-cloud"))]
#[test]
fn feature_disabled_supabase_fails_before_remote_or_local_io() {
    let root = project();
    let output = command(
        root.path(),
        "supabase",
        "http://127.0.0.1:1",
        Some("synthetic-bearer-secret"),
    );
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("supabase-cloud"));
    assert_no_fallback(root.path());
}

#[test]
fn cloud_runtime_deserialization_uses_its_selected_datastore() {
    const CHILD: &str = "DECAPOD_TEST_CLOUD_CONFIG_CHILD";
    if std::env::var_os(CHILD).is_some() {
        use decapod::CloudRuntimeConfig;
        let neon: CloudRuntimeConfig = serde_json::from_str(r#"{"datastore":"neon"}"#).unwrap();
        assert_eq!(neon.datastore, "neon");
        assert!(neon.api_url.is_empty());
        assert!(neon.validate_datastore().is_err());
        let explicit_neon: CloudRuntimeConfig =
            serde_json::from_str(r#"{"datastore":"neon","api_url":"https://cloud.example.test"}"#)
                .unwrap();
        assert!(explicit_neon.validate_datastore().is_ok());
        let supabase: CloudRuntimeConfig =
            serde_json::from_str(r#"{"datastore":"supabase"}"#).unwrap();
        assert_eq!(supabase.datastore, "supabase");
        assert!(supabase.api_url.is_empty());
        assert!(supabase.validate_datastore().is_err());
        let implicit: CloudRuntimeConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(implicit, CloudRuntimeConfig::default());
        assert_eq!(
            implicit.datastore,
            std::env::var("DECAPOD_CLOUD_DATASTORE").unwrap_or_else(|_| "supabase".into())
        );
        return;
    }
    for ambient in [None, Some("neon"), Some("supabase")] {
        let mut child = Command::new(std::env::current_exe().unwrap());
        child
            .args([
                "--exact",
                "cloud_runtime_deserialization_uses_its_selected_datastore",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .env_remove("DECAPOD_CLOUD_API_URL")
            .env_remove("DECAPOD_PROPODUS_API_URL")
            .env_remove("DECAPOD_CLOUD_DATASTORE");
        if let Some(value) = ambient {
            child.env("DECAPOD_CLOUD_DATASTORE", value);
        }
        let output = child.output().unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn logical_cloud_failure_never_requires_a_legacy_endpoint_or_falls_back() {
    let root = project();
    let output = command_with_optional_datastore(
        root.path(),
        None,
        "http://127.0.0.1:1",
        Some("synthetic-bearer-secret"),
        &["list"],
    );
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    #[cfg(feature = "supabase-cloud")]
    assert!(
        error.contains("Darkmatter authentication ProviderUnavailable:"),
        "{error}"
    );
    #[cfg(not(feature = "supabase-cloud"))]
    assert!(error.contains("supabase-cloud"), "{error}");
    assert!(!error.contains("synthetic-bearer-secret"));
    assert_no_fallback(root.path());
}

#[cfg(feature = "supabase-cloud")]
mod enabled {
    use super::*;
    use decapod::core::backend::{BackendRoute, CloudDatastore, StorageContext};
    use decapod::core::dactyl::DactylBridge;
    use decapod::core::repo_identity::resolve_repository_identity_from_remote;
    use serde_json::{Value, json};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread::JoinHandle;
    use std::time::Duration;

    fn server(status: u16, body: Value) -> (String, JoinHandle<Value>) {
        request_server("/query", status, move |_| body)
    }

    fn request_server(
        path: &'static str,
        status: u16,
        response: impl FnOnce(&Value) -> Value + Send + 'static,
    ) -> (String, JoinHandle<Value>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let profile_origin = endpoint.clone();
        let handle = std::thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            let mut response = Some(response);
            loop {
                let (mut stream, _) = loop {
                    match listener.accept() {
                        Ok(stream) => break stream,
                        Err(error)
                            if error.kind() == std::io::ErrorKind::WouldBlock
                                && std::time::Instant::now() < deadline =>
                        {
                            std::thread::sleep(Duration::from_millis(10))
                        }
                        Err(error) => {
                            panic!("fixture received no request within its budget: {error}")
                        }
                    }
                };
                // macOS accepts inherit the listener's nonblocking flag;
                // reads must block within their timeout while headers arrive.
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut bytes = Vec::new();
                let body_start = loop {
                    let mut buffer = [0; 4096];
                    let read = stream.read(&mut buffer).unwrap();
                    assert_ne!(read, 0, "request ended before headers");
                    bytes.extend_from_slice(&buffer[..read]);
                    if let Some(offset) = bytes.windows(4).position(|value| value == b"\r\n\r\n") {
                        break offset + 4;
                    }
                };
                let headers = String::from_utf8_lossy(&bytes[..body_start]).to_lowercase();
                if headers.starts_with("get /functions/v1/decapod-onboarding/config ")
                    || headers.starts_with("get /functions/v1/propodus-onboarding/config ")
                {
                    assert!(!headers.contains("authorization:"));
                    assert!(!headers.contains("apikey:"));
                    let body = json!({"version":1,"project_origin":profile_origin,
                        "publishable_key":"sb_publishable_fixture","schema":"dactyl_api"})
                    .to_string();
                    write!(stream, "HTTP/1.1 200 Fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                    continue;
                }
                if path != "/device-revoke"
                    && (headers.starts_with("post /functions/v1/decapod-onboarding/device-")
                        || headers.starts_with("post /functions/v1/propodus-onboarding/device-"))
                {
                    let body = r#"{"error":{"code":"not_found"}}"#;
                    write!(
                        stream,
                        "HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .unwrap();
                    continue;
                }
                let is_account_status = headers
                    .starts_with("post /functions/v1/decapod-onboarding/account-status ")
                    || headers
                        .starts_with("post /functions/v1/propodus-onboarding/account-status ");
                if is_account_status && path != "/account-status" {
                    let body = json!({
                        "version": 1,
                        "account_id": "00000000-0000-0000-0000-000000000404",
                        "project_id": "example/supabase-proof",
                        "status": "active",
                        "backend_authorized": true
                    })
                    .to_string();
                    write!(
                        stream,
                        "HTTP/1.1 200 Fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .unwrap();
                    continue;
                }
                let rpc = headers.starts_with("post /rest/v1/rpc/");
                let is_query = headers.starts_with("post /query ")
                    || headers.starts_with("post /rest/v1/rpc/dactyl_query_v1 ");
                let is_batch = headers.starts_with("post /batch ")
                    || headers.starts_with("post /rest/v1/rpc/dactyl_batch_v1 ");
                let is_reconciliation = path == "/batch" && is_query;
                assert!(
                    is_reconciliation
                        || (path == "/query" && is_query)
                        || (path == "/batch" && is_batch)
                        || (path == "/account-status"
                            && headers.starts_with(
                                "post /functions/v1/decapod-onboarding/account-status "
                            ))
                        || (path == "/device-revoke"
                            && headers.starts_with(
                                "post /functions/v1/decapod-onboarding/device-revoke "
                            ))
                );
                assert!(headers.contains("authorization: bearer synthetic-bearer-secret"));
                assert!(!headers.contains("ambient-token-must-not-be-forwarded"));
                if rpc {
                    assert!(headers.contains("apikey: sb_publishable_fixture"));
                    assert!(headers.contains("content-profile: dactyl_api"));
                }
                let length = headers
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .unwrap()
                    .trim()
                    .parse::<usize>()
                    .unwrap();
                while bytes.len() < body_start + length {
                    let mut buffer = [0; 4096];
                    let read = stream.read(&mut buffer).unwrap();
                    assert_ne!(read, 0);
                    bytes.extend_from_slice(&buffer[..read]);
                }
                let mut request: Value =
                    serde_json::from_slice(&bytes[body_start..body_start + length]).unwrap();
                if rpc {
                    assert_eq!(request["request"]["version"], 1);
                    request = request["request"].take();
                }
                if is_account_status && request.get("operation").is_none() {
                    let body = json!({
                        "version": 1,
                        "account_id": "00000000-0000-0000-0000-000000000404",
                        "project_id": "example/supabase-proof",
                        "status": "active",
                        "backend_authorized": true
                    })
                    .to_string();
                    write!(
                        stream,
                        "HTTP/1.1 200 Fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .unwrap();
                    continue;
                }
                if is_reconciliation {
                    assert_context(&request);
                    let sql = request["sql"].as_str().unwrap();
                    // Resource capability admission observes the authorized task
                    // before submission; add reconciliation still reads its receipt.
                    let body = if sql.contains("FROM tasks WHERE id = $1") {
                        assert_eq!(request["params"], json!(["todo_proof1"]));
                        task_rows(task_row("todo_proof1", "open", 1))
                    } else {
                        assert!(sql.contains("FROM events WHERE event_id = $1"));
                        json!({"columns": ["subject_id", "payload"], "rows": [], "affected_rows": 0, "generated_keys": []})
                    }.to_string();
                    write!(stream, "HTTP/1.1 200 Fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                    continue;
                }
                let mut body = response.take().unwrap()(&request);
                if rpc && status >= 400 && body.get("error").is_some() {
                    body = body["error"].take();
                }
                let body = body.to_string();
                write!(stream, "HTTP/1.1 {status} Fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                break request;
            }
        });
        (endpoint, handle)
    }

    fn task_row(id: &str, status: &str, version: i32) -> Value {
        json!({
            "repo_id": "example/supabase-proof", "id": id, "hash": "proof1",
            "title": "Supabase command fixture", "description": null,
            "status": status,
            "assignee": if status == "open" { "" } else { "supabase-proof" },
            "scope": "root",
            "dir_path": "", "priority": "medium", "category": "",
            "tags": "cloud, supabase", "ref": "", "component": "",
            "depends_on": "", "blocks": "", "intent_anchor": "",
            "created_at": "2026-01-01T00:00:00Z",
            "updated_at": "2026-01-01T00:00:01Z", "version": version
        })
    }

    fn task_rows(row: Value) -> Value {
        let columns: Vec<_> = row.as_object().unwrap().keys().cloned().collect();
        json!({"columns": columns, "rows": [row], "affected_rows": 0, "generated_keys": []})
    }

    fn batch_result(row: Value, task_count: u64, event_count: u64) -> Value {
        json!({"results": [
            {"columns": [], "rows": [], "affected_rows": task_count, "generated_keys": []},
            {"columns": [], "rows": [], "affected_rows": event_count, "generated_keys": []},
            task_rows(row)
        ]})
    }

    fn assert_context(request: &Value) {
        assert_eq!(request["context"]["version"], 1);
        assert_eq!(
            request["context"]["payload"]["route"]["Cloud"]["repository"]["canonical_name"],
            "example/supabase-proof"
        );
        assert!(!request.to_string().contains("synthetic-bearer-secret"));
        assert!(
            request["context"]["payload"]
                .get("cloud_datastore")
                .is_none()
        );
    }

    fn assert_safe_failure(output: &Output, root: &Path) {
        assert!(!output.status.success());
        let diagnostic = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!diagnostic.contains("synthetic-bearer-secret"));
        assert!(!diagnostic.contains("private database details"));
        assert!(!diagnostic.contains("Supabase command fixture"));
        assert_no_fallback(root);
    }

    #[test]
    fn cloud_status_uses_the_bound_private_session_without_network_io() {
        let root = project();
        let machine = TempDir::new().unwrap();
        let data = machine.path().join("data/decapod");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(
            data.join("session_token.json"),
            r#"{"token":"synthetic-neon-status-token"}"#,
        )
        .unwrap();
        let selected = TcpListener::bind("127.0.0.1:0").unwrap();
        selected.set_nonblocking(true).unwrap();
        let endpoint = format!("http://{}", selected.local_addr().unwrap());
        let other = TcpListener::bind("127.0.0.1:0").unwrap();
        other.set_nonblocking(true).unwrap();
        let other_endpoint = format!("http://{}", other.local_addr().unwrap());
        let status = |origin: &str| {
            let output =
                Command::new(std::fs::canonicalize(env!("CARGO_BIN_EXE_decapod")).unwrap())
                    .args(["cloud", "status"])
                    .current_dir(root.path())
                    .env("HOME", machine.path())
                    .env("XDG_DATA_HOME", machine.path().join("data"))
                    .env("XDG_CONFIG_HOME", machine.path().join("config"))
                    .env("DECAPOD_TEST_MODE", "1")
                    .env("DECAPOD_CLOUD_TEST_ORIGIN", origin)
                    .env("DECAPOD_CLOUD_DATASTORE", "neon")
                    .env(
                        "DECAPOD_ACCESS_TOKEN",
                        "ambient-status-token-must-not-be-used",
                    )
                    .output()
                    .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let text = String::from_utf8(output.stdout).unwrap();
            assert!(!text.contains("synthetic-") && !text.contains("ambient-status-token"));
            assert!(!text.contains(origin));
            let value: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(value["server_readiness"], "not_checked");
            value
        };
        assert_eq!(status(&endpoint)["credential_present"], false);
        managed::seed_ready(
            root.path(),
            machine.path(),
            &endpoint,
            "example/supabase-proof",
            decapod::core::cloud_session::Session {
                access_token: managed::ACCESS.into(),
                refresh_token: Some(managed::REFRESH.into()),
                expires_at: time::OffsetDateTime::now_utc().unix_timestamp() + 900,
            },
        );
        assert_eq!(status(&endpoint)["credential_present"], true);
        assert_eq!(status(&endpoint)["phase"], "ready");
        assert_eq!(status(&other_endpoint)["credential_present"], false);
        assert_eq!(
            selected.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        assert_eq!(
            other.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        assert_no_fallback(root.path());
    }

    #[test]
    fn backend_cloud_without_datastore_override_uses_managed_native_rpc() {
        let root = project();
        let (endpoint, server) = server(
            200,
            json!({"columns": [], "rows": [], "affected_rows": 0, "generated_keys": []}),
        );
        let output = command_with_optional_datastore(
            root.path(),
            None,
            &endpoint,
            Some("synthetic-bearer-secret"),
            &["list"],
        );
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let request = server.join().unwrap();
        assert_context(&request);
        assert_no_fallback(root.path());
    }

    #[test]
    fn production_cli_mutations_send_one_ordered_task_event_observation_batch() {
        for (operation, event, status, version) in [
            ("add", "task.add", "open", 1),
            ("claim", "task.claim", "in_progress", 2),
            ("release", "task.release", "open", 3),
            ("done", "task.done", "completed", 5),
        ] {
            let root = project();
            let (endpoint, server) = request_server("/batch", 200, move |request| {
                assert_context(request);
                assert_eq!(request["access_mode"], "read_write");
                let operations = request["operations"].as_array().unwrap();
                assert_eq!(operations.len(), 3);
                assert_eq!(operations[0]["kind"], "write");
                assert_eq!(operations[1]["kind"], "write");
                assert_eq!(operations[2]["kind"], "read");
                let expected_sql = match operation {
                    "add" => {
                        "INSERT INTO tasks (repo_id, id, hash, title, description, tags, owner, status, dir_path, scope, priority, category, \"ref\", component, depends_on, blocks, intent_anchor, assigned_to, created_at, updated_at, version) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $19, 1)"
                    }
                    "claim" => {
                        "UPDATE tasks SET status = 'in_progress', assigned_to = $1, assigned_at = $2, updated_at = $2, version = COALESCE(version, 1) + 1 WHERE id = $3 AND status IN ('open', 'pending') AND (assigned_to = '' OR assigned_to IS NULL)"
                    }
                    "release" => {
                        "UPDATE tasks SET status = 'open', assigned_to = '', assigned_at = NULL, updated_at = $1, version = COALESCE(version, 1) + 1 WHERE id = $2 AND status = 'in_progress' AND assigned_to = $3"
                    }
                    "done" => {
                        "UPDATE tasks SET status = 'completed', completed_at = $1, updated_at = $1, version = COALESCE(version, 1) + 1 WHERE id = $2 AND status = 'in_progress' AND assigned_to = $3"
                    }
                    _ => unreachable!(),
                };
                assert_eq!(operations[0]["sql"], expected_sql);
                let event_sql = operations[1]["sql"]
                    .as_str()
                    .unwrap()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                assert_eq!(
                    event_sql,
                    "WITH event_params(event_id, event_ts, task_id, event_type, event_payload, event_actor) AS ( VALUES ($1, $2, $3, $4, $5, $6) ) INSERT INTO events (event_id, ts, seq, stream, subject_kind, subject_id, event_type, payload, actor) SELECT event_params.event_id, event_params.event_ts, COALESCE((SELECT MAX(seq) FROM events WHERE stream = 'todo'), 0) + 1, 'todo', 'task', event_params.task_id, event_params.event_type, event_params.event_payload, event_params.event_actor FROM event_params WHERE EXISTS ( SELECT 1 FROM tasks WHERE tasks.id = event_params.task_id AND tasks.updated_at = event_params.event_ts AND ( (event_params.event_type = 'task.add' AND tasks.version = 1) OR (event_params.event_type = 'task.claim' AND tasks.status = 'in_progress' AND tasks.assigned_to = event_params.event_actor) OR (event_params.event_type = 'task.release' AND tasks.status = 'open' AND (tasks.assigned_to = '' OR tasks.assigned_to IS NULL)) OR (event_params.event_type = 'task.done' AND tasks.status = 'completed' AND tasks.assigned_to = event_params.event_actor) ) )"
                );
                assert_eq!(
                    operations[2]["sql"],
                    "SELECT repo_id, id, hash, title, description, status, assigned_to AS assignee, scope, dir_path, priority, category, tags, \"ref\", component, depends_on, blocks, intent_anchor, created_at, updated_at, version FROM tasks WHERE id = $1"
                );
                let id = operations[2]["params"][0].as_str().unwrap();
                assert!(!id.is_empty());
                assert_eq!(operations[2]["params"], json!([id]));
                let event_params = operations[1]["params"].as_array().unwrap();
                assert_eq!(event_params.len(), 6);
                assert!(!event_params[0].as_str().unwrap().is_empty());
                assert_eq!(event_params[2], id);
                assert_eq!(event_params[3], event);
                assert_eq!(event_params[5], "supabase-proof");
                let timestamp = &event_params[1];
                time::OffsetDateTime::parse(
                    timestamp.as_str().unwrap(),
                    &time::format_description::well_known::Rfc3339,
                )
                .unwrap();
                let payload: Value =
                    serde_json::from_str(event_params[4].as_str().unwrap()).unwrap();
                let params = operations[0]["params"].as_array().unwrap();
                match operation {
                    "add" => {
                        assert_eq!(params.len(), 19);
                        assert!(id.starts_with("todo_"));
                        assert_eq!(params[0], "example/supabase-proof");
                        assert_eq!(params[1], id);
                        assert_eq!(params[3], "Supabase command fixture");
                        assert_eq!(params[7], "open");
                        assert_eq!(params[12], "");
                        assert_eq!(params[13], "");
                        assert_eq!(params[14], "");
                        assert_eq!(params[15], "");
                        assert_eq!(params[16], "");
                        assert_eq!(params[17], "");
                        assert_eq!(&params[18], timestamp);
                        assert_eq!(payload["title"], "Supabase command fixture");
                        assert_eq!(payload["status"], "open");
                        assert_eq!(payload["request_fingerprint"].as_str().unwrap().len(), 64);
                    }
                    "claim" => {
                        assert_eq!(id, "todo_proof1");
                        assert_eq!(
                            operations[0]["params"],
                            json!(["supabase-proof", timestamp, id])
                        );
                        assert_eq!(payload, json!({"assigned_to": "supabase-proof"}));
                    }
                    "release" | "done" => {
                        assert_eq!(id, "todo_proof1");
                        assert_eq!(
                            operations[0]["params"],
                            json!([timestamp, id, "supabase-proof"])
                        );
                        let expected_payload = if operation == "release" {
                            json!({"released_by": "supabase-proof"})
                        } else {
                            json!({"resolution": ""})
                        };
                        assert_eq!(payload, expected_payload);
                    }
                    _ => unreachable!(),
                }
                batch_result(task_row(id, status, version), 1, 1)
            });
            let args = if operation == "add" {
                vec!["add", "Supabase command fixture"]
            } else {
                vec![operation, "--id", "todo_proof1"]
            };
            let output = command_with_args(
                root.path(),
                "supabase",
                &endpoint,
                Some("synthetic-bearer-secret"),
                &args,
            );
            let request = server.join().unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let result: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(result["cmd"], format!("todo.{operation}"));
            assert_eq!(result["item"]["id"], request["operations"][2]["params"][0]);
            assert_eq!(result["item"]["status"], status);
            assert_eq!(
                result["item"]["assignee"],
                if status == "open" {
                    ""
                } else {
                    "supabase-proof"
                }
            );
            assert_eq!(result["item"]["version"], version);
            assert!(result["item"]["description"].is_null());
            assert_eq!(result["item"]["tags"], json!(["cloud", "supabase"]));
            assert_no_fallback(root.path());
        }
    }

    #[tokio::test]
    async fn request_fixture_waits_for_delayed_headers() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (endpoint, server) = server(200, json!({"rows": []}));
        let response = tokio::time::timeout(Duration::from_secs(5), async {
            let mut stream = tokio::net::TcpStream::connect(
                endpoint.strip_prefix("http://").unwrap(),
            ).await.unwrap();
            tokio::time::sleep(Duration::from_millis(30)).await;
            stream.write_all(b"POST /query HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer synthetic-bearer-secret\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}").await.unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).await.unwrap();
            response
        }).await.expect("fixture response exceeded its budget");
        assert!(response.starts_with("HTTP/1.1 200 Fixture"));
        assert_eq!(server.join().unwrap(), json!({}));
    }

    #[test]
    fn production_cli_keyed_reads_preserve_rows_and_missing_results() {
        for args in [
            vec!["get", "--id", "todo_proof1"],
            vec!["show", "--id", "todo_proof1"],
            vec!["show", "todo_proof1"],
        ] {
            for present in [true, false] {
                let root = project();
                let row = task_row("todo_proof1", "open", 1);
                let body = if present {
                    task_rows(row)
                } else {
                    json!({"columns": [], "rows": [], "affected_rows": 0, "generated_keys": []})
                };
                let (endpoint, server) = server(200, body);
                let output = command_with_args(
                    root.path(),
                    "supabase",
                    &endpoint,
                    Some("synthetic-bearer-secret"),
                    &args,
                );
                let request = server.join().unwrap();
                assert_context(&request);
                assert_eq!(request["kind"], "read");
                assert_eq!(request["access_mode"], "read_only");
                assert_eq!(request["params"], json!(["todo_proof1"]));
                assert!(request["sql"].as_str().unwrap().contains("WHERE id = $1"));
                assert!(
                    output.status.success(),
                    "{}",
                    String::from_utf8_lossy(&output.stderr)
                );
                let result: Value = serde_json::from_slice(&output.stdout).unwrap();
                if present {
                    assert_eq!(result["status"], "ok");
                    assert_eq!(result["item"]["id"], "todo_proof1");
                    assert_eq!(result["item"]["version"], 1);
                } else {
                    assert_eq!(result["status"], "not_found");
                    assert!(result["item"].is_null());
                }
                assert_no_fallback(root.path());
            }
        }
    }

    #[test]
    fn production_cli_rejects_zero_or_non_singleton_state_and_event_counts() {
        for operation in ["add", "claim", "release", "done"] {
            for (task_count, event_count) in [(0, 0), (2, 1), (1, 0), (1, 2)] {
                let root = project();
                let (endpoint, server) = request_server("/batch", 200, move |_| {
                    batch_result(task_row("todo_proof1", "open", 1), task_count, event_count)
                });
                let args = if operation == "add" {
                    vec!["add", "Supabase command fixture"]
                } else {
                    vec![operation, "--id", "todo_proof1"]
                };
                let output = command_with_args(
                    root.path(),
                    "supabase",
                    &endpoint,
                    Some("synthetic-bearer-secret"),
                    &args,
                );
                server.join().unwrap();
                assert_safe_failure(&output, root.path());
                if operation == "add" {
                    let diagnostic: Value = serde_json::from_slice(&output.stdout).unwrap();
                    assert_eq!(diagnostic["failure_kind"], "conflict");
                    assert_eq!(diagnostic["status"], "outcome_unknown");
                } else {
                    assert!(
                        String::from_utf8_lossy(&output.stderr).contains("expected exactly one")
                    );
                }
            }
        }
    }

    #[test]
    fn production_cli_mutation_service_failures_are_safe_without_local_fallback() {
        for operation in ["add", "claim", "release", "done"] {
            for (status, code) in [
                (401, "session_expired"),
                (403, "permission_denied"),
                (500, "storage_failure"),
                (504, "timeout"),
            ] {
                let root = project();
                let (endpoint, server) = request_server(
                    "/batch",
                    status,
                    move |_| json!({"error": {"code": code, "message": "synthetic-bearer-secret private database details"}}),
                );
                let args = if operation == "add" {
                    vec!["add", "Supabase command fixture"]
                } else {
                    vec![operation, "--id", "todo_proof1"]
                };
                let output = command_with_args(
                    root.path(),
                    "supabase",
                    &endpoint,
                    Some("synthetic-bearer-secret"),
                    &args,
                );
                server.join().unwrap();
                assert_safe_failure(&output, root.path());
            }
        }
    }

    #[test]
    fn production_cli_validated_completion_never_sends_a_mutation() {
        let root = project();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let output = command_with_args(
            root.path(),
            "supabase",
            &endpoint,
            Some("synthetic-bearer-secret"),
            &["done", "--id", "todo_proof1", "--validated"],
        );
        assert_safe_failure(&output, root.path());
        assert!(String::from_utf8_lossy(&output.stderr).contains("proof-capture"));
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn production_cli_sends_context_and_bearer_and_normalizes_empty_rows() {
        let root = project();
        let (endpoint, server) = server(
            200,
            json!({"columns": [], "rows": [], "affected_rows": 0, "generated_keys": []}),
        );
        let output = command(
            root.path(),
            "supabase",
            &endpoint,
            Some("synthetic-bearer-secret"),
        );
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let request = server.join().unwrap();
        assert_eq!(request["kind"], "read");
        assert_eq!(request["access_mode"], "read_only");
        assert_eq!(request["context"]["version"], 1);
        assert_eq!(
            request["context"]["payload"]["route"]["Cloud"]["repository"]["canonical_name"],
            "example/supabase-proof"
        );
        assert!(!request.to_string().contains("synthetic-bearer-secret"));
        assert!(
            request["context"]["payload"]
                .get("cloud_datastore")
                .is_none()
        );
        assert_no_fallback(root.path());
    }

    #[test]
    fn rejected_expired_denied_storage_and_timeout_responses_are_safe() {
        for (status, code) in [
            (401, "authentication_required"),
            (401, "session_expired"),
            (403, "permission_denied"),
            (500, "storage_failure"),
            (504, "timeout"),
        ] {
            let root = project();
            let (endpoint, server) = server(
                status,
                json!({"error": {"code": code, "message": "synthetic-bearer-secret private database details"}}),
            );
            let output = command(
                root.path(),
                "supabase",
                &endpoint,
                Some("synthetic-bearer-secret"),
            );
            assert!(!output.status.success(), "status {status} must fail");
            let diagnostics = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(!diagnostics.contains("synthetic-bearer-secret"));
            assert!(!diagnostics.contains("private database details"));
            server.join().unwrap();
            assert_no_fallback(root.path());
        }
    }

    #[test]
    fn missing_bearer_and_unreachable_service_never_fall_back() {
        let root = project();
        let missing = command(root.path(), "supabase", "http://127.0.0.1:1", None);
        assert!(!missing.status.success());
        assert_no_fallback(root.path());
        let unreachable = command(
            root.path(),
            "supabase",
            "http://127.0.0.1:1",
            Some("synthetic-bearer-secret"),
        );
        assert!(!unreachable.status.success());
        assert!(!String::from_utf8_lossy(&unreachable.stderr).contains("synthetic-bearer-secret"));
        assert_no_fallback(root.path());
    }

    #[test]
    fn managed_connector_never_sends_legacy_machine_credentials_or_ambient_token() {
        let root = project();
        let machine = TempDir::new().unwrap();
        let credential_dir = machine.path().join("data/decapod");
        std::fs::create_dir_all(&credential_dir).unwrap();
        let legacy =
            json!({"access_token":"synthetic-old-access","refresh_token":"synthetic-old-refresh",
            "session_id":"synthetic-old-session","expires_at":"2000-01-01T00:00:00Z"})
            .to_string();
        std::fs::write(credential_dir.join("session_token.json"), &legacy).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let profile_origin = endpoint.clone();
        listener.set_nonblocking(true).unwrap();
        let server = std::thread::spawn(move || {
            for public_profile in [true, false] {
                let deadline = std::time::Instant::now() + Duration::from_secs(10);
                let (mut stream, _) = loop {
                    match listener.accept() {
                        Ok(stream) => break stream,
                        Err(error)
                            if error.kind() == std::io::ErrorKind::WouldBlock
                                && std::time::Instant::now() < deadline =>
                        {
                            std::thread::sleep(Duration::from_millis(10))
                        }
                        Err(error) => panic!("managed fixture received no request: {error}"),
                    }
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut bytes = Vec::new();
                loop {
                    let mut buffer = [0; 4096];
                    let count = stream.read(&mut buffer).unwrap();
                    assert_ne!(count, 0);
                    bytes.extend_from_slice(&buffer[..count]);
                    assert!(bytes.len() <= 64 * 1024);
                    if let Some(start) = bytes.windows(4).position(|value| value == b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&bytes[..start]).to_lowercase();
                        let length: usize = headers
                            .lines()
                            .find_map(|line| line.strip_prefix("content-length:"))
                            .map_or(0, |length| length.trim().parse().unwrap());
                        if bytes.len() >= start + 4 + length {
                            break;
                        }
                    }
                }
                let request = String::from_utf8(bytes).unwrap();
                assert!(!request.contains("synthetic-old-"));
                assert!(!request.contains("ambient-token-must-not-be-forwarded"));
                assert!(!request.to_lowercase().contains("authorization:"));
                let (status, body) = if public_profile {
                    assert!(request.starts_with("GET /functions/v1/decapod-onboarding/config "));
                    (
                        200,
                        json!({"version":1,"project_origin":profile_origin,
                        "publishable_key":"sb_publishable_fixture","schema":"dactyl_api"}),
                    )
                } else {
                    assert!(request.starts_with("POST /functions/v1/decapod-onboarding/start "));
                    assert!(request.contains("example/supabase-proof"));
                    (
                        401,
                        json!({"code":"invalid_token","message":"fixture denial"}),
                    )
                };
                let body = body.to_string();
                write!(stream, "HTTP/1.1 {status} Fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        let output = Command::new(std::fs::canonicalize(env!("CARGO_BIN_EXE_decapod")).unwrap())
            .args(["todo", "list", "--format", "json"])
            .current_dir(root.path())
            .env("HOME", machine.path())
            .env("XDG_CONFIG_HOME", machine.path().join("config"))
            .env("XDG_DATA_HOME", machine.path().join("data"))
            .env("DECAPOD_TEST_MODE", "1")
            .env("DECAPOD_CLOUD_TEST_ORIGIN", &endpoint)
            .env(
                "DECAPOD_ACCESS_TOKEN",
                "ambient-token-must-not-be-forwarded",
            )
            .env("DECAPOD_HEADLESS", "1")
            .output()
            .unwrap();
        assert!(!output.status.success());
        server.join().unwrap();
        assert_eq!(
            std::fs::read_to_string(credential_dir.join("session_token.json")).unwrap(),
            legacy
        );
        assert!(!String::from_utf8_lossy(&output.stderr).contains("synthetic-old-"));
        assert_no_fallback(root.path());
    }

    #[test]
    fn stalled_service_has_a_bounded_timeout_without_local_fallback() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        let server = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            let (mut stream, _) = loop {
                match listener.accept() {
                    Ok(stream) => break stream,
                    Err(error)
                        if error.kind() == std::io::ErrorKind::WouldBlock
                            && std::time::Instant::now() < deadline =>
                    {
                        std::thread::sleep(Duration::from_millis(10))
                    }
                    Err(error) => panic!("timeout fixture received no request: {error}"),
                }
            };
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = [0; 4096];
            assert!(stream.read(&mut request).unwrap() > 0);
            std::thread::sleep(Duration::from_secs(17));
        });
        let root = project();
        let start = std::time::Instant::now();
        let output = command(
            root.path(),
            "supabase",
            &endpoint,
            Some("synthetic-bearer-secret"),
        );
        assert!(!output.status.success());
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "request was not bounded"
        );
        let diagnostic = String::from_utf8_lossy(&output.stderr);
        assert!(
            diagnostic.contains("Darkmatter authentication Offline:"),
            "{diagnostic}"
        );
        assert!(!diagnostic.contains("synthetic-bearer-secret"));
        assert_no_fallback(root.path());
        server.join().unwrap();
    }

    #[test]
    fn explicit_supabase_route_preserves_typed_integer_boolean_and_null_results() {
        let (endpoint, server) = server(
            200,
            json!({"columns": ["id", "version", "active", "optional"], "rows": [{"id": "explicit-id", "version": 7, "active": true, "optional": null}], "affected_rows": 0, "generated_keys": []}),
        );
        let identity = resolve_repository_identity_from_remote(
            "https://github.com/example/supabase-proof.git",
        )
        .unwrap();
        let context = StorageContext::from_route(
            BackendRoute::cloud(identity, endpoint).unwrap(),
            Some("synthetic-bearer-secret"),
        )
        .unwrap()
        .with_cloud_datastore(CloudDatastore::Supabase)
        .unwrap();
        let bridge =
            DactylBridge::from_storage_context(&context, dactyl_db::AccessMode::ReadOnly).unwrap();
        let rows = bridge
            .read("SELECT id, version, active, optional FROM fixture", &[])
            .unwrap();
        assert_eq!(rows.as_slice()[0].get_str("id").unwrap(), "explicit-id");
        assert_eq!(rows.as_slice()[0].get_int("version").unwrap(), 7);
        assert!(rows.as_slice()[0].get::<_, bool>("active").unwrap());
        assert!(
            rows.as_slice()[0]
                .get::<_, Option<String>>("optional")
                .unwrap()
                .is_none()
        );
        server.join().unwrap();
    }

    #[test]
    fn live_cloud_status_reads_only_the_authenticated_spend_summary() {
        let root = project();
        let machine = TempDir::new().unwrap();
        let (origin, request) = request_server("/account-status", 200, |_| {
            json!({"version":1,"backend_authorized":true,"resource_limits":{
                "window_month":"2026-11","paid_overages":{"opted_in":true,
                "monthly_spend_cap_cents":100,"spent_cents":80,"remaining_spend_cents":20,
                "status":"warning"},"metrics":[]
            }})
        });
        managed::seed_ready(
            root.path(),
            machine.path(),
            &origin,
            "example/supabase-proof",
            decapod::core::cloud_session::Session {
                access_token: managed::ACCESS.into(),
                refresh_token: Some(managed::REFRESH.into()),
                expires_at: time::OffsetDateTime::now_utc().unix_timestamp() + 900,
            },
        );
        let output = Command::new(env!("CARGO_BIN_EXE_decapod"))
            .args(["cloud", "--format", "json", "status", "--live"])
            .current_dir(root.path())
            .env("HOME", machine.path())
            .env("XDG_DATA_HOME", machine.path().join("data"))
            .env("XDG_CONFIG_HOME", machine.path().join("config"))
            .env("DECAPOD_TEST_MODE", "1")
            .env("DECAPOD_CLOUD_TEST_ORIGIN", origin)
            .env_remove("DECAPOD_CLOUD_AUTH_SCHEME")
            .env_remove("DECAPOD_CONTAINER_SIGNER_SOCKET")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(value["server_readiness"], "not_checked");
        assert_eq!(
            value["resource_limits"]["paid_overages"]["status"],
            "warning"
        );
        assert_eq!(value["spend_cap_status"], "warning");
        assert_eq!(value["spend_cap_warning"], true);
        assert!(!value.to_string().contains(managed::ACCESS));
        assert_eq!(
            request.join().unwrap(),
            json!({
                "version":1,"project_id":"example/supabase-proof","operation":"resource_limits"
            })
        );
        assert_no_fallback(root.path());
    }

    #[test]
    fn quota_overage_and_provider_disabled_errors_surface_explicit_diagnostics() {
        for (http_status, code) in [
            (429, "quota_exceeded"),
            (429, "overage_cap_exhausted"),
            (403, "provider_disabled"),
        ] {
            let root = project();
            let machine = TempDir::new().unwrap();
            let (origin, _request) = request_server("/account-status", http_status, move |_| {
                json!({
                    "error": {
                        "code": code,
                        "message": "internal diagnostic must stay redacted"
                    }
                })
            });
            managed::seed_ready(
                root.path(),
                machine.path(),
                &origin,
                "example/supabase-proof",
                decapod::core::cloud_session::Session {
                    access_token: managed::ACCESS.into(),
                    refresh_token: Some(managed::REFRESH.into()),
                    expires_at: time::OffsetDateTime::now_utc().unix_timestamp() + 900,
                },
            );
            let output = Command::new(env!("CARGO_BIN_EXE_decapod"))
                .args(["cloud", "--format", "json", "status", "--live"])
                .current_dir(root.path())
                .env("HOME", machine.path())
                .env("XDG_DATA_HOME", machine.path().join("data"))
                .env("XDG_CONFIG_HOME", machine.path().join("config"))
                .env("DECAPOD_TEST_MODE", "1")
                .env("DECAPOD_CLOUD_TEST_ORIGIN", origin)
                .env_remove("DECAPOD_CLOUD_AUTH_SCHEME")
                .env_remove("DECAPOD_CONTAINER_SIGNER_SOCKET")
                .output()
                .unwrap();
            assert!(!output.status.success(), "{code} must fail closed");
            let value: Value = serde_json::from_slice(&output.stdout).unwrap();
            match code {
                "quota_exceeded" | "overage_cap_exhausted" => assert!(
                    matches!(
                        value["status"].as_str(),
                        Some("quota_exceeded" | "overage_cap_exhausted" | "provider_unavailable")
                    ),
                    "unexpected status for {code}: {value}"
                ),
                "provider_disabled" => assert!(
                    matches!(
                        value["status"].as_str(),
                        Some("provider_disabled" | "repository_denied")
                    ),
                    "unexpected status for {code}: {value}"
                ),
                _ => unreachable!(),
            }
            assert!(
                !value
                    .to_string()
                    .contains("internal diagnostic must stay redacted")
            );
            assert_no_fallback(root.path());
        }
    }

    #[test]
    fn cloud_revoke_supports_dpop_session_logout_management_revoke_and_retry_on_failure() {
        use decapod::core::cloud_dpop::{DeviceKeyStore, verify_dpop_proof};
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Mutex};
        use std::time::Duration;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let origin_srv = origin.clone();
        type Captured = Vec<(String, String, Option<String>, Value)>;
        let captured: Arc<Mutex<Captured>> = Arc::new(Mutex::new(Vec::new()));
        let captured_srv = Arc::clone(&captured);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_srv = Arc::clone(&stop);

        let handle = std::thread::spawn(move || {
            let mut fail_first_revoke = true;
            while !stop_srv.load(Ordering::SeqCst) {
                let Ok((mut stream, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                };
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut bytes = Vec::new();
                let body_start = loop {
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).unwrap();
                    assert_ne!(n, 0);
                    bytes.extend_from_slice(&buf[..n]);
                    if let Some(pos) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                        break pos + 4;
                    }
                };
                let head = String::from_utf8_lossy(&bytes[..body_start]).to_string();
                let lower = head.to_ascii_lowercase();
                let len: usize = lower
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .and_then(|v| v.trim().parse().ok())
                    .unwrap_or(0);
                while bytes.len() < body_start + len {
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).unwrap();
                    assert_ne!(n, 0);
                    bytes.extend_from_slice(&buf[..n]);
                }
                let path = head
                    .lines()
                    .next()
                    .unwrap()
                    .split_whitespace()
                    .nth(1)
                    .unwrap()
                    .to_string();
                let auth = head
                    .lines()
                    .find_map(|l| {
                        l.split_once(':')
                            .filter(|(k, _)| k.eq_ignore_ascii_case("authorization"))
                            .map(|(_, v)| v.trim().to_string())
                    })
                    .unwrap_or_default();
                let dpop = head.lines().find_map(|l| {
                    l.split_once(':')
                        .filter(|(k, _)| k.eq_ignore_ascii_case("dpop"))
                        .map(|(_, v)| v.trim().to_string())
                });
                let body: Value = if len == 0 {
                    Value::Null
                } else {
                    serde_json::from_slice(&bytes[body_start..body_start + len]).unwrap()
                };
                captured_srv
                    .lock()
                    .unwrap()
                    .push((path.clone(), auth, dpop, body));

                let (status_line, resp_body) = if path.ends_with("/config") {
                    (
                        "200 OK",
                        json!({
                            "version": 1,
                            "project_origin": origin_srv,
                            "publishable_key": "sb_publishable_fixture",
                            "schema": "dactyl_api",
                        }),
                    )
                } else if fail_first_revoke {
                    fail_first_revoke = false;
                    (
                        "500 Internal Server Error",
                        json!({"error": {"code": "service_unavailable", "message": "transient error"}}),
                    )
                } else {
                    ("200 OK", json!({"version": 1, "revoked": true}))
                };
                let encoded = resp_body.to_string();
                let reply = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{encoded}",
                    encoded.len()
                );
                stream.write_all(reply.as_bytes()).unwrap();
            }
        });

        let root = project();
        let machine = TempDir::new().unwrap();
        let key_store = DeviceKeyStore::with_root_dir(
            &origin,
            "example/supabase-proof",
            root.path(),
            &machine.path().join("data/decapod/device-keys"),
        )
        .unwrap();
        let key = key_store.load_or_create().unwrap();
        managed::seed_ready(
            root.path(),
            machine.path(),
            &origin,
            "example/supabase-proof",
            decapod::core::cloud_session::Session {
                access_token: "dpc_at_synthetic_dpop_token".into(),
                refresh_token: Some(managed::REFRESH.into()),
                expires_at: time::OffsetDateTime::now_utc().unix_timestamp() + 900,
            },
        );

        let run_revoke = |args: &[&str]| {
            Command::new(env!("CARGO_BIN_EXE_decapod"))
                .args(["cloud", "--format", "json", "revoke"])
                .args(args)
                .current_dir(root.path())
                .env("HOME", machine.path())
                .env("XDG_DATA_HOME", machine.path().join("data"))
                .env("XDG_CONFIG_HOME", machine.path().join("config"))
                .env("DECAPOD_TEST_MODE", "1")
                .env("DECAPOD_CLOUD_TEST_ORIGIN", &origin)
                .env_remove("DECAPOD_CONTAINER_SIGNER_SOCKET")
                .output()
                .unwrap()
        };

        // 1. Remote DPoP logout fails -> local session and device key MUST remain intact for retry!
        let failed = run_revoke(&["--session-logout"]);
        assert!(!failed.status.success(), "remote failure must fail closed");
        assert!(
            key_store.load().unwrap().is_some(),
            "device key preserved on remote error"
        );
        let status_after_fail = Command::new(env!("CARGO_BIN_EXE_decapod"))
            .args(["cloud", "--format", "json", "status"])
            .current_dir(root.path())
            .env("HOME", machine.path())
            .env("XDG_DATA_HOME", machine.path().join("data"))
            .env("XDG_CONFIG_HOME", machine.path().join("config"))
            .env("DECAPOD_TEST_MODE", "1")
            .env("DECAPOD_CLOUD_TEST_ORIGIN", &origin)
            .output()
            .unwrap();
        assert!(
            status_after_fail.status.success(),
            "{}",
            String::from_utf8_lossy(&status_after_fail.stderr)
        );
        let st_json: Value = serde_json::from_slice(&status_after_fail.stdout).unwrap();
        assert_eq!(
            st_json["credential_present"], true,
            "session preserved for retry"
        );

        // 2. Retry succeeds -> clears session while preserving device key on logout!
        let retried = run_revoke(&["--session-logout"]);
        assert!(
            retried.status.success(),
            "{}",
            String::from_utf8_lossy(&retried.stderr)
        );
        let retry_json: Value = serde_json::from_slice(&retried.stdout).unwrap();
        assert_eq!(retry_json["operation"], "logout");
        assert_eq!(retry_json["remote_revoked"], true);
        assert_eq!(retry_json["device_key_preserved"], true);

        // 3. Management key revoke --device-id uses Authorization: Bearer (not DPoP) and deletes local key.
        managed::seed_ready(
            root.path(),
            machine.path(),
            &origin,
            "example/supabase-proof",
            decapod::core::cloud_session::Session {
                access_token: "eyJhbGciOiJIUzI1NiJ9.mgmt.jwt".into(),
                refresh_token: Some(managed::REFRESH.into()),
                expires_at: time::OffsetDateTime::now_utc().unix_timestamp() + 900,
            },
        );
        let mgmt_revoke = run_revoke(&["--device-id", &key.jkt]);
        assert!(
            mgmt_revoke.status.success(),
            "{}",
            String::from_utf8_lossy(&mgmt_revoke.stderr)
        );
        let mgmt_json: Value = serde_json::from_slice(&mgmt_revoke.stdout).unwrap();
        assert_eq!(mgmt_json["operation"], "revoke_key");
        assert_eq!(mgmt_json["remote_revoked"], true);
        assert!(
            key_store.load().unwrap().is_none(),
            "device key deleted after revoke_key"
        );

        stop.store(true, Ordering::SeqCst);
        handle.join().unwrap();
        let reqs = captured.lock().unwrap();
        let revokes: Vec<_> = reqs
            .iter()
            .filter(|r| r.0.ends_with("/device-revoke"))
            .collect();
        assert_eq!(
            revokes.len(),
            3,
            "expected 3 device-revoke requests, got {revokes:?}"
        );
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        // Check DPoP proof on the two `--session-logout` revoke requests:
        for req in &revokes[..2] {
            assert_eq!(req.1, "DPoP dpc_at_synthetic_dpop_token");
            assert_eq!(req.3["action"], "logout");
            let proof = req
                .2
                .as_deref()
                .expect("DPoP header required on session logout");
            let verified = verify_dpop_proof(
                proof,
                "POST",
                &format!("{origin}/functions/v1/decapod-onboarding/device-revoke"),
                Some("dpc_at_synthetic_dpop_token"),
                None,
                None,
                now,
            )
            .expect("valid DPoP proof");
            assert_eq!(verified.jkt, key.jkt);
        }
        // Check management Bearer revoke request:
        assert_eq!(revokes[2].1, "Bearer eyJhbGciOiJIUzI1NiJ9.mgmt.jwt");
        assert!(
            revokes[2].2.is_none(),
            "management Bearer revoke must not send DPoP proof header"
        );
        assert_eq!(revokes[2].3["action"], "revoke_key");
        assert_no_fallback(root.path());
    }

    #[test]
    fn cloud_devices_reports_non_secret_inventory_and_surfaces_deprecation_warnings() {
        use decapod::core::cloud_dpop::DeviceKeyStore;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::Duration;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let origin_srv = origin.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_srv = Arc::clone(&stop);
        let handle = std::thread::spawn(move || {
            while !stop_srv.load(Ordering::SeqCst) {
                let Ok((mut stream, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                };
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut bytes = Vec::new();
                let body_start = loop {
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).unwrap();
                    assert_ne!(n, 0);
                    bytes.extend_from_slice(&buf[..n]);
                    if let Some(pos) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                        break pos + 4;
                    }
                };
                let head = String::from_utf8_lossy(&bytes[..body_start]).to_string();
                let len: usize = head
                    .to_ascii_lowercase()
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .and_then(|v| v.trim().parse().ok())
                    .unwrap_or(0);
                while bytes.len() < body_start + len {
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).unwrap();
                    assert_ne!(n, 0);
                    bytes.extend_from_slice(&buf[..n]);
                }
                let path = head
                    .lines()
                    .next()
                    .unwrap()
                    .split_whitespace()
                    .nth(1)
                    .unwrap()
                    .to_string();
                let resp_body = if path.ends_with("/config") {
                    json!({
                        "version": 1,
                        "project_origin": origin_srv,
                        "publishable_key": "sb_publishable_fixture",
                        "schema": "dactyl_api",
                    })
                } else {
                    json!({
                        "version": 1,
                        "account_id": "00000000-0000-0000-0000-000000000404",
                        "project_id": "example/supabase-proof",
                        "status": "active",
                        "backend_authorized": true,
                    })
                };
                let encoded = resp_body.to_string();
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nDeprecation: true\r\nSunset: 2027-06-01T00:00:00Z\r\nDecapod-Cloud-Notice: transitional-v1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{encoded}",
                    encoded.len()
                );
                stream.write_all(reply.as_bytes()).unwrap();
            }
        });

        let root = project();
        let machine = TempDir::new().unwrap();
        let key_store = DeviceKeyStore::with_root_dir(
            &origin,
            "example/supabase-proof",
            root.path(),
            &machine.path().join("data/decapod/device-keys"),
        )
        .unwrap();
        let key = key_store.load_or_create().unwrap();

        // Offline local device inventory: zero network I/O, zero secrets.
        let offline = Command::new(env!("CARGO_BIN_EXE_decapod"))
            .args(["cloud", "--format", "json", "devices"])
            .current_dir(root.path())
            .env("HOME", machine.path())
            .env("XDG_DATA_HOME", machine.path().join("data"))
            .env("XDG_CONFIG_HOME", machine.path().join("config"))
            .env("DECAPOD_TEST_MODE", "1")
            .env("DECAPOD_CLOUD_TEST_ORIGIN", &origin)
            .output()
            .unwrap();
        assert!(
            offline.status.success(),
            "{}",
            String::from_utf8_lossy(&offline.stderr)
        );
        let off_json: Value = serde_json::from_slice(&offline.stdout).unwrap();
        assert_eq!(off_json["schema_version"], "decapod.cloud.devices.v1");
        assert_eq!(off_json["server_readiness"], "not_checked");
        assert_eq!(off_json["devices"][0]["jkt"], key.jkt);
        assert_eq!(off_json["devices"][0]["backend"], "private_file_0600");
        assert_eq!(off_json["devices"][0]["active"], true);
        assert!(!off_json.to_string().contains("pkcs8"));

        // Live check captures Deprecation, Sunset, and Decapod-Cloud-Notice headers.
        managed::seed_ready(
            root.path(),
            machine.path(),
            &origin,
            "example/supabase-proof",
            decapod::core::cloud_session::Session {
                access_token: managed::ACCESS.into(),
                refresh_token: Some(managed::REFRESH.into()),
                expires_at: time::OffsetDateTime::now_utc().unix_timestamp() + 900,
            },
        );
        let live = Command::new(env!("CARGO_BIN_EXE_decapod"))
            .args(["cloud", "--format", "json", "devices", "--live"])
            .current_dir(root.path())
            .env("HOME", machine.path())
            .env("XDG_DATA_HOME", machine.path().join("data"))
            .env("XDG_CONFIG_HOME", machine.path().join("config"))
            .env("DECAPOD_TEST_MODE", "1")
            .env("DECAPOD_CLOUD_TEST_ORIGIN", &origin)
            .env_remove("DECAPOD_CONTAINER_SIGNER_SOCKET")
            .output()
            .unwrap();
        assert!(
            live.status.success(),
            "{}",
            String::from_utf8_lossy(&live.stderr)
        );
        let live_json: Value = serde_json::from_slice(&live.stdout).unwrap();
        assert_eq!(live_json["server_readiness"], "checked");
        let warnings = live_json["warnings"].as_array().expect("warnings array");
        assert!(warnings.iter().any(|w| w["code"] == "endpoint_deprecated"));
        assert!(warnings.iter().any(|w| w["code"] == "endpoint_sunset"));
        assert!(warnings.iter().any(|w| w["value"] == "transitional-v1"));

        stop.store(true, Ordering::SeqCst);
        handle.join().unwrap();
        assert_no_fallback(root.path());
    }
}

#[test]
fn supabase_auth_transport_does_not_forward_refresh_body_or_bearer_on_redirect() {
    use decapod::core::backend::CloudDatastore;
    use decapod::core::propodus::{CurlTransport, PropodusTransport};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::Duration;
    assert!(CurlTransport::for_datastore(CloudDatastore::Neon).follow_redirects);
    for status in [307, 308] {
        let destination = TcpListener::bind("127.0.0.1:0").unwrap();
        destination.set_nonblocking(true).unwrap();
        let origin = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/session/refresh", origin.local_addr().unwrap());
        let redirect = format!("http://{}/capture", destination.local_addr().unwrap());
        let origin = std::thread::spawn(move || {
            let (mut stream, _) = origin.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut bytes = Vec::new();
            loop {
                let mut buffer = [0; 4096];
                let count = stream.read(&mut buffer).unwrap();
                assert_ne!(count, 0);
                bytes.extend_from_slice(&buffer[..count]);
                if String::from_utf8_lossy(&bytes).contains("synthetic-refresh-secret") {
                    break;
                }
            }
            write!(stream, "HTTP/1.1 {status} Redirect\r\nLocation: {redirect}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        });
        let response = CurlTransport::for_datastore(CloudDatastore::Supabase)
            .request(
                "POST",
                &endpoint,
                "synthetic-user-bearer",
                Some(br#"{"refresh_token":"synthetic-refresh-secret"}"#),
            )
            .unwrap();
        assert_eq!(response.status, status);
        origin.join().unwrap();
        assert_eq!(
            destination.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock,
            "redirect destination received credentials"
        );
    }
}

#[test]
fn asserted_local_owner_role_never_authorizes_cloud_without_a_session() {
    let root = project();
    let config_path = root.path().join(".decapod/config.toml");
    let mut config = std::fs::read_to_string(&config_path).unwrap();
    config.push_str(
        "\n[governance.rbac]\njournal_repair_roles = [\"owner\"]\nvalidation_bypass_roles = [\"owner\"]\n\n[governance.rbac.actor_roles]\nsupabase-proof = [\"owner\"]\n",
    );
    std::fs::write(config_path, config).unwrap();

    let output = command(root.path(), "supabase", "http://127.0.0.1:1", None);
    assert!(
        !output.status.success(),
        "asserted owner label must not substitute for Supabase Auth"
    );
    assert_no_fallback(root.path());
}
