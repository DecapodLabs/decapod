//! Governed Local-to-Cloud cutover integration tests (#2176).
//!
//! Proves:
//! 1. A governed worktree switching `.decapod/config.toml` from `backend = "local"`
//!    to `backend = "cloud"` while the main root checkout still has `backend = "local"`
//!    and a pre-existing historical `.decapod/data/decapod.db` cleanly binds hosted
//!    Cloud custody via `decapod workspace ensure` (without `CLOUD_CUSTODY_UNBOUND`
//!    or `local backend must not receive a remote datastore route`), routes `todo`
//!    and authoring checks to Cloud without silent SQLite fallback, and preserves
//!    historical `decapod.db` bytes 100% untouched.
//! 2. Creating a new worktree off a `backend = "cloud"` branch inherits the Cloud
//!    backend and binds hosted custody automatically without touching local SQLite.
//! 3. Non-cutover Local repositories continue rejecting remote datastore routes
//!    fail-closed.

#![cfg(feature = "supabase-cloud")]
#![allow(clippy::disallowed_types)]

#[path = "common/cloud_managed.rs"]
mod managed;

use decapod::core::backend::BackendSelection;
use decapod::core::cloud_session::Session;
use decapod::core::cloud_workspace::{check_cloud_authoring, list_hosted_open_tasks_blocking};
use decapod::core::repo_identity::resolve_repository_identity;
use decapod::core::store::{Store, StoreKind};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use tempfile::TempDir;
use time::OffsetDateTime;

const TEST_REPO: &str = "example/cutover-repo";
const TEST_AGENT: &str = "agent-cutover";
const TEST_TASK_ID: &str = "feat_01cutover2176";
const TEST_TASK_HASH: &str = "01cuto";
const TEST_TASK_VERSION: i64 = 2;

static ENV_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug)]
struct BoundCustody {
    task_id: String,
    workspace_id: String,
    custody_id: String,
    task_revision: i64,
    fencing_generation: i64,
    expires_at: String,
}

#[derive(Default)]
struct GatewayState {
    custody_binds: Vec<BoundCustody>,
    custody_gets: usize,
    task_queries: usize,
    fencing_counter: i64,
}

struct CutoverMockGateway {
    origin: String,
    state: Arc<Mutex<GatewayState>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl CutoverMockGateway {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback gateway");
        listener.set_nonblocking(true).expect("nonblocking");
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let state = Arc::new(Mutex::new(GatewayState::default()));
        let stop = Arc::new(AtomicBool::new(false));

        let origin_c = origin.clone();
        let state_c = Arc::clone(&state);
        let stop_c = Arc::clone(&stop);

        let handle = std::thread::spawn(move || {
            while !stop_c.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        Self::serve(&mut stream, &origin_c, &state_c);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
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

    fn serve(stream: &mut TcpStream, origin: &str, state: &Arc<Mutex<GatewayState>>) {
        stream
            .set_nonblocking(false)
            .expect("blocking accepted socket");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("bounded loopback request read");
        let mut raw = Vec::new();
        let mut buf = [0u8; 4096];
        let mut header_end = None;
        let mut content_length = 0usize;

        while let Ok(n) = stream.read(&mut buf) {
            if n == 0 {
                break;
            }
            raw.extend_from_slice(&buf[..n]);
            if header_end.is_none()
                && let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n")
            {
                header_end = Some(pos + 4);
                let head = String::from_utf8_lossy(&raw[..pos]);
                for line in head.lines().skip(1) {
                    if let Some((k, v)) = line.split_once(':')
                        && k.trim().eq_ignore_ascii_case("content-length")
                    {
                        content_length = v.trim().parse().unwrap_or(0);
                    }
                }
            }
            if let Some(end) = header_end
                && raw.len() >= end + content_length
            {
                break;
            }
        }

        let Some(end) = header_end else {
            return;
        };
        let head = String::from_utf8_lossy(&raw[..end - 4]);
        let mut lines = head.lines();
        let req_line = lines.next().unwrap_or_default();
        let mut parts = req_line.split_whitespace();
        let method = parts.next().unwrap_or("GET");
        let path = parts.next().unwrap_or("/").split('?').next().unwrap_or("/");
        let mut headers = BTreeMap::new();
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
            }
        }
        let body: Value = if content_length > 0 && raw.len() >= end + content_length {
            serde_json::from_slice(&raw[end..end + content_length]).unwrap_or(Value::Null)
        } else {
            Value::Null
        };

        let (status, payload) = Self::route(origin, state, method, path, &headers, &body);
        let encoded = serde_json::to_string(&payload).unwrap();
        let status_text = match status {
            200 => "OK",
            401 => "Unauthorized",
            404 => "Not Found",
            _ => "Error",
        };
        let reply = format!(
            "HTTP/1.1 {status} {status_text}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{encoded}",
            encoded.len()
        );
        let _ = stream.write_all(reply.as_bytes());
    }

    fn route(
        origin: &str,
        state: &Arc<Mutex<GatewayState>>,
        method: &str,
        path: &str,
        headers: &BTreeMap<String, String>,
        body: &Value,
    ) -> (u16, Value) {
        if path.ends_with("/config") && method == "GET" {
            return (
                200,
                json!({
                    "version": 1,
                    "project_origin": origin,
                    "publishable_key": "sb_publishable_cutover",
                    "schema": "dactyl_api",
                }),
            );
        }

        let token = headers
            .get("authorization")
            .and_then(|v| {
                v.strip_prefix("Bearer ")
                    .or_else(|| v.strip_prefix("bearer "))
            })
            .unwrap_or("")
            .trim();
        if token != managed::ACCESS {
            return (
                401,
                json!({"code": "authentication_required", "message": "missing or invalid bearer"}),
            );
        }

        if path.ends_with("/account-status") || path.ends_with("/account-register") {
            return (
                200,
                json!({
                    "version": 1,
                    "account_id": "00000000-0000-0000-0000-000000000101",
                    "project_id": TEST_REPO,
                    "organization_id": "org-cutover-1",
                    "cloud_org_id": "org-cutover-1",
                    "status": "active",
                    "authorization_state": "active",
                    "admin": true,
                    "repo_assigned": true,
                    "backend_authorized": true
                }),
            );
        }
        match path {
            "/rest/v1/rpc/dactyl_query_v1" => {
                let mut st = state.lock().unwrap();
                st.task_queries += 1;
                let sql = body
                    .pointer("/request/sql")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let params = body
                    .pointer("/request/params")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let include_task = if sql.contains("WHERE id = $1") {
                    params
                        .first()
                        .and_then(|p| p.as_str().or_else(|| p.get("Text").and_then(Value::as_str)))
                        == Some(TEST_TASK_ID)
                } else {
                    true
                };
                let columns = vec![
                    "repo_id",
                    "id",
                    "hash",
                    "title",
                    "description",
                    "status",
                    "assignee",
                    "scope",
                    "dir_path",
                    "priority",
                    "category",
                    "tags",
                    "ref",
                    "component",
                    "depends_on",
                    "blocks",
                    "intent_anchor",
                    "created_at",
                    "updated_at",
                    "version",
                ];
                let rows = if include_task {
                    vec![json!({
                        "repo_id": TEST_REPO,
                        "id": TEST_TASK_ID,
                        "hash": TEST_TASK_HASH,
                        "title": "Cut over repository to Darkmatter",
                        "description": "Governed Local-to-Cloud backend transition",
                        "status": "in_progress",
                        "assignee": TEST_AGENT,
                        "scope": "repo",
                        "dir_path": ".",
                        "priority": "high",
                        "category": "feat",
                        "tags": "cloud,cutover",
                        "ref": "",
                        "component": "",
                        "depends_on": "",
                        "blocks": "",
                        "intent_anchor": "",
                        "created_at": "2026-12-04T00:00:00Z",
                        "updated_at": "2026-12-04T00:00:00Z",
                        "version": TEST_TASK_VERSION
                    })]
                } else {
                    Vec::new()
                };
                (
                    200,
                    json!({
                        "columns": columns,
                        "rows": rows,
                        "affected_rows": 0,
                        "generated_keys": []
                    }),
                )
            }
            "/rest/v1/rpc/propodus_proof_acceptance_v1" => {
                let req = body.get("request").unwrap_or(body);
                let action = req["action"].as_str().unwrap_or("");
                if action != "custody_bind" {
                    return (
                        400,
                        json!({"code": "invalid_request", "message": "unexpected action"}),
                    );
                }
                let mut st = state.lock().unwrap();
                st.fencing_counter += 1;
                let fencing_gen = st.fencing_counter;
                let expires_at = decapod::core::time::format_rfc3339_nanos(
                    OffsetDateTime::now_utc() + time::Duration::hours(1),
                )
                .unwrap();
                let record = BoundCustody {
                    task_id: req["task_id"].as_str().unwrap_or("").to_string(),
                    workspace_id: req["workspace_id"].as_str().unwrap_or("").to_string(),
                    custody_id: req["custody_id"].as_str().unwrap_or("").to_string(),
                    task_revision: TEST_TASK_VERSION,
                    fencing_generation: fencing_gen,
                    expires_at: expires_at.clone(),
                };
                st.custody_binds.push(record.clone());
                (
                    200,
                    json!({
                        "version": 1,
                        "profile": "candidate-acceptance-v1",
                        "status": "custody_bound",
                        "operation_id": req["operation_id"],
                        "project_id": TEST_REPO,
                        "task_id": record.task_id,
                        "workspace_id": record.workspace_id,
                        "custody_id": record.custody_id,
                        "task_revision": record.task_revision,
                        "fencing_generation": record.fencing_generation,
                        "authority_generation": 1,
                        "expires_at": record.expires_at
                    }),
                )
            }
            "/rest/v1/rpc/propodus_proof_acceptance_get_v1" => {
                let req = body.get("request").unwrap_or(body);
                let mut st = state.lock().unwrap();
                st.custody_gets += 1;
                let task_id = req["task_id"].as_str().unwrap_or("");
                let custody_id = req["custody_id"].as_str().unwrap_or("");
                let Some(found) = st
                    .custody_binds
                    .iter()
                    .rev()
                    .find(|c| c.task_id == task_id && c.custody_id == custody_id)
                    .cloned()
                else {
                    return (
                        404,
                        json!({"code": "custody_not_found", "message": "custody binding missing"}),
                    );
                };
                (
                    200,
                    json!({
                        "version": 1,
                        "profile": "candidate-acceptance-v1",
                        "status": "custody_current",
                        "project_id": TEST_REPO,
                        "task_id": found.task_id,
                        "workspace_id": found.workspace_id,
                        "custody_id": found.custody_id,
                        "task_revision": found.task_revision,
                        "fencing_generation": found.fencing_generation,
                        "authority_generation": 1,
                        "expires_at": found.expires_at
                    }),
                )
            }
            _ => (
                404,
                json!({"code": "not_found", "message": format!("unknown route {path}")}),
            ),
        }
    }
}

impl Drop for CutoverMockGateway {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {:?} in {} failed: {}",
        args,
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn write_config(root: &Path, backend: &str) {
    fs::create_dir_all(root.join(".decapod")).unwrap();
    fs::write(
        root.join(".decapod/config.toml"),
        format!(
            "schema_version = \"1.0.0\"\n\n[repo]\nproduct_name = \"cutover-repo\"\nbase_branch = \"master\"\nbackend = \"{backend}\"\n"
        ),
    )
    .unwrap();
}

fn sha256_file(path: &Path) -> String {
    let bytes = fs::read(path).expect("read file for sha256");
    format!("{:x}", Sha256::digest(&bytes))
}

fn run_decapod(cwd: &Path, machine: &Path, origin: &str, args: &[&str]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_decapod"));
    cmd.args(args)
        .current_dir(cwd)
        .env("HOME", machine)
        .env("XDG_CONFIG_HOME", machine.join("config"))
        .env("XDG_DATA_HOME", machine.join("data"))
        .env("DECAPOD_CLOUD_TEST_ORIGIN", origin)
        .env("DECAPOD_CLOUD_AUTH_SCHEME", "bearer")
        .env("DECAPOD_HEADLESS", "1")
        .env("DECAPOD_AGENT_ID", TEST_AGENT)
        .env("DECAPOD_TEST_MODE", "1")
        .env("DECAPOD_NO_BROWSER", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env_remove("DECAPOD_CONTAINER_SIGNER_SOCKET")
        .env_remove("DECAPOD_SESSION_PASSWORD")
        .env_remove("DECAPOD_VALIDATE_SKIP_GIT_GATES");
    cmd.output().expect("spawn decapod binary")
}

fn setup_local_repo_with_historical_sqlite(tmp: &TempDir) -> (PathBuf, PathBuf, String) {
    let main_root = tmp.path().join("repo");
    fs::create_dir_all(&main_root).unwrap();
    git(&main_root, &["init", "-q", "-b", "master"]);
    git(&main_root, &["config", "user.name", "Cutover Test"]);
    git(&main_root, &["config", "user.email", "cutover@example.com"]);
    git(
        &main_root,
        &[
            "remote",
            "add",
            "origin",
            &format!("https://github.com/{TEST_REPO}.git"),
        ],
    );
    write_config(&main_root, "local");
    fs::write(main_root.join("README.md"), "# cutover test repo\n").unwrap();
    git(&main_root, &["add", "."]);
    git(&main_root, &["commit", "-q", "-m", "initial local commit"]);

    // Seed historical SQLite database bytes in main_root/.decapod/data/decapod.db
    // that MUST remain untouched across Local-to-Cloud cutover operations.
    let data_dir = main_root.join(".decapod/data");
    fs::create_dir_all(&data_dir).unwrap();
    let historical_db = data_dir.join("decapod.db");
    let sentinel = b"HISTORICAL_LOCAL_SQLITE_SENTINEL_DO_NOT_MUTATE_OR_DELETE_2176";
    fs::write(&historical_db, sentinel).unwrap();
    let original_sha = sha256_file(&historical_db);
    (main_root, historical_db, original_sha)
}

fn seed_cloud_session(root: &Path, machine: &Path, origin: &str) {
    managed::seed_ready(
        root,
        machine,
        origin,
        TEST_REPO,
        Session {
            access_token: managed::ACCESS.into(),
            refresh_token: Some(managed::REFRESH.into()),
            expires_at: OffsetDateTime::now_utc().unix_timestamp() + 900,
        },
    );
}

#[test]
fn local_to_cloud_cutover_worktree_binds_custody_and_preserves_historical_sqlite() {
    let tmp = TempDir::new().unwrap();
    let machine = TempDir::new().unwrap();
    let gw = CutoverMockGateway::start();
    let (main_root, historical_db, original_db_sha) = setup_local_repo_with_historical_sqlite(&tmp);

    // Create a linked Decapod worktree from the local master branch and switch
    // ONLY the worktree's `.decapod/config.toml` to `backend = "cloud"`.
    let wt_dir = main_root.join(format!(
        ".decapod/workspaces/{TEST_AGENT}-{TEST_TASK_ID}-cutover"
    ));
    let branch = format!("agent/{TEST_AGENT}/{TEST_TASK_ID}-cutover");
    fs::create_dir_all(wt_dir.parent().unwrap()).unwrap();
    git(
        &main_root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            &branch,
            wt_dir.to_str().unwrap(),
            "master",
        ],
    );
    write_config(&wt_dir, "cloud");
    git(&wt_dir, &["add", ".decapod/config.toml"]);
    git(
        &wt_dir,
        &["commit", "-q", "-m", "chore(config): cut over to cloud"],
    );

    seed_cloud_session(&main_root, machine.path(), &gw.origin);
    seed_cloud_session(&wt_dir, machine.path(), &gw.origin);

    // 1. `decapod workspace ensure` inside the Cloud cutover worktree must succeed
    //    without `local backend must not receive a remote datastore route` or `CLOUD_CUSTODY_UNBOUND`.
    let ensure_out = run_decapod(
        &wt_dir,
        machine.path(),
        &gw.origin,
        &["workspace", "ensure", "--branch", &branch],
    );
    assert!(
        ensure_out.status.success(),
        "workspace ensure failed during Local->Cloud cutover:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&ensure_out.stdout),
        String::from_utf8_lossy(&ensure_out.stderr),
    );
    {
        let st = gw.state.lock().unwrap();
        assert!(
            !st.custody_binds.is_empty(),
            "expected hosted custody_bind call during cutover workspace ensure"
        );
        assert_eq!(st.custody_binds[0].task_id, TEST_TASK_ID);
    }

    // 2. `decapod todo list --format json` inside the Cloud cutover worktree must route
    //    to hosted Cloud and return the hosted task without touching historical SQLite.
    let todo_out = run_decapod(
        &wt_dir,
        machine.path(),
        &gw.origin,
        &["todo", "--format", "json", "list", "--status", "all"],
    );
    assert!(
        todo_out.status.success(),
        "todo list failed in cutover worktree:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&todo_out.stdout),
        String::from_utf8_lossy(&todo_out.stderr),
    );
    let todo_json: Value = serde_json::from_slice(&todo_out.stdout).expect("parse todo json");
    let items = todo_json["items"].as_array().expect("items array");
    assert!(
        items
            .iter()
            .any(|item| item["id"].as_str() == Some(TEST_TASK_ID)),
        "expected hosted task {TEST_TASK_ID} in cutover todo list: {todo_json}"
    );

    // 3. Direct hosted authoring check and validation store check must verify live Cloud custody
    //    without CLOUD_CUSTODY_UNBOUND or local-route refusal, while preserving historical SQLite.
    let _env_guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let prev_home = std::env::var_os("HOME");
    let prev_xdg_cfg = std::env::var_os("XDG_CONFIG_HOME");
    let prev_xdg_data = std::env::var_os("XDG_DATA_HOME");
    let prev_origin = std::env::var_os("DECAPOD_CLOUD_TEST_ORIGIN");
    let prev_auth_scheme = std::env::var_os("DECAPOD_CLOUD_AUTH_SCHEME");
    let prev_test_mode = std::env::var_os("DECAPOD_TEST_MODE");
    let prev_agent = std::env::var_os("DECAPOD_AGENT_ID");
    let prev_git_prompt = std::env::var_os("GIT_TERMINAL_PROMPT");
    unsafe {
        std::env::set_var("HOME", machine.path());
        std::env::set_var("XDG_CONFIG_HOME", machine.path().join("config"));
        std::env::set_var("XDG_DATA_HOME", machine.path().join("data"));
        std::env::set_var("DECAPOD_CLOUD_TEST_ORIGIN", &gw.origin);
        std::env::set_var("DECAPOD_CLOUD_AUTH_SCHEME", "bearer");
        std::env::set_var("DECAPOD_TEST_MODE", "1");
        std::env::set_var("DECAPOD_AGENT_ID", TEST_AGENT);
        std::env::set_var("GIT_TERMINAL_PROMPT", "0");
    }
    let authoring_res = check_cloud_authoring(&main_root, &wt_dir, TEST_AGENT, true);
    let store = Store {
        kind: StoreKind::Repo,
        root: main_root.join(".decapod/data"),
    };
    let val_res =
        decapod::core::validate::run_validation(&store, &main_root, &wt_dir, false, false, false);
    unsafe {
        if let Some(v) = prev_home {
            std::env::set_var("HOME", v);
        } else {
            std::env::remove_var("HOME");
        }
        if let Some(v) = prev_xdg_cfg {
            std::env::set_var("XDG_CONFIG_HOME", v);
        } else {
            std::env::remove_var("XDG_CONFIG_HOME");
        }
        if let Some(v) = prev_xdg_data {
            std::env::set_var("XDG_DATA_HOME", v);
        } else {
            std::env::remove_var("XDG_DATA_HOME");
        }
        if let Some(v) = prev_origin {
            std::env::set_var("DECAPOD_CLOUD_TEST_ORIGIN", v);
        } else {
            std::env::remove_var("DECAPOD_CLOUD_TEST_ORIGIN");
        }
        if let Some(v) = prev_auth_scheme {
            std::env::set_var("DECAPOD_CLOUD_AUTH_SCHEME", v);
        } else {
            std::env::remove_var("DECAPOD_CLOUD_AUTH_SCHEME");
        }
        if let Some(v) = prev_test_mode {
            std::env::set_var("DECAPOD_TEST_MODE", v);
        } else {
            std::env::remove_var("DECAPOD_TEST_MODE");
        }
        if let Some(v) = prev_git_prompt {
            std::env::set_var("GIT_TERMINAL_PROMPT", v);
        } else {
            std::env::remove_var("GIT_TERMINAL_PROMPT");
        }
        if let Some(v) = prev_agent {
            std::env::set_var("DECAPOD_AGENT_ID", v);
        } else {
            std::env::remove_var("DECAPOD_AGENT_ID");
        }
    }

    assert!(
        authoring_res.is_ok(),
        "check_cloud_authoring failed after cutover ensure: {:?}",
        authoring_res
    );
    let report = val_res.expect("run_validation should execute without crashing on historical db");
    for failure in &report.failures {
        assert!(
            !failure.contains("CLOUD_CUSTODY_UNBOUND")
                && !failure.contains("local backend must not receive a remote datastore route")
                && !failure.contains("Cloud hosted custody invalid")
                && !failure.contains("file is not a database"),
            "unexpected cutover validation failure: {failure}"
        );
    }
    assert!(
        gw.state.lock().unwrap().custody_gets >= 1,
        "expected live get_custody verification during cutover check"
    );

    let prune = decapod::core::workspace::prune_workspaces_report(&wt_dir, true)
        .expect_err("the cutover checkout cannot prune Local workspaces");
    assert!(
        prune
            .to_string()
            .contains("CLOUD_WORKSPACE_CUTOVER_PRUNE_UNAVAILABLE"),
        "unexpected cutover prune result: {prune}"
    );
    assert!(wt_dir.is_dir());

    // 4. Historical main_root/.decapod/data/decapod.db MUST remain intact and byte-for-byte identical!
    assert!(
        historical_db.exists(),
        "historical local decapod.db must never be deleted during cutover"
    );
    assert_eq!(
        sha256_file(&historical_db),
        original_db_sha,
        "historical local decapod.db bytes must remain untouched during cutover"
    );
    assert!(
        !wt_dir.join(".decapod/data/decapod.db").exists(),
        "cutover Cloud worktree must not create a local decapod.db"
    );
}

#[test]
fn new_worktree_from_cloud_branch_inherits_cloud_custody_and_non_cutover_local_fails_closed() {
    let tmp = TempDir::new().unwrap();
    let machine = TempDir::new().unwrap();
    let gw = CutoverMockGateway::start();
    let (main_root, historical_db, original_db_sha) = setup_local_repo_with_historical_sqlite(&tmp);

    // Commit a branch with `backend = "cloud"` while `master` stays `backend = "local"`.
    git(&main_root, &["checkout", "-q", "-b", "feat/cloud-base"]);
    write_config(&main_root, "cloud");
    let config_path = main_root.join(".decapod/config.toml");
    let mut config = fs::read_to_string(&config_path).unwrap();
    config.push_str("\n[workspace]\nmax_concurrent_workspaces = 1\n");
    fs::write(&config_path, config).unwrap();
    git(&main_root, &["add", ".decapod/config.toml"]);
    git(
        &main_root,
        &["commit", "-q", "-m", "commit cloud base branch"],
    );
    git(&main_root, &["checkout", "-q", "master"]);

    seed_cloud_session(&main_root, machine.path(), &gw.origin);

    // 1. Non-cutover Local checkout must STILL reject remote datastore routes fail-closed!
    let local_selection = BackendSelection::from_project(&main_root).expect("local selection");
    let route_err = local_selection
        .route(Some(&gw.origin))
        .expect_err("non-cutover local repo must reject remote route");
    assert!(
        route_err
            .to_string()
            .contains("local backend must not receive a remote datastore route"),
        "unexpected local route error: {route_err}"
    );
    let identity = resolve_repository_identity(&main_root).expect("repo identity");

    let _env_guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let prev_home = std::env::var_os("HOME");
    let prev_xdg_cfg = std::env::var_os("XDG_CONFIG_HOME");
    let prev_xdg_data = std::env::var_os("XDG_DATA_HOME");
    let prev_origin = std::env::var_os("DECAPOD_CLOUD_TEST_ORIGIN");
    let prev_auth_scheme = std::env::var_os("DECAPOD_CLOUD_AUTH_SCHEME");
    let prev_test_mode = std::env::var_os("DECAPOD_TEST_MODE");
    let prev_agent = std::env::var_os("DECAPOD_AGENT_ID");
    let prev_git_prompt = std::env::var_os("GIT_TERMINAL_PROMPT");
    unsafe {
        std::env::set_var("HOME", machine.path());
        std::env::set_var("XDG_CONFIG_HOME", machine.path().join("config"));
        std::env::set_var("XDG_DATA_HOME", machine.path().join("data"));
        std::env::set_var("DECAPOD_CLOUD_TEST_ORIGIN", &gw.origin);
        std::env::set_var("DECAPOD_CLOUD_AUTH_SCHEME", "bearer");
        std::env::set_var("DECAPOD_TEST_MODE", "1");
        std::env::set_var("DECAPOD_AGENT_ID", TEST_AGENT);
        std::env::set_var("GIT_TERMINAL_PROMPT", "0");
    }

    let local_list_err = list_hosted_open_tasks_blocking(&main_root, &identity)
        .expect_err("non-cutover local root must fail closed on hosted task listing");
    assert!(
        local_list_err
            .to_string()
            .contains("local backend must not receive a remote datastore route"),
        "unexpected local list error: {local_list_err}"
    );

    // 2. Provisioning a brand-new worktree off the committed Cloud branch (`feat/cloud-base`)
    //    must automatically inherit Cloud backend and bind hosted Cloud custody without touching SQLite!
    let inherited_branch = format!("agent/{TEST_AGENT}/{TEST_TASK_ID}-inherited");
    let ensure_res = decapod::core::workspace::ensure_workspace(
        &main_root,
        Some(decapod::core::workspace::WorkspaceConfig {
            branch: Some(inherited_branch.clone()),
            use_container: false,
            base_image: None,
            base_branch: Some("feat/cloud-base".to_string()),
        }),
        TEST_AGENT,
    );
    let authoring_after_inherit = ensure_res.as_ref().ok().and_then(|status| {
        status
            .git
            .worktree_path
            .as_deref()
            .map(|wt| check_cloud_authoring(&main_root, wt, TEST_AGENT, true))
    });

    let capacity_after_inherit = ensure_res.as_ref().ok().and_then(|status| {
        status.git.worktree_path.as_deref().map(|worktree| {
            let committed_base = Command::new("git")
                .args(["rev-parse", "feat/cloud-base"])
                .current_dir(&main_root)
                .output()
                .expect("resolve committed Cloud base");
            assert!(committed_base.status.success());
            let base_commit = String::from_utf8(committed_base.stdout).unwrap();
            decapod::core::workspace_capacity::admit_new_workspace(
                worktree,
                &main_root.join(".decapod/workspaces"),
                base_commit.trim(),
                false,
                None,
            )
        })
    });

    unsafe {
        if let Some(v) = prev_home {
            std::env::set_var("HOME", v);
        } else {
            std::env::remove_var("HOME");
        }
        if let Some(v) = prev_xdg_cfg {
            std::env::set_var("XDG_CONFIG_HOME", v);
        } else {
            std::env::remove_var("XDG_CONFIG_HOME");
        }
        if let Some(v) = prev_xdg_data {
            std::env::set_var("XDG_DATA_HOME", v);
        } else {
            std::env::remove_var("XDG_DATA_HOME");
        }
        if let Some(v) = prev_origin {
            std::env::set_var("DECAPOD_CLOUD_TEST_ORIGIN", v);
        } else {
            std::env::remove_var("DECAPOD_CLOUD_TEST_ORIGIN");
        }
        if let Some(v) = prev_auth_scheme {
            std::env::set_var("DECAPOD_CLOUD_AUTH_SCHEME", v);
        } else {
            std::env::remove_var("DECAPOD_CLOUD_AUTH_SCHEME");
        }
        if let Some(v) = prev_test_mode {
            std::env::set_var("DECAPOD_TEST_MODE", v);
        } else {
            std::env::remove_var("DECAPOD_TEST_MODE");
        }
        if let Some(v) = prev_git_prompt {
            std::env::set_var("GIT_TERMINAL_PROMPT", v);
        } else {
            std::env::remove_var("GIT_TERMINAL_PROMPT");
        }
        if let Some(v) = prev_agent {
            std::env::set_var("DECAPOD_AGENT_ID", v);
        } else {
            std::env::remove_var("DECAPOD_AGENT_ID");
        }
    }

    let status = ensure_res.expect("ensure_workspace from Cloud branch must succeed");
    let capacity_error = capacity_after_inherit
        .expect("capacity checked from inherited Cloud workspace")
        .expect_err("one workspace already occupies the committed Cloud capacity");
    let diagnostic = capacity_error.to_string();
    let (_, payload) = diagnostic.split_once(" | diagnostics=").unwrap();
    let capacity: decapod::core::workspace_capacity::AdmissionDiagnostics =
        serde_json::from_str(payload).unwrap();
    assert_eq!(capacity.code, "WORKSPACE_CAPACITY_EXCEEDED");
    assert_eq!(capacity.active_workspaces, 1);
    assert!(
        !capacity.gc_invoked,
        "Cloud cutover must preserve Local custody"
    );
    assert_eq!(
        capacity.gc_outcome,
        decapod::core::workspace_capacity::AdmissionGcOutcome::NotInvoked
    );
    assert_eq!(
        capacity.retry_disposition,
        decapod::core::workspace_capacity::AdmissionRetryDisposition::ReconcileAcceptedCheckout
    );
    assert!(status.git.in_worktree);
    let inherited_wt = status
        .git
        .worktree_path
        .expect("inherited worktree path present");
    assert!(
        decapod::core::cloud_workspace::is_cloud_project(&inherited_wt),
        "new worktree created from Cloud branch must inherit Cloud backend"
    );
    assert!(
        authoring_after_inherit
            .expect("authoring check ran")
            .is_ok(),
        "inherited Cloud worktree must have valid bound Cloud custody"
    );
    assert_eq!(
        sha256_file(&historical_db),
        original_db_sha,
        "historical local decapod.db must remain untouched when creating inherited Cloud worktree"
    );
    assert!(
        !inherited_wt.join(".decapod/data/decapod.db").exists(),
        "inherited Cloud worktree must not create a local decapod.db"
    );
}
