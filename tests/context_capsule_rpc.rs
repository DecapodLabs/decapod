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
fn rpc_context_resolve_tiered_minimal_projection_reduces_envelope_without_dropping_mandatory_facts()
{
    let (_tmp, dir) = setup_repo();

    // Seed an active governed plan with intent, proof hooks, and forbidden path boundary.
    let init = run_decapod(
        &dir,
        &[
            "govern",
            "plan",
            "init",
            "--title",
            "Tiered context projection fixture",
            "--intent",
            "Serve compact minimal governance context for constrained models without dropping obligations",
            "--todo-id",
            "tier-fixture-2274",
            "--proof-hook",
            "cargo test --locked --test context_capsule_rpc",
            "--forbidden-path",
            "secrets/",
        ],
    );
    assert!(
        init.status.success(),
        "plan init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    // Seed local knowledge so we can confirm knowledge survives minimal tier.
    let know = run_decapod(
        &dir,
        &[
            "data",
            "knowledge",
            "add",
            "--id",
            "tier-knowledge-2274",
            "--title",
            "workspace ownership invariant",
            "--text",
            "minimal tier keeps mandatory workspace ownership knowledge",
            "--provenance",
            "cmd:tier-fixture",
        ],
    );
    assert!(
        know.status.success(),
        "knowledge add failed: {}",
        String::from_utf8_lossy(&know.stderr)
    );

    // 1. Default omitted tier remains backwards-compatible `standard`.
    let default_out = run_decapod(
        &dir,
        &[
            "rpc",
            "--op",
            "context.resolve",
            "--params",
            &serde_json::json!({
                "task_id": "tier-fixture-2274",
                "query": "workspace ownership"
            })
            .to_string(),
        ],
    );
    assert!(
        default_out.status.success(),
        "default context.resolve failed: {}",
        String::from_utf8_lossy(&default_out.stderr)
    );
    let default_bytes = default_out.stdout.len();
    let default_payload: Value = serde_json::from_slice(&default_out.stdout).unwrap();
    assert_eq!(default_payload["success"], true);
    assert_eq!(default_payload["result"]["tier"], "standard");
    assert!(
        default_payload["result"]["omitted_sections"].is_null(),
        "standard tier must not report omitted_sections"
    );

    // 2. Explicit `tier: "minimal"` with host_administered_duties reduces total serialized
    //    envelope size substantially while retaining every mandatory governance fact.
    let minimal_out = run_decapod(
        &dir,
        &[
            "rpc",
            "--op",
            "context.resolve",
            "--params",
            &serde_json::json!({
                "task_id": "tier-fixture-2274",
                "query": "workspace ownership",
                "tier": "minimal",
                "host_administered_duties": [
                    "session_lifecycle",
                    "workspace_isolation",
                    "session_lifecycle"
                ]
            })
            .to_string(),
        ],
    );
    assert!(
        minimal_out.status.success(),
        "minimal context.resolve failed: {}",
        String::from_utf8_lossy(&minimal_out.stderr)
    );
    let minimal_bytes = minimal_out.stdout.len();
    let minimal_payload: Value = serde_json::from_slice(&minimal_out.stdout).unwrap();
    assert_eq!(minimal_payload["success"], true);
    assert_eq!(minimal_payload["result"]["tier"], "minimal");
    assert!(
        minimal_bytes * 2 < default_bytes,
        "minimal envelope ({minimal_bytes} bytes) must be < 50% of standard envelope ({default_bytes} bytes)"
    );

    // Mandatory facts preserved identically in minimal tier:
    assert_eq!(
        minimal_payload["result"]["governed_plan"], default_payload["result"]["governed_plan"],
        "minimal tier must preserve full governed_plan contract"
    );
    assert_eq!(
        minimal_payload["mandates"], default_payload["mandates"],
        "minimal tier must never weaken or drop mandates"
    );
    assert_eq!(
        minimal_payload["allowed_next_ops"], default_payload["allowed_next_ops"],
        "minimal tier must preserve allowed_next_ops"
    );
    assert_eq!(
        minimal_payload["result"]["resolved_authority"],
        default_payload["result"]["resolved_authority"],
        "minimal tier must preserve resolved_authority"
    );
    assert_eq!(
        minimal_payload["result"]["local_project_specs"]["canonical_paths"],
        default_payload["result"]["local_project_specs"]["canonical_paths"]
    );
    assert_eq!(
        minimal_payload["result"]["local_project_specs"]["constitution_refs"],
        default_payload["result"]["local_project_specs"]["constitution_refs"]
    );
    assert!(
        minimal_payload["result"]["knowledge"]["records"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|row| row["id"] == "tier-knowledge-2274")),
        "minimal tier must retain relevant knowledge records"
    );
    assert_eq!(
        minimal_payload["context_capsule"]["security"],
        default_payload["context_capsule"]["security"],
        "minimal tier must retain security orientation summary"
    );

    // Duplicated/verbose sections omitted and explicitly reported with drill-down ops:
    assert_eq!(
        minimal_payload["result"]["scoped_fragments"],
        serde_json::json!([])
    );
    assert!(minimal_payload["result"]["local_project_specs"]["intent"].is_null());
    assert!(minimal_payload["result"]["local_project_specs"]["architecture"].is_null());
    assert!(minimal_payload["result"]["local_project_specs"]["interfaces"].is_null());
    assert!(minimal_payload["result"]["local_project_specs"]["validation"].is_null());
    assert!(minimal_payload["result"]["local_project_specs"]["update_guidance"].is_null());
    assert!(minimal_payload["context_capsule"]["fragments"].is_null());
    assert!(minimal_payload["context_capsule"]["spec"].is_null());
    assert!(minimal_payload["context_capsule"]["standards"].is_null());
    let omitted = minimal_payload["result"]["omitted_sections"]
        .as_array()
        .expect("omitted_sections array");
    for expected in [
        "scoped_fragments",
        "local_project_specs.prose",
        "context_capsule.duplicated_prose",
    ] {
        assert!(
            omitted.iter().any(|v| v == expected),
            "omitted_sections must include {expected}: {omitted:?}"
        );
    }
    let drill_down = minimal_payload["result"]["drill_down_ops"]
        .as_array()
        .expect("drill_down_ops array");
    assert!(drill_down.iter().any(|v| {
        v.as_str()
            .is_some_and(|s| s.contains(r#""tier":"standard""#))
    }));
    assert_eq!(
        minimal_payload["result"]["runtime_administered_duties"],
        serde_json::json!(["session_lifecycle", "workspace_isolation"]),
        "host_administered_duties must be deduplicated and surfaced clearly"
    );

    // 3. `tier: "minimal"` + `limit: 0` omits advisory fragments cleanly and is even smaller.
    let minimal_zero_out = run_decapod(
        &dir,
        &[
            "rpc",
            "--op",
            "context.resolve",
            "--params",
            &serde_json::json!({
                "task_id": "tier-fixture-2274",
                "query": "workspace ownership",
                "tier": "minimal",
                "limit": 0
            })
            .to_string(),
        ],
    );
    assert!(minimal_zero_out.status.success());
    let minimal_zero_bytes = minimal_zero_out.stdout.len();
    let minimal_zero_payload: Value = serde_json::from_slice(&minimal_zero_out.stdout).unwrap();
    assert_eq!(minimal_zero_payload["success"], true);
    assert_eq!(
        minimal_zero_payload["result"]["fragments"],
        serde_json::json!([])
    );
    assert!(
        minimal_zero_payload["result"]["omitted_sections"]
            .as_array()
            .is_some_and(|items| items.iter().any(|v| v == "fragments"))
    );
    assert!(
        minimal_zero_bytes <= minimal_bytes,
        "limit=0 minimal envelope ({minimal_zero_bytes}) must be <= limit=1 minimal ({minimal_bytes})"
    );

    // 4. Explicit `tier: "full"` succeeds and reports tier="full".
    let full_out = run_decapod(
        &dir,
        &[
            "rpc",
            "--op",
            "context.resolve",
            "--params",
            &serde_json::json!({
                "task_id": "tier-fixture-2274",
                "query": "workspace ownership",
                "tier": "full"
            })
            .to_string(),
        ],
    );
    assert!(full_out.status.success());
    let full_payload: Value = serde_json::from_slice(&full_out.stdout).unwrap();
    assert_eq!(full_payload["success"], true);
    assert_eq!(full_payload["result"]["tier"], "full");
    assert!(full_payload["result"]["local_project_specs"]["intent"].is_string());

    // 5. Invalid tier value fails closed.
    let invalid_tier = run_decapod(
        &dir,
        &[
            "rpc",
            "--op",
            "context.resolve",
            "--params",
            r#"{"tier":"unsupported_tier"}"#,
        ],
    );
    let invalid_rejected = !invalid_tier.status.success()
        || serde_json::from_slice::<Value>(&invalid_tier.stdout)
            .is_ok_and(|v| v["success"] == false);
    assert!(invalid_rejected, "unknown tier must fail closed");

    // 6. Malformed/empty host_administered_duties fails closed.
    let invalid_duty = run_decapod(
        &dir,
        &[
            "rpc",
            "--op",
            "context.resolve",
            "--params",
            r#"{"tier":"minimal","host_administered_duties":["   "]}"#,
        ],
    );
    let duty_rejected = !invalid_duty.status.success()
        || serde_json::from_slice::<Value>(&invalid_duty.stdout)
            .is_ok_and(|v| v["success"] == false);
    assert!(
        duty_rejected,
        "blank host_administered_duties entry must fail closed"
    );
}
