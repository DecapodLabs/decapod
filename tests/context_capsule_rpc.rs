use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use tempfile::TempDir;

fn run_decapod(dir: &Path, args: &[&str]) -> std::process::Output {
    run_decapod_with_env(dir, args, &[])
}

fn run_decapod_with_env(dir: &Path, args: &[&str], envs: &[(&str, &str)]) -> std::process::Output {
    let executable =
        fs::canonicalize(env!("CARGO_BIN_EXE_decapod")).expect("resolve Decapod test executable");
    let mut cmd = Command::new(executable);
    cmd.current_dir(dir)
        .env("DECAPOD_AGENT_ID", "context-capsule-agent")
        .env("DECAPOD_CLAIM_AUTORUN", "0")
        .args(args);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.output().expect("run decapod with env")
}

fn run_git(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .expect("run git")
}

fn query_repository_knowledge(dir: &Path, machine: &Path, op: &str, stdin: bool) -> Value {
    use std::io::Write;

    let params = if op == "context.resolve" {
        serde_json::json!({"query": "workspace retained knowledge sentinel"})
    } else {
        serde_json::json!({"topic": "workspace retained knowledge sentinel", "scope": "core"})
    };
    let mut child = Command::new(env!("CARGO_BIN_EXE_decapod"));
    child
        .current_dir(dir)
        .env("XDG_CONFIG_HOME", machine)
        .env("DECAPOD_AGENT_ID", "context-store-boundary-fixture")
        .env("DECAPOD_HEADLESS", "1")
        .env_remove("DECAPOD_SESSION_PASSWORD")
        .args(["rpc"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let output = if stdin {
        let mut process = child
            .arg("--stdin")
            .stdin(Stdio::piped())
            .spawn()
            .expect("start stdin RPC");
        let request = serde_json::json!({"id": "fixture-context", "op": op, "params": params});
        process
            .stdin
            .take()
            .unwrap()
            .write_all(request.to_string().as_bytes())
            .unwrap();
        process.wait_with_output().unwrap()
    } else {
        child
            .args(["--op", op, "--params", &params.to_string()])
            .output()
            .unwrap()
    };
    assert!(
        output.status.success(),
        "{op}, stdin={stdin}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["success"], true, "{response}");
    response["result"].clone()
}

#[cfg(target_os = "linux")]
fn observe_store_opens(database: &Path, files: &[&str]) -> std::os::fd::OwnedFd {
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;

    let raw = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
    assert!(raw >= 0, "{}", std::io::Error::last_os_error());
    let watcher = unsafe { std::os::fd::OwnedFd::from_raw_fd(raw) };
    for name in files {
        let path = database.with_file_name(name);
        if path.exists() {
            let path = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
            let watch = unsafe {
                libc::inotify_add_watch(watcher.as_raw_fd(), path.as_ptr(), libc::IN_OPEN)
            };
            assert!(watch >= 0, "{}", std::io::Error::last_os_error());
        }
    }
    watcher
}

#[test]
fn cloud_context_ignores_retained_local_knowledge() {
    let fixture = TempDir::new().unwrap();
    let repo = fixture.path().join("repository");
    fs::create_dir(&repo).unwrap();
    let machine = fixture.path().join("machine");
    let machine_path = machine.to_str().unwrap();
    let envs = [
        ("XDG_CONFIG_HOME", machine_path),
        ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
    ];
    let git = |args: &[&str]| {
        let output = run_git(&repo, args);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init", "-b", "master"]);
    git(&["config", "user.name", "Context fixture"]);
    git(&["config", "user.email", "context-fixture@example.invalid"]);
    git(&["config", "commit.gpgsign", "false"]);
    let call = |args: &[&str]| {
        let output = run_decapod_with_env(&repo, args, &envs);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    call(&[
        "init",
        "--force",
        "--no-container-workspaces",
        "--isolation-mode",
        "worktree",
    ]);
    call(&["docs", "ingest"]);
    call(&["rpc", "--op", "agent.init"]);
    call(&[
        "data",
        "knowledge",
        "add",
        "--id",
        "local-sentinel-1986",
        "--title",
        "workspace retained knowledge sentinel",
        "--text",
        "cedar narwhal",
        "--provenance",
        "cmd:fixture",
    ]);
    git(&["add", "-A"]);
    git(&["commit", "-m", "Seed Local context fixture"]);
    let worktree = repo.join(".decapod/workspaces/context-1986");
    git(&[
        "worktree",
        "add",
        "-b",
        "agent/context-1986",
        worktree.to_str().unwrap(),
    ]);

    let config = |dir: &Path| dir.join(".decapod/config.toml");
    let local = fs::read_to_string(config(&repo)).unwrap();
    let cloud = local.replace("backend = \"local\"", "backend = \"cloud\"");
    assert_ne!(local, cloud);
    let operations = ["context.resolve", "context.capsule.query"];
    for op in operations {
        let packet = query_repository_knowledge(&repo, &machine, op, false);
        let records = packet["knowledge"]["records"].as_array().unwrap();
        assert!(records.iter().any(|row| row["id"] == "local-sentinel-1986"));
        assert!(
            records
                .iter()
                .any(|row| row["provenance"] == serde_json::json!(["cmd:fixture"]))
        );
    }

    let database = repo.join(".decapod/data/decapod.db");
    let conn = decapod::core::db::Connection::open(&database).unwrap();
    conn.execute_batch("PRAGMA journal_mode = WAL").unwrap();
    let audit_count = || -> i64 {
        conn.query_row(
            "SELECT count(*) FROM events WHERE stream = 'broker'",
            [],
            |row| row.get(0),
        )
        .unwrap()
    };
    let prior_audit = audit_count();
    assert!(prior_audit > 0);
    // Keep the connection alive so SQLite leaves the real WAL/SHM files in place.
    let source_files = [
        "decapod.db",
        "decapod.db-wal",
        "decapod.db-shm",
        "decapod.db-journal",
        "decapod.db.lock",
    ];
    let snapshot = || {
        source_files.map(|name| match fs::read(database.with_file_name(name)) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => panic!("{name}: {error}"),
        })
    };
    let before = snapshot();
    assert!(before[1].is_some() && before[2].is_some());
    #[cfg(target_os = "linux")]
    let watcher = observe_store_opens(&database, &source_files);

    let assert_cloud = |dir: &Path| {
        for op in operations {
            for stdin in [false, true] {
                let packet = query_repository_knowledge(dir, &machine, op, stdin);
                assert_eq!(packet["knowledge"]["status"], "cloud_knowledge_unavailable");
                assert_eq!(packet["knowledge"]["records"], serde_json::json!([]));
                assert!(!packet.to_string().contains("cedar narwhal"));
                let file_context = if op == "context.resolve" {
                    &packet["local_project_specs"]["constitution_refs"]
                } else {
                    &packet["sources"]
                };
                assert!(
                    file_context
                        .as_array()
                        .is_some_and(|sources| !sources.is_empty())
                );
            }
        }
    };

    // A candidate can opt in to Cloud before its Local base changes.
    fs::write(config(&worktree), &cloud).unwrap();
    assert_cloud(&worktree);
    // A Local candidate cannot recover Local data after the base selects Cloud.
    fs::write(config(&repo), &cloud).unwrap();
    git(&["add", ".decapod/config.toml"]);
    git(&["commit", "-m", "Select Cloud in accepted configuration"]);
    fs::write(config(&worktree), &local).unwrap();
    assert_cloud(&repo);
    assert_cloud(&worktree);
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        let mut observed = libc::pollfd {
            fd: watcher.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        assert_eq!(
            unsafe { libc::poll(&mut observed, 1, 0) },
            0,
            "a Cloud context process opened a retained Local database file"
        );
    }
    assert!(
        snapshot() == before,
        "retained DB, sidecars and lock file changed"
    );
    assert_eq!(audit_count(), prior_audit, "Local broker audit changed");
    assert!(!worktree.join(".decapod/data").exists());

    let clean = fixture.path().join("fresh-clone");
    git(&["clone", "--local", ".", clean.to_str().unwrap()]);
    assert_cloud(&clean);
    assert!(!clean.join(".decapod/data").exists());
}

fn setup_repo() -> (TempDir, std::path::PathBuf) {
    // Seed a methodology receipt for context-capsule fixture setup only.
    // This prerequisite result is not full publication-readiness proof.

    let tmp = TempDir::new().expect("tmpdir");
    let dir = tmp.path().to_path_buf();

    let init = Command::new("git")
        .current_dir(&dir)
        .args(["init", "-b", "master"])
        .output()
        .expect("git init");
    assert!(init.status.success(), "git init failed");

    // This fixture inspects the host worktree path returned by workspace ensure.
    // Opt out of the repository default container custody mode explicitly.
    let decapod_init = run_decapod(
        &dir,
        &[
            "init",
            "--force",
            "--product-summary",
            "Context Library packages repository information for project contributors.",
            "--no-container-workspaces",
            "--isolation-mode",
            "worktree",
        ],
    );
    assert!(
        decapod_init.status.success(),
        "decapod init failed: {}",
        String::from_utf8_lossy(&decapod_init.stderr)
    );
    let git_name = run_git(&dir, &["config", "user.name", "Decapod Test"]);
    assert!(
        git_name.status.success(),
        "git config user.name failed: {}",
        String::from_utf8_lossy(&git_name.stderr)
    );
    let git_email = run_git(&dir, &["config", "user.email", "test@decapod.local"]);
    assert!(
        git_email.status.success(),
        "git config user.email failed: {}",
        String::from_utf8_lossy(&git_email.stderr)
    );
    let git_add = run_git(&dir, &["add", "-A"]);
    assert!(
        git_add.status.success(),
        "git add failed: {}",
        String::from_utf8_lossy(&git_add.stderr)
    );
    let git_commit = run_git(&dir, &["commit", "-m", "test fixture bootstrap"]);
    assert!(
        git_commit.status.success(),
        "git commit failed: {}",
        String::from_utf8_lossy(&git_commit.stderr)
    );

    let validate = run_decapod_with_env(
        &dir,
        &["govern", "project-check"],
        &[("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1")],
    );
    assert!(
        validate.status.success(),
        "validate failed: {}\n{}",
        String::from_utf8_lossy(&validate.stdout),
        String::from_utf8_lossy(&validate.stderr)
    );
    let receipt_add = run_git(&dir, &["add", ".decapod/governance.json"]);
    assert!(
        receipt_add.status.success(),
        "git add validation receipt failed: {}",
        String::from_utf8_lossy(&receipt_add.stderr)
    );
    let receipt_commit = run_git(&dir, &["commit", "-m", "record validation receipt"]);
    assert!(
        receipt_commit.status.success(),
        "validation receipt commit failed: {}",
        String::from_utf8_lossy(&receipt_commit.stderr)
    );
    let docs_ingest = run_decapod(&dir, &["docs", "ingest"]);
    assert!(
        docs_ingest.status.success(),
        "docs ingest failed: {}",
        String::from_utf8_lossy(&docs_ingest.stderr)
    );
    let session = run_decapod(&dir, &["session", "acquire"]);
    assert!(
        session.status.success(),
        "session acquire failed: {}",
        String::from_utf8_lossy(&session.stderr)
    );
    let init_rpc = run_decapod(&dir, &["rpc", "--op", "agent.init"]);
    assert!(
        init_rpc.status.success(),
        "agent.init failed: {}",
        String::from_utf8_lossy(&init_rpc.stderr)
    );
    let resolve_rpc = run_decapod(&dir, &["rpc", "--op", "context.resolve"]);
    assert!(
        resolve_rpc.status.success(),
        "context.resolve failed: {}",
        String::from_utf8_lossy(&resolve_rpc.stderr)
    );

    let todo_add = run_decapod(&dir, &["todo", "add", "context capsule rpc test"]);
    assert!(
        todo_add.status.success(),
        "todo add failed: {}",
        String::from_utf8_lossy(&todo_add.stderr)
    );
    let todo_payload: Value = serde_json::from_slice(&todo_add.stdout).expect("parse todo add");
    let task_id = todo_payload["id"].as_str().expect("todo id").to_string();

    let claim = run_decapod(&dir, &["todo", "claim", "--id", &task_id]);
    assert!(
        claim.status.success(),
        "todo claim failed: {}",
        String::from_utf8_lossy(&claim.stderr)
    );

    // agent.init/context.resolve may refresh governed artifacts. Commit the
    // fixture state before workspace ensure, which intentionally rejects a
    // dirty protected branch.
    let governance_add = run_git(&dir, &["add", "-A"]);
    assert!(
        governance_add.status.success(),
        "fixture governance git add failed: {}",
        String::from_utf8_lossy(&governance_add.stderr)
    );
    // Content-equal governance updates are no-ops. Commit only when the
    // initialization actually changed a tracked projection.
    let governance_diff = run_git(&dir, &["diff", "--cached", "--quiet"]);
    assert!(
        matches!(governance_diff.status.code(), Some(0 | 1)),
        "fixture staged diff failed: {}",
        String::from_utf8_lossy(&governance_diff.stderr)
    );
    if governance_diff.status.code() == Some(1) {
        let governance_commit = run_git(&dir, &["commit", "-m", "record resolved context"]);
        assert!(
            governance_commit.status.success(),
            "fixture governance commit failed: {}\n{}",
            String::from_utf8_lossy(&governance_commit.stdout),
            String::from_utf8_lossy(&governance_commit.stderr)
        );
    }

    let ensure = run_decapod(&dir, &["workspace", "ensure"]);
    assert!(
        ensure.status.success(),
        "workspace ensure failed: {}",
        String::from_utf8_lossy(&ensure.stderr)
    );
    let ensure_payload: Value =
        serde_json::from_slice(&ensure.stdout).expect("parse workspace ensure output");
    let worktree_path = ensure_payload["worktree_path"]
        .as_str()
        .expect("workspace ensure should return worktree_path")
        .to_string();

    (tmp, std::path::PathBuf::from(worktree_path))
}

#[test]
fn rpc_context_capsule_query_is_deterministic() {
    let (_tmp, dir) = setup_repo();
    let params = r#"{"topic":"proof gates","scope":"interfaces","task_id":"test_77","limit":4}"#;

    let first = run_decapod(
        &dir,
        &["rpc", "--op", "context.capsule.query", "--params", params],
    );
    assert!(
        first.status.success(),
        "first rpc call failed: {}",
        String::from_utf8_lossy(&first.stderr)
    );

    let second = run_decapod(
        &dir,
        &["rpc", "--op", "context.capsule.query", "--params", params],
    );
    assert!(
        second.status.success(),
        "second rpc call failed: {}",
        String::from_utf8_lossy(&second.stderr)
    );

    let first_payload: Value = serde_json::from_slice(&first.stdout).expect("parse first payload");
    let second_payload: Value =
        serde_json::from_slice(&second.stdout).expect("parse second payload");

    assert_eq!(first_payload["success"], true);
    assert_eq!(second_payload["success"], true);

    let first_result = &first_payload["result"];
    let second_result = &second_payload["result"];
    assert_eq!(first_result, second_result, "rpc result must be stable");

    let capsule_hash = first_result["capsule_hash"].as_str().unwrap_or_default();
    assert!(!capsule_hash.is_empty(), "capsule hash missing");
    assert_eq!(
        first_result["policy"]["risk_tier"]
            .as_str()
            .unwrap_or_default(),
        "medium"
    );
}

#[test]
fn rpc_context_capsule_query_write_tracks_touched_path() {
    let (_tmp, dir) = setup_repo();
    let params = r#"{"topic":"workspace rules","scope":"core","task_id":"test_88","write":true}"#;

    let out = run_decapod(
        &dir,
        &["rpc", "--op", "context.capsule.query", "--params", params],
    );
    assert!(
        out.status.success(),
        "rpc write call failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let payload: Value = serde_json::from_slice(&out.stdout).expect("parse payload");
    assert_eq!(payload["success"], true);

    let touched = payload["receipt"]["touched_paths"]
        .as_array()
        .expect("touched paths array");
    assert_eq!(touched.len(), 1, "expected one touched capsule path");

    let touched_path = touched[0].as_str().expect("touched path as str");
    assert!(
        touched_path.ends_with(".decapod/managed/context/test_88.json"),
        "unexpected touched path: {touched_path}"
    );
    assert!(
        std::path::Path::new(touched_path).exists(),
        "expected persisted capsule at {touched_path}"
    );
}

#[test]
fn rpc_context_capsule_query_rejects_unknown_risk_tier() {
    let (_tmp, dir) = setup_repo();
    let params = r#"{"topic":"policy","scope":"interfaces","risk_tier":"unknown-tier"}"#;
    let out = run_decapod(
        &dir,
        &["rpc", "--op", "context.capsule.query", "--params", params],
    );
    assert!(
        !out.status.success(),
        "rpc capsule query should fail for unknown risk tier"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("CAPSULE_RISK_TIER_UNKNOWN"),
        "expected typed risk-tier error, got: {stderr}"
    );
}

#[test]
fn rpc_context_capsule_query_write_auto_binds_workunit_state_ref() {
    let (_tmp, dir) = setup_repo();

    let init = run_decapod(
        &dir,
        &[
            "govern",
            "workunit",
            "init",
            "--task-id",
            "test_654",
            "--intent-ref",
            "intent://rpc-capsule-bind",
        ],
    );
    assert!(
        init.status.success(),
        "workunit init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    let params = r#"{"topic":"rpc bind","scope":"interfaces","task_id":"test_654","write":true}"#;
    let out = run_decapod(
        &dir,
        &["rpc", "--op", "context.capsule.query", "--params", params],
    );
    assert!(
        out.status.success(),
        "rpc write failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let payload: Value = serde_json::from_slice(&out.stdout).expect("parse payload");
    let touched = payload["receipt"]["touched_paths"]
        .as_array()
        .expect("touched paths array");
    let has_workunit_path = touched.iter().any(|v| {
        v.as_str()
            .unwrap_or_default()
            .ends_with(".decapod/data/workunits/test_654.json")
    });
    assert!(
        has_workunit_path,
        "expected touched paths to include bound workunit manifest path"
    );
}

#[test]
fn rpc_context_bundle_round_trip_rejects_tamper_and_stale_inputs() {
    let (_tmp, dir) = setup_repo();
    let init = run_decapod(
        &dir,
        &[
            "govern",
            "workunit",
            "init",
            "--task-id",
            "test_bundle",
            "--intent-ref",
            "intent://portable-handoff",
        ],
    );
    assert!(init.status.success(), "workunit init failed");
    let params = r#"{"topic":"portable handoff","scope":"interfaces","task_id":"test_bundle","limit":4,"uncertainty":["z-unresolved","a-unresolved"],"constraints":["must preserve policy","must retain state refs"]}"#;

    let exported = run_decapod(
        &dir,
        &["rpc", "--op", "context.bundle.export", "--params", params],
    );
    assert!(
        exported.status.success(),
        "bundle export failed: {}",
        String::from_utf8_lossy(&exported.stderr)
    );
    let payload: Value = serde_json::from_slice(&exported.stdout).expect("parse export payload");
    let bundle = payload["result"]["bundle"].clone();
    let bundle_path = payload["result"]["path"].as_str().expect("bundle path");
    assert_eq!(
        bundle["uncertainty"],
        serde_json::json!(["z-unresolved", "a-unresolved"])
    );
    assert_eq!(bundle["constraints"].as_array().unwrap().len(), 2);
    assert!(bundle["project_identity"]["declared_capabilities"].is_array());
    assert_eq!(bundle["workunit"]["task_id"], "test_bundle");
    assert_eq!(
        bundle["workunit"]["intent_ref"],
        "intent://portable-handoff"
    );
    assert!(
        !bundle["bundle_hash"]
            .as_str()
            .unwrap_or_default()
            .is_empty()
    );

    let imported = run_decapod(
        &dir,
        &[
            "rpc",
            "--op",
            "context.bundle.import",
            "--params",
            &format!(r#"{{"path":"{bundle_path}"}}"#),
        ],
    );
    assert!(
        imported.status.success(),
        "bundle import failed: {}",
        String::from_utf8_lossy(&imported.stderr)
    );

    let mut incompatible = bundle.clone();
    incompatible["schema_version"] = Value::String("9.0.0".to_string());
    fs::write(
        bundle_path,
        serde_json::to_vec_pretty(&incompatible).unwrap(),
    )
    .expect("write incompatible bundle");
    let incompatible_result = run_decapod(
        &dir,
        &[
            "rpc",
            "--op",
            "context.bundle.import",
            "--params",
            &format!(r#"{{"path":"{bundle_path}"}}"#),
        ],
    );
    assert!(!incompatible_result.status.success());
    assert!(
        String::from_utf8_lossy(&incompatible_result.stderr)
            .contains("CONTEXT_BUNDLE_INCOMPATIBLE")
    );

    let mut tampered = bundle.clone();
    tampered["bundle_hash"] = Value::String("tampered".to_string());
    fs::write(bundle_path, serde_json::to_vec_pretty(&tampered).unwrap()).expect("tamper bundle");
    let rejected = run_decapod(
        &dir,
        &[
            "rpc",
            "--op",
            "context.bundle.import",
            "--params",
            &format!(r#"{{"path":"{bundle_path}"}}"#),
        ],
    );
    assert!(
        !rejected.status.success(),
        "tampered bundle must be rejected"
    );
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("CONTEXT_BUNDLE_TAMPERED"));

    fs::write(bundle_path, serde_json::to_vec_pretty(&bundle).unwrap()).expect("restore bundle");
    let config_path = dir.join(".decapod/config.toml");
    let config_content = fs::read_to_string(&config_path).expect("read config");
    let mut config: toml::Value = toml::from_str(&config_content).expect("parse config");
    config["repo"]["product_summary"] = toml::Value::String("changed after export".to_string());
    fs::write(
        &config_path,
        toml::to_string_pretty(&config).expect("serialize config"),
    )
    .expect("change config");
    let stale = run_decapod(
        &dir,
        &[
            "rpc",
            "--op",
            "context.bundle.import",
            "--params",
            &format!(r#"{{"path":"{bundle_path}"}}"#),
        ],
    );
    assert!(!stale.status.success(), "stale bundle must be rejected");
    assert!(String::from_utf8_lossy(&stale.stderr).contains("CONTEXT_BUNDLE_STALE"));
}

#[test]
fn rpc_context_resolve_rejects_an_oversized_complete_envelope() {
    let (_tmp, dir) = setup_repo();
    let path = dir.join(".decapod/config.toml");
    let mut config: toml::Value = toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    config["repo"]["product_summary"] = toml::Value::String("bounded context ".repeat(25000));
    fs::write(&path, toml::to_string_pretty(&config).unwrap()).unwrap();
    let result = run_decapod(&dir, &["rpc", "--op", "context.resolve"]);
    // Ordinary RPC operations preserve their existing process-exit convention;
    // semantic refusal is carried by the structured envelope.
    assert!(result.stdout.len() < 256 * 1024);
    let payload: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(payload["success"], false);
    assert_eq!(payload["error"]["code"], "context_budget_exceeded");
    assert!(
        payload["mandates"]
            .as_array()
            .is_some_and(|m| !m.is_empty())
    );
}

#[test]
fn rpc_context_resolve_recovers_current_canonical_intent_with_explicit_task_binding() {
    let (_tmp, dir) = setup_repo();
    let init = run_decapod(
        &dir,
        &[
            "govern",
            "plan",
            "init",
            "--title",
            "design",
            "--intent",
            "Current design A",
            "--todo-id",
            "intent-fixture",
        ],
    );
    assert!(
        init.status.success(),
        "{}",
        String::from_utf8_lossy(&init.stderr)
    );
    for (task, binding) in [("intent-fixture", "bound"), ("unrelated-task", "unbound")] {
        let result = run_decapod(
            &dir,
            &[
                "rpc",
                "--op",
                "context.resolve",
                "--params",
                &serde_json::json!({"task_id":task,"query":"design"}).to_string(),
            ],
        );
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let payload: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(
            payload["result"]["governed_plan"]["intent"],
            "Current design A"
        );
        assert_eq!(payload["result"]["governed_plan"]["task_binding"], binding);
        assert_eq!(payload["result"]["governed_plan"]["state"], "DRAFT");
    }
}

#[test]
fn issue_2051_rpc_context_resolve_separates_as_of_historical_from_current_operative_with_scope_isolation()
 {
    use decapod::core::{
        broker::DbBroker,
        db,
        store::{Store, StoreKind},
    };
    use decapod::plugins::federation;

    let (_tmp, dir) = setup_repo();
    let store = Store {
        kind: StoreKind::Repo,
        root: decapod::core::store::find_governance_root(&dir).join(".decapod/data"),
    };
    db::initialize_knowledge_db(&store.root).unwrap();
    federation::initialize_federation_db(&store.root).unwrap();
    DbBroker::new(&store.root)
        .with_conn(
            &federation::federation_db_path(&store.root),
            "decapod",
            None,
            "policy.init",
            |conn| {
                conn.execute(
                    "INSERT OR REPLACE INTO agents(agent_id, trust_level, updated_at) VALUES('fixture-2051', 'verified', '1Z')",
                    [],
                )?;
                Ok(())
            },
        )
        .unwrap();

    // Day 1 accepted decision for `task-a`, Day 2 untrusted observation, Day 3 revocation,
    // plus an unrelated `task-b` decision that must never leak.
    let decision = federation::add_node(
        &store,
        "Release rollout window",
        "decision",
        "notable",
        "human_confirmed",
        "Release canary rollout requires staged freeze",
        "commit:9999aaaa",
        "accepted",
        "task:task-a",
        Some("2030-01-01T00:00:00Z"),
        "fixture-2051",
    )
    .unwrap();
    federation::record_node_temporal_metadata(
        &store,
        &decision.id,
        &serde_json::json!({
            "event_time": "2030-01-01T00:00:00Z",
            "observed_at": "2030-01-01T00:05:00Z",
            "source_revision": "commit:9999aaaa",
            "repository": "repo:decapod-rpc-2051",
        }),
        "fixture-2051",
    )
    .unwrap();
    let _other_task = federation::add_node(
        &store,
        "Release rollout window",
        "decision",
        "notable",
        "human_confirmed",
        "Task B confidential canary rollout secret",
        "commit:8888bbbb",
        "accepted",
        "task:task-b",
        Some("2030-01-01T00:00:00Z"),
        "fixture-2051",
    )
    .unwrap();
    federation::revoke_node_at(
        &store,
        &decision.id,
        Some("2030-01-03T00:00:00Z"),
        "Revoked after canary incident",
        "fixture-2051",
    )
    .unwrap();

    let fed_id = format!("federation:{}", decision.id);

    // 1. Fresh agent session queries historical `as_of` Day 1.5 -> answers "what was accepted then?"
    let hist = run_decapod(
        &dir,
        &[
            "rpc",
            "--op",
            "context.resolve",
            "--params",
            &serde_json::json!({
                "query": "canary",
                "task_id": "task-a",
                "as_of": "2030-01-01T12:00:00Z"
            })
            .to_string(),
        ],
    );
    assert!(
        hist.status.success(),
        "{}",
        String::from_utf8_lossy(&hist.stderr)
    );
    let hist_json: Value = serde_json::from_slice(&hist.stdout).unwrap();
    assert_eq!(hist_json["success"], true);
    let hist_k = &hist_json["result"]["knowledge"];
    assert_eq!(hist_k["evaluation_mode"], "historical_as_of");
    assert_eq!(hist_k["as_of"], "2030-01-01T12:00:00Z");
    assert_eq!(hist_k["records"].as_array().unwrap().len(), 1);
    assert_eq!(hist_k["records"][0]["id"], fed_id);
    assert_eq!(
        hist_k["records"][0]["temporal"]["decision_effective_at"],
        "2030-01-01T00:00:00Z"
    );
    assert_eq!(
        hist_k["records"][0]["temporal"]["decision_revoked_at"],
        "2030-01-03T00:00:00Z"
    );
    assert!(!hist_json.to_string().contains("Task B confidential"));

    // 2. Fresh agent session queries Day 4 (`as_of = 2030-01-04T00:00:00Z`) and current operative ->
    //    revoked decision is NOT active, preserved in `historical_references`, zero cross-task leak.
    let now_resp = run_decapod(
        &dir,
        &[
            "rpc",
            "--op",
            "context.resolve",
            "--params",
            &serde_json::json!({
                "query": "canary",
                "task_id": "task-a",
                "as_of": "2030-01-04T00:00:00Z"
            })
            .to_string(),
        ],
    );
    assert!(
        now_resp.status.success(),
        "{}",
        String::from_utf8_lossy(&now_resp.stderr)
    );
    let now_json: Value = serde_json::from_slice(&now_resp.stdout).unwrap();
    assert_eq!(now_json["success"], true);
    let now_k = &now_json["result"]["knowledge"];
    assert!(now_k["records"].as_array().unwrap().is_empty());
    assert_eq!(now_k["excluded"]["decision_revoked"], 1);
    assert_eq!(now_k["historical_references"][0]["id"], fed_id);
    assert_eq!(now_k["historical_references"][0]["status"], "revoked");
    assert!(!now_json.to_string().contains("Task B confidential"));
}
