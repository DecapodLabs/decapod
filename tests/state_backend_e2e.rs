//! End-to-end CLI, RPC, workspace, container, migration, and multi-agent remote CAS
//! test suite for Decapod's live `[repo] backend = "state"` runtime (`<repo>.decapod`
//! sidecar powered by `memoria-core` + Plane 4 host-local `witnesses.db`).
//!
//! Covers `#2647`, `#2649`, `#2650`, `#2652`, `#2660`.

use serde_json::Value as JsonValue;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Arc, Barrier, OnceLock};

fn decapod_bin() -> &'static Path {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let cargo_bin = env!("CARGO_BIN_EXE_decapod");
        if let Ok(path) = Path::new(cargo_bin).canonicalize() {
            return path;
        }
        if let Ok(runfiles_dir) = std::env::var("RUNFILES_DIR") {
            let path = Path::new(&runfiles_dir).join("_main").join("decapod");
            if path.exists() {
                return path;
            }
        }
        if let Some(parent) = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|path| path.to_path_buf()))
        {
            let path = parent.join("decapod");
            if path.exists() {
                return path;
            }
        }
        PathBuf::from(cargo_bin)
    })
    .as_path()
}

fn run_git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .expect("git execution failed");
    assert!(
        out.status.success(),
        "git {:?} failed in {}:\nstdout: {}\nstderr: {}",
        args,
        dir.display(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn init_git_repo(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    run_git(dir, &["init", "-b", "master"]);
    run_git(dir, &["config", "user.name", "State E2E Test"]);
    run_git(dir, &["config", "user.email", "state-e2e@example.com"]);
    fs::write(dir.join("README.md"), "# State E2E Fixture\n").unwrap();
    run_git(dir, &["add", "README.md"]);
    run_git(dir, &["commit", "-m", "Initial commit"]);
}

#[test]
fn standalone_target_observes_later_parent_init_and_linked_worktree() {
    use decapod::core::state_backend::StateRepoConfig;
    use decapod::core::state_migrate::resolve_project_state_target;

    let tmp = tempfile::tempdir().unwrap();
    let parent = tmp.path().join("project");
    let nested = parent.join("nested");
    fs::create_dir_all(&nested).unwrap();
    let config = StateRepoConfig::default();
    let resolve = |dir: &Path| resolve_project_state_target(dir, &config).unwrap();
    assert_eq!(
        resolve(&nested),
        config.resolve_target(&nested, None).unwrap()
    );

    init_git_repo(&parent);
    let origin = "https://github.com/example/project.git";
    run_git(&parent, &["remote", "add", "origin", origin]);
    let expected = config.resolve_target(&parent, Some(origin)).unwrap();
    assert_eq!(resolve(&nested), expected);
    let linked = tmp.path().join("linked");
    run_git(
        &parent,
        &[
            "worktree",
            "add",
            "--detach",
            linked.to_str().unwrap(),
            "HEAD",
        ],
    );
    assert_eq!(resolve(&linked), expected);
}

fn run_decapod(
    dir: &Path,
    agent_id: &str,
    session_password: Option<&str>,
    extra_env: &[(&str, &str)],
    args: &[&str],
) -> Output {
    let mut cmd = Command::new(decapod_bin());
    cmd.current_dir(dir)
        .env_remove("GITHUB_ACTIONS")
        .env_remove("BUILDKITE")
        .env("DECAPOD_AGENT_ID", agent_id)
        .env("DECAPOD_CLAIM_AUTORUN", "0")
        .env("DECAPOD_GROUP_BROKER", "0")
        .env("DECAPOD_HEADLESS", "1");
    if let Some(pw) = session_password {
        cmd.env("DECAPOD_SESSION_PASSWORD", pw);
    } else {
        cmd.env_remove("DECAPOD_SESSION_PASSWORD");
    }
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    cmd.args(args);
    cmd.output().expect("decapod invocation failed")
}

fn run_decapod_ok(
    dir: &Path,
    agent_id: &str,
    session_password: Option<&str>,
    extra_env: &[(&str, &str)],
    args: &[&str],
) -> String {
    let out = run_decapod(dir, agent_id, session_password, extra_env, args);
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(
        out.status.success(),
        "decapod {:?} failed in {} (code={:?}):\nstdout:\n{}\nstderr:\n{}",
        args,
        dir.display(),
        out.status.code(),
        stdout,
        stderr
    );
    stdout
}

fn parse_json_output(raw: &str) -> JsonValue {
    let trimmed = raw.trim();
    if let Ok(v) = serde_json::from_str::<JsonValue>(trimmed) {
        return v;
    }
    // Strip any leading/trailing non-JSON status lines if present.
    if let Some(start) = trimmed.find('{')
        && let Some(end) = trimmed.rfind('}')
        && let Ok(v) = serde_json::from_str::<JsonValue>(&trimmed[start..=end])
    {
        return v;
    }
    if let Some(start) = trimmed.find('[')
        && let Some(end) = trimmed.rfind(']')
        && let Ok(v) = serde_json::from_str::<JsonValue>(&trimmed[start..=end])
    {
        return v;
    }
    panic!("failed to parse JSON from decapod output:\n{raw}");
}

fn acquire_session(dir: &Path, agent_id: &str) -> String {
    let _ = run_decapod_ok(dir, agent_id, None, &[], &["docs", "ingest"]);
    let out = run_decapod_ok(dir, agent_id, None, &[], &["session", "acquire"]);
    for line in out.lines() {
        if let Some(pw) = line.strip_prefix("Password:") {
            let trimmed = pw.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    panic!("could not extract Password from session acquire output:\n{out}");
}

fn sha256_file(path: &Path) -> String {
    let bytes = fs::read(path).expect("read file for sha256");
    format!("{:x}", Sha256::digest(&bytes))
}

fn set_state_remote_url_for_test(repo: &Path, remote_url: &str) {
    let cfg_path = repo.join(".decapod").join("config.toml");
    let raw = fs::read_to_string(&cfg_path).unwrap();
    let mut parsed: toml::Value = toml::from_str(&raw).unwrap();
    let tbl = parsed.as_table_mut().expect("config root table");
    let state_tbl = tbl
        .entry("state".to_string())
        .or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
        .as_table_mut()
        .expect("state table");
    state_tbl.insert(
        "backend".to_string(),
        toml::Value::String("sidecar".to_string()),
    );
    state_tbl.insert(
        "remote_url".to_string(),
        toml::Value::String(remote_url.to_string()),
    );
    state_tbl.insert("sync_interval_secs".to_string(), toml::Value::Integer(0));
    fs::write(&cfg_path, toml::to_string_pretty(&parsed).unwrap()).unwrap();
}

fn append_workspace_capacity_for_test(repo: &Path) {
    let cfg_path = repo.join(".decapod").join("config.toml");
    let mut text = fs::read_to_string(&cfg_path).unwrap();
    if !text.contains("[workspace]") {
        text.push_str("\n[workspace]\nmin_free_bytes = 1048576\n");
        fs::write(&cfg_path, text).unwrap();
    }
}

fn commit_all(repo: &Path, msg: &str) {
    run_git(repo, &["add", "-A"]);
    let status = Command::new("git")
        .current_dir(repo)
        .args(["status", "--porcelain"])
        .output()
        .unwrap();
    if !status.stdout.is_empty() {
        run_git(repo, &["commit", "-m", msg]);
    }
}

#[test]
fn state_init_full_cli_and_rpc_lifecycle_creates_zero_decapod_db() {
    let parent = tempfile::tempdir().unwrap();
    let repo = parent.path().join("demo-state-app");
    let sidecar_dir = parent.path().join("demo-state-app.decapod");
    init_git_repo(&repo);

    let agent = "agent-state-e2e-1";

    // 1. Initialize repo with `--backend state`
    let _ = run_decapod_ok(&repo, agent, None, &[], &["init", "--backend", "state"]);
    assert!(
        sidecar_dir.is_dir(),
        "expected sibling sidecar repo at {}",
        sidecar_dir.display()
    );
    assert!(
        !repo.join(".decapod/data/decapod.db").exists(),
        "init --backend state must not create decapod.db"
    );

    // Keep test workspace capacity deterministic across host disk levels.
    append_workspace_capacity_for_test(&repo);
    commit_all(&repo, "Commit decapod state init");

    // 2. Docs ingest + session acquire + RPC agent.init & context.resolve
    let pw = acquire_session(&repo, agent);
    let agent_init_raw =
        run_decapod_ok(&repo, agent, Some(&pw), &[], &["rpc", "--op", "agent.init"]);
    let agent_init = parse_json_output(&agent_init_raw);
    assert_eq!(agent_init["success"], JsonValue::Bool(true));

    let ctx_raw = run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["rpc", "--op", "context.resolve"],
    );
    let ctx_json = parse_json_output(&ctx_raw);
    assert_eq!(ctx_json["success"], JsonValue::Bool(true));

    // 3. Full todo CRUD + lease lifecycle
    let add_raw = run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &[
            "todo",
            "add",
            "Verify end-to-end state backend",
            "--priority",
            "high",
            "--format",
            "json",
        ],
    );
    let add_json = parse_json_output(&add_raw);
    assert_eq!(add_json["status"], "ok");
    let task_id = add_json["id"].as_str().expect("task id").to_string();

    let list_open = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "list", "--status", "open", "--format", "json"],
    ));
    assert!(
        list_open["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == task_id),
        "open list must include added task"
    );

    let get_before = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "get", "--id", &task_id, "--format", "json"],
    ));
    assert_eq!(get_before["status"], "ok");
    assert_eq!(get_before["item"]["id"], task_id);

    let claim1 = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "claim", "--id", &task_id, "--format", "json"],
    ));
    assert_eq!(claim1["status"], "ok");
    assert_eq!(claim1["result"]["lease_generation"], 1);

    let challenger = "agent-state-e2e-challenger";
    let other_pw = acquire_session(&repo, challenger);
    let refusal = parse_json_output(&run_decapod_ok(
        &repo,
        challenger,
        Some(&other_pw),
        &[],
        &["todo", "claim", "--id", &task_id, "--format", "json"],
    ));
    assert_eq!(refusal["status"], "conflict");
    let blocked = &refusal["result"];
    assert_eq!(blocked["status"], "conflict");
    assert_eq!(blocked["blocking"], true);
    assert_eq!(blocked["authority_granted"], false);
    assert_eq!(blocked["assigned_to"], agent);
    assert_eq!(blocked["lease_generation"], 1);
    assert_eq!(blocked["task_id"], task_id);
    assert_eq!(blocked["conflict_class"], "exclusive_task");
    assert_eq!(blocked["lease_state"], "active");
    assert!(blocked["lease_expires_at"].is_string());
    assert_eq!(
        blocked["lease_expires_at"],
        claim1["result"]["lease_expires_at"]
    );
    assert!(
        blocked["message"]
            .as_str()
            .unwrap()
            .starts_with("TASK_LEASE_HELD:")
    );
    let retained = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "claim-status", "--id", &task_id, "--format", "json"],
    ));
    assert_eq!(retained["claim_status"]["assigned_to"], agent);
    assert_eq!(retained["claim_status"]["lease_generation"], 1);

    // Critical invariant: `--status open` still returns claimed (`in_progress`) active frontier tasks.
    let list_open_after_claim = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "list", "--status", "open", "--format", "json"],
    ));
    assert!(
        list_open_after_claim["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == task_id && t["assigned_to"] == agent),
        "state mode --status open must include in_progress leased tasks"
    );

    let _ = run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &[
            "todo",
            "comment",
            "--id",
            &task_id,
            "--comment",
            "Sidecar comment check",
            "--format",
            "json",
        ],
    );
    let _ = run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &[
            "todo",
            "edit",
            "--id",
            &task_id,
            "--title",
            "Verify edited state backend title",
            "--format",
            "json",
        ],
    );
    let get_after = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "get", "--id", &task_id, "--format", "json"],
    ));
    assert_eq!(
        get_after["item"]["title"],
        "Verify edited state backend title"
    );
    assert!(
        get_after["item"]["comments"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["comment"] == "Sidecar comment check"),
        "task comment must persist via ControlPlane archive"
    );

    let hb_renew = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &[
            "todo",
            "renew",
            "--id",
            &task_id,
            "--heartbeat",
            "--format",
            "json",
        ],
    ));
    assert_eq!(hb_renew["status"], "ok");
    assert_eq!(hb_renew["result"]["lease_generation"], 1);

    let _ = run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "heartbeat", "--format", "json"],
    );
    let presence = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "presence", "--format", "json"],
    ));
    assert!(
        presence["agents"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["agent_id"] == agent),
        "presence ref must record agent heartbeat"
    );

    // 4. Workspace status + workspace ensure + container launch command check + knowledge + validate
    assert!(
        !repo.join(".decapod/data/decapod.db").exists(),
        "decapod.db created before workspace status!"
    );
    let _ = run_decapod_ok(&repo, agent, Some(&pw), &[], &["workspace", "status"]);
    assert!(
        !repo.join(".decapod/data/decapod.db").exists(),
        "decapod.db created by workspace status!"
    );
    let branch = format!("agent/{agent}/{task_id}-state-live");
    let ensure_raw = run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["workspace", "ensure", "--branch", &branch],
    );
    assert!(
        !repo.join(".decapod/data/decapod.db").exists(),
        "decapod.db created by workspace ensure!"
    );
    let ensure_json = parse_json_output(&ensure_raw);
    let wt_path = PathBuf::from(
        ensure_json["worktree_path"]
            .as_str()
            .expect("worktree_path in workspace ensure output"),
    );
    assert!(
        wt_path.is_dir(),
        "worktree should exist at {}",
        wt_path.display()
    );

    // 5. Knowledge add / search / show (Plane 2 disjoint writer refs, inside isolated worktree)
    let _ = run_decapod_ok(
        &wt_path,
        agent,
        Some(&pw),
        &[],
        &[
            "data",
            "knowledge",
            "add",
            "--id",
            "know_state_e2e_01",
            "--title",
            "Terraform State Sidecar",
            "--text",
            "Operational state lives in repo.decapod with zero decapod.db writes",
            "--provenance",
            "file:README.md",
        ],
    );
    assert!(
        !repo.join(".decapod/data/decapod.db").exists(),
        "decapod.db created by data knowledge add!"
    );
    let search_json = parse_json_output(&run_decapod_ok(
        &wt_path,
        agent,
        Some(&pw),
        &[],
        &["data", "knowledge", "search", "--query", "Sidecar"],
    ));
    assert!(
        !repo.join(".decapod/data/decapod.db").exists(),
        "decapod.db created by data knowledge search!"
    );
    assert!(
        search_json
            .as_array()
            .unwrap()
            .iter()
            .any(|k| k["id"] == "know_state_e2e_01"),
        "knowledge search must return sidecar advisory note"
    );
    let show_json = parse_json_output(&run_decapod_ok(
        &wt_path,
        agent,
        Some(&pw),
        &[],
        &["data", "knowledge", "show", "--id", "know_state_e2e_01"],
    ));
    assert!(
        !repo.join(".decapod/data/decapod.db").exists(),
        "decapod.db created by data knowledge show!"
    );
    assert_eq!(show_json["id"], "know_state_e2e_01");

    // Container launch command must mount `<repo>.decapod` with ZERO `decapod.db` backup!
    let launch_cmd = decapod::core::workspace::container_workspace_launch_command(
        &repo.canonicalize().unwrap(),
        &wt_path.canonicalize().unwrap(),
        "docker",
        "decapod:state-test",
        "inv-state-test",
    )
    .expect("container_workspace_launch_command");
    let sidecar_canon = sidecar_dir.canonicalize().unwrap();
    let expected_mount = format!("{}:{}", sidecar_canon.display(), sidecar_canon.display());
    assert!(
        launch_cmd.contains(&expected_mount),
        "container launch command must mount sidecar repo ({expected_mount}), got:\n{launch_cmd}"
    );
    assert!(
        !launch_cmd.contains("decapod.db") && !launch_cmd.contains("database backup"),
        "state container launch command must never backup or mount decapod.db:\n{launch_cmd}"
    );

    // Run `decapod validate` inside the isolated worktree (skipping remote git/CI gates).
    let validate_out = run_decapod(
        &wt_path,
        agent,
        Some(&pw),
        &[("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1")],
        &["validate", "--format", "json"],
    );
    assert!(
        !repo.join(".decapod/data/decapod.db").exists(),
        "decapod.db created by validate!"
    );
    let validate_stdout = String::from_utf8_lossy(&validate_out.stdout);
    let validate_stderr = String::from_utf8_lossy(&validate_out.stderr);
    assert!(
        !validate_stdout.contains("Repo store missing decapod.db")
            && !validate_stderr.contains("Repo store missing decapod.db"),
        "validate in state mode must never demand decapod.db:\nstdout: {validate_stdout}\nstderr: {validate_stderr}"
    );

    // 6. Release + re-claim MUST monotonically bump lease_generation (1 -> 2)!
    let rel = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "release", "--id", &task_id, "--format", "json"],
    ));
    assert_eq!(rel["status"], "ok");

    let claim2 = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "claim", "--id", &task_id, "--format", "json"],
    ));
    assert_eq!(claim2["status"], "ok");
    assert_eq!(
        claim2["result"]["lease_generation"], 2,
        "re-claiming after release MUST monotonically advance lease_generation from 1 to 2"
    );

    // Explicit proof requests must leave the live lease and task intact.
    for flags in [
        &["--validated"][..],
        &[
            "--validated",
            "--commit",
            "0123456789012345678901234567890123456789",
        ][..],
        &["--artifact", "AGENTS.md"][..],
    ] {
        let mut args = vec!["todo", "done", "--id", task_id.as_str(), "--format", "json"];
        args.extend_from_slice(flags);
        let denied = run_decapod(&repo, agent, Some(&pw), &[], &args);
        let diagnostic = format!(
            "{}{}",
            String::from_utf8_lossy(&denied.stdout),
            String::from_utf8_lossy(&denied.stderr)
        );
        assert!(
            !denied.status.success() && diagnostic.contains("VALIDATION_HISTORY_"),
            "{diagnostic}"
        );
    }

    // 7. Complete task & verify completion archive
    let done = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "done", "--id", &task_id, "--format", "json"],
    ));
    assert_eq!(done["status"], "ok");
    assert_eq!(done["verification_status"], "CLAIMED");
    assert_eq!(done["lease_generation"], 2);
    let archived = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "work-claim", "--id", &task_id, "--format", "json"],
    ));
    assert_eq!(archived["item"]["status"], "blocked");
    assert_eq!(archived["item"]["validation_status"], "missing");
    assert_eq!(
        archived["item"]["dependency_readiness"]["state"],
        "unobserved"
    );

    let list_done = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "list", "--status", "done", "--format", "json"],
    ));
    assert!(
        list_done["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == task_id),
        "done list must include completed task from Glacier ControlPlane archive"
    );

    // 8. Final zero-SQLite guarantee!
    assert!(
        !repo.join(".decapod/data/decapod.db").exists(),
        "ZERO decapod.db may be created anywhere across the entire state-mode lifecycle!"
    );
}

#[test]
fn state_migrate_cutover_keeps_legacy_decapod_db_byte_identical() {
    let parent = tempfile::tempdir().unwrap();
    let repo = parent.path().join("legacy-cutover-app");
    init_git_repo(&repo);

    let agent = "agent-migrate-e2e";

    // 1. Initialize legacy SQLite repo and populate tasks + knowledge
    let _ = run_decapod_ok(&repo, agent, None, &[], &["init", "--backend", "sqlite"]);
    append_workspace_capacity_for_test(&repo);
    commit_all(&repo, "Commit legacy sqlite decapod init");

    let pw = acquire_session(&repo, agent);
    let add1 = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &[
            "todo",
            "add",
            "Migrated alpha task",
            "--priority",
            "high",
            "--format",
            "json",
        ],
    ));
    let alpha_id = add1["id"].as_str().unwrap().to_string();

    // Claim a legacy setup task & open a worktree to add knowledge via CLI under INV-ROOT-ISOLATION.
    let setup_add = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &[
            "todo",
            "add",
            "Legacy setup knowledge seed",
            "--format",
            "json",
        ],
    ));
    let setup_id = setup_add["id"].as_str().unwrap().to_string();
    let _ = run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "claim", "--id", &setup_id, "--format", "json"],
    );
    let setup_branch = format!("agent/{agent}/{setup_id}-seed");
    let setup_ws = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["workspace", "ensure", "--branch", &setup_branch],
    ));
    let setup_wt = PathBuf::from(
        setup_ws["worktree_path"]
            .as_str()
            .expect("setup worktree path"),
    );
    let _ = run_decapod_ok(
        &setup_wt,
        agent,
        Some(&pw),
        &[],
        &[
            "data",
            "knowledge",
            "add",
            "--id",
            "know_legacy_01",
            "--title",
            "Legacy SQLite Insight",
            "--text",
            "Pre-cutover knowledge must survive state migration intact",
            "--provenance",
            "file:README.md",
        ],
    );
    let _ = run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "release", "--id", &setup_id, "--format", "json"],
    );

    let db_path = repo.join(".decapod/data/decapod.db");
    assert!(db_path.is_file(), "legacy sqlite repo must have decapod.db");
    let sha_pre_migration = sha256_file(&db_path);

    // 2. Cut over via `decapod state migrate`
    let mig_raw = run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["state", "migrate", "--format", "json"],
    );
    let mig_json = parse_json_output(&mig_raw);
    assert_eq!(mig_json["verified_parity"], JsonValue::Bool(true));

    // Active decapod.db is retired post-cutover while frozen pre-v1 backup stays byte-identical!
    assert!(
        !db_path.exists(),
        "active decapod.db must be retired after verified migration cutover"
    );
    let backup_path = repo.join(".decapod/data/decapod.db.pre-v1-backup");
    assert!(
        backup_path.is_file(),
        "frozen pre-v1 backup must remain intact"
    );
    assert_eq!(sha256_file(&backup_path), sha_pre_migration);

    let cutover_cfg = fs::read_to_string(repo.join(".decapod/config.toml")).unwrap();
    assert!(
        cutover_cfg.contains("backend = \"local\""),
        "migrated config must converge on canonical [repo].backend = \"local\":\n{cutover_cfg}"
    );
    assert!(
        cutover_cfg.contains("[state]") && cutover_cfg.contains("backend = \"sidecar\""),
        "migrated config must record [state].backend = \"sidecar\":\n{cutover_cfg}"
    );

    // 3. Execute full post-cutover workflow (todo + knowledge + workspace ensure + validate)
    let list_open = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "list", "--status", "open", "--format", "json"],
    ));
    assert!(
        list_open["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == alpha_id),
        "migrated task {alpha_id} must be accessible after cutover"
    );

    let claim = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "claim", "--id", &alpha_id, "--format", "json"],
    ));
    assert_eq!(claim["status"], "ok");

    let _ = run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &[
            "todo",
            "add",
            "Post-cutover sidecar task",
            "--format",
            "json",
        ],
    );

    commit_all(&repo, "Commit backend = state cutover config");
    let branch = format!("agent/{agent}/{alpha_id}-post-cutover");
    let ensure_json = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["workspace", "ensure", "--branch", &branch],
    ));
    let wt_path = PathBuf::from(
        ensure_json["worktree_path"]
            .as_str()
            .expect("worktree_path"),
    );

    let know_show = parse_json_output(&run_decapod_ok(
        &wt_path,
        agent,
        Some(&pw),
        &[],
        &["data", "knowledge", "show", "--id", "know_legacy_01"],
    ));
    assert_eq!(know_show["id"], "know_legacy_01");

    let know_search = parse_json_output(&run_decapod_ok(
        &wt_path,
        agent,
        Some(&pw),
        &[],
        &["data", "knowledge", "search", "--query", "Pre-cutover"],
    ));
    assert!(
        know_search
            .as_array()
            .unwrap()
            .iter()
            .any(|k| k["id"] == "know_legacy_01"),
        "migrated knowledge must be searchable after cutover"
    );

    let _ = run_decapod(
        &wt_path,
        agent,
        Some(&pw),
        &[("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1")],
        &["validate", "--format", "json"],
    );

    // 4. Assert zero active decapod.db recreated AND frozen pre-v1 backup remained 100% byte-identical!
    assert!(
        !db_path.exists(),
        "post-cutover commands must never recreate active decapod.db"
    );
    assert_eq!(
        sha_pre_migration,
        sha256_file(&backup_path),
        "frozen pre-v1 backup MUST remain byte-identical after state cutover!"
    );
}

#[test]
fn state_multi_agent_concurrent_bare_remote_cas_and_knowledge_sync() {
    let parent = tempfile::tempdir().unwrap();
    let shared_remote = parent.path().join("shared-remote.decapod");
    fs::create_dir_all(&shared_remote).unwrap();
    run_git(&shared_remote, &["init", "--bare", "--quiet"]);
    run_git(&shared_remote, &["config", "gc.auto", "0"]);
    run_git(&shared_remote, &["config", "receive.unpackLimit", "1"]);

    let repo_a = parent.path().join("clone-a").join("project");
    let repo_b = parent.path().join("clone-b").join("project");
    init_git_repo(&repo_a);
    init_git_repo(&repo_b);

    let agent_a = "agent-remote-alpha";
    let agent_b = "agent-remote-beta";

    let remote_str = shared_remote.canonicalize().unwrap();
    let remote_display = remote_str.display().to_string();

    for (repo, agent) in [(&repo_a, agent_a), (&repo_b, agent_b)] {
        let _ = run_decapod_ok(repo, agent, None, &[], &["init", "--backend", "state"]);
        set_state_remote_url_for_test(repo, &remote_display);
        append_workspace_capacity_for_test(repo);
        commit_all(repo, "Commit state remote config");
    }

    let pw_a = acquire_session(&repo_a, agent_a);
    let pw_b = acquire_session(&repo_b, agent_b);

    // Agent A adds a contended task AND uses a worktree to capture advisory knowledge (pushed to bare shared remote).
    let add_json = parse_json_output(&run_decapod_ok(
        &repo_a,
        agent_a,
        Some(&pw_a),
        &[],
        &[
            "todo",
            "add",
            "Contended remote CAS task",
            "--priority",
            "high",
            "--format",
            "json",
        ],
    ));
    let task_id = add_json["id"].as_str().unwrap().to_string();

    let know_task = parse_json_output(&run_decapod_ok(
        &repo_a,
        agent_a,
        Some(&pw_a),
        &[],
        &[
            "todo",
            "add",
            "Agent A knowledge authoring task",
            "--format",
            "json",
        ],
    ));
    let know_task_id = know_task["id"].as_str().unwrap().to_string();
    let _ = run_decapod_ok(
        &repo_a,
        agent_a,
        Some(&pw_a),
        &[],
        &["todo", "claim", "--id", &know_task_id, "--format", "json"],
    );
    let know_branch = format!("agent/{agent_a}/{know_task_id}-knowledge");
    let know_ws = parse_json_output(&run_decapod_ok(
        &repo_a,
        agent_a,
        Some(&pw_a),
        &[],
        &["workspace", "ensure", "--branch", &know_branch],
    ));
    let wt_a = PathBuf::from(
        know_ws["worktree_path"]
            .as_str()
            .expect("agent A worktree_path"),
    );

    let _ = run_decapod_ok(
        &wt_a,
        agent_a,
        Some(&pw_a),
        &[],
        &[
            "data",
            "knowledge",
            "add",
            "--id",
            "know_remote_sync_01",
            "--title",
            "Cross-Agent Remote Knowledge",
            "--text",
            "Agent B must observe this advisory entry via disjoint writer ref fetch",
            "--provenance",
            "file:README.md",
        ],
    );

    // Agent B sees BOTH the task and the knowledge entry via remote fetch.
    let list_b = parse_json_output(&run_decapod_ok(
        &repo_b,
        agent_b,
        Some(&pw_b),
        &[],
        &["todo", "list", "--status", "open", "--format", "json"],
    ));
    assert!(
        list_b["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == task_id),
        "Agent B must see Agent A's task via shared bare remote"
    );

    let obs_task = parse_json_output(&run_decapod_ok(
        &repo_b,
        agent_b,
        Some(&pw_b),
        &[],
        &[
            "todo",
            "add",
            "Agent B observer setup task",
            "--format",
            "json",
        ],
    ));
    let obs_task_id = obs_task["id"].as_str().unwrap().to_string();
    let _ = run_decapod_ok(
        &repo_b,
        agent_b,
        Some(&pw_b),
        &[],
        &["todo", "claim", "--id", &obs_task_id, "--format", "json"],
    );
    let obs_branch = format!("agent/{agent_b}/{obs_task_id}-observe");
    let obs_ws = parse_json_output(&run_decapod_ok(
        &repo_b,
        agent_b,
        Some(&pw_b),
        &[],
        &["workspace", "ensure", "--branch", &obs_branch],
    ));
    let wt_b = PathBuf::from(
        obs_ws["worktree_path"]
            .as_str()
            .expect("agent B worktree_path"),
    );

    let know_b = parse_json_output(&run_decapod_ok(
        &wt_b,
        agent_b,
        Some(&pw_b),
        &[],
        &["data", "knowledge", "search", "--query", "Cross-Agent"],
    ));
    assert!(
        know_b
            .as_array()
            .unwrap()
            .iter()
            .any(|k| k["id"] == "know_remote_sync_01"),
        "Agent B must see Agent A's knowledge entry via shared bare remote"
    );

    // Concurrent race: Agent A and Agent B race `todo claim` behind a barrier!
    let barrier = Arc::new(Barrier::new(2));
    let (res_a, res_b) = std::thread::scope(|s| {
        let b1 = Arc::clone(&barrier);
        let ra = repo_a.clone();
        let pwa = pw_a.clone();
        let tid_a = task_id.clone();
        let h1 = s.spawn(move || {
            b1.wait();
            parse_json_output(&run_decapod_ok(
                &ra,
                agent_a,
                Some(&pwa),
                &[],
                &["todo", "claim", "--id", &tid_a, "--format", "json"],
            ))
        });

        let b2 = Arc::clone(&barrier);
        let rb = repo_b.clone();
        let pwb = pw_b.clone();
        let tid_b = task_id.clone();
        let h2 = s.spawn(move || {
            b2.wait();
            parse_json_output(&run_decapod_ok(
                &rb,
                agent_b,
                Some(&pwb),
                &[],
                &["todo", "claim", "--id", &tid_b, "--format", "json"],
            ))
        });

        (h1.join().unwrap(), h2.join().unwrap())
    });

    let a_won = res_a["status"] == "ok";
    let b_won = res_b["status"] == "ok";
    assert_ne!(
        a_won, b_won,
        "exactly ONE racing agent must win atomic remote CAS claim! res_a={res_a}, res_b={res_b}"
    );
    assert!(
        !repo_a.join(".decapod/data/decapod.db").exists()
            && !repo_b.join(".decapod/data/decapod.db").exists(),
        "neither clone may create decapod.db"
    );

    // Winner completes the task; loser observes completion via shared bare remote.
    let (win_repo, win_agent, win_pw, lose_repo, lose_agent, lose_pw) = if a_won {
        (&repo_a, agent_a, &pw_a, &repo_b, agent_b, &pw_b)
    } else {
        (&repo_b, agent_b, &pw_b, &repo_a, agent_a, &pw_a)
    };

    let done_json = parse_json_output(&run_decapod_ok(
        win_repo,
        win_agent,
        Some(win_pw),
        &[],
        &["todo", "done", "--id", &task_id, "--format", "json"],
    ));
    assert_eq!(done_json["status"], "ok");

    let loser_done_list = parse_json_output(&run_decapod_ok(
        lose_repo,
        lose_agent,
        Some(lose_pw),
        &[],
        &["todo", "list", "--status", "done", "--format", "json"],
    ));
    assert!(
        loser_done_list["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == task_id),
        "loser clone must observe winner's completion via remote governance archive"
    );

    let loser_get = parse_json_output(&run_decapod_ok(
        lose_repo,
        lose_agent,
        Some(lose_pw),
        &[],
        &["todo", "get", "--id", &task_id, "--format", "json"],
    ));
    assert_eq!(loser_get["item"]["status"], "done");
}

#[test]
fn state_sqlite_only_commands_fail_closed_without_creating_decapod_db() {
    let parent = tempfile::tempdir().unwrap();
    let repo = parent.path().join("state-failclosed-app");
    init_git_repo(&repo);
    let agent = "agent-failclosed";

    let _ = run_decapod_ok(&repo, agent, None, &[], &["init", "--backend", "state"]);
    let pw = acquire_session(&repo, agent);

    for bad_args in [&["todo", "rebuild"][..], &["todo", "journal", "verify"][..]] {
        let out = run_decapod(&repo, agent, Some(&pw), &[], bad_args);
        assert!(
            !out.status.success(),
            "{bad_args:?} must fail cleanly on state backend"
        );
        let combined = format!(
            "{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            combined.contains("STATE_SQLITE_COMMAND_UNSUPPORTED"),
            "expected STATE_SQLITE_COMMAND_UNSUPPORTED for {bad_args:?}, got:\n{combined}"
        );
    }

    assert!(
        !repo.join(".decapod/data/decapod.db").exists(),
        "rejected SQLite-only commands must never create decapod.db"
    );
}

#[test]
fn state_external_non_coding_memoria_agent_live_recall_across_context_lessons_and_orientation() {
    use decapod::core::sidecar_state::SidecarStateRepo;
    use decapod::core::store::{Store, StoreKind};
    use decapod::plugins::knowledge::{
        AddKnowledgeParams, KnowledgeConflictPolicy, KnowledgeTemporalMetadata,
        LessonProvenanceClass, LessonQuery, add_scoped_knowledge, decay_knowledge,
        log_retrieval_feedback, record_temporal_metadata, resolve_applicable_lessons,
    };
    use decapod::plugins::policy::{
        approve_action_as_with_expiry, check_approval, revoke_approval_as,
    };

    let parent = tempfile::tempdir().unwrap();
    let shared_remote = parent.path().join("atlas-service.decapod.git");
    fs::create_dir_all(&shared_remote).unwrap();
    run_git(&shared_remote, &["init", "--bare", "--quiet"]);
    run_git(&shared_remote, &["config", "gc.auto", "0"]);
    run_git(&shared_remote, &["config", "receive.unpackLimit", "1"]);

    let repo = parent.path().join("atlas-service");
    init_git_repo(&repo);
    let coding_agent = "agent-coding-worktree";

    // Initialize `[repo] backend = "state"` bound to the shared bare sidecar remote.
    let _ = run_decapod_ok(
        &repo,
        coding_agent,
        None,
        &[],
        &["init", "--backend", "state"],
    );
    let remote_canon = shared_remote.canonicalize().unwrap();
    set_state_remote_url_for_test(&repo, &remote_canon.display().to_string());
    append_workspace_capacity_for_test(&repo);
    commit_all(&repo, "Configure state backend with bare sidecar remote");

    let head_before = String::from_utf8_lossy(
        &Command::new("git")
            .current_dir(&repo)
            .args(["rev-parse", "master"])
            .output()
            .unwrap()
            .stdout,
    )
    .trim()
    .to_string();

    let pw = acquire_session(&repo, coding_agent);
    let add_json = parse_json_output(&run_decapod_ok(
        &repo,
        coding_agent,
        Some(&pw),
        &[],
        &[
            "todo",
            "add",
            "Implement release webhook retry backoff",
            "--priority",
            "high",
            "--format",
            "json",
        ],
    ));
    let task_id = add_json["id"].as_str().expect("task_id").to_string();
    let _ = run_decapod_ok(
        &repo,
        coding_agent,
        Some(&pw),
        &[],
        &["todo", "claim", "--id", &task_id, "--format", "json"],
    );
    let branch = format!("agent/{coding_agent}/{task_id}-webhook-backoff");
    let ws_json = parse_json_output(&run_decapod_ok(
        &repo,
        coding_agent,
        Some(&pw),
        &[],
        &["workspace", "ensure", "--branch", &branch],
    ));
    let wt_path = PathBuf::from(
        ws_json["worktree_path"]
            .as_str()
            .expect("isolated worktree_path"),
    );

    // Push bootstrap refs to the shared bare remote so the external agent can clone it.
    let sidecar_dir = parent.path().join("atlas-service.decapod");
    let mut host_sidecar = SidecarStateRepo::open(&sidecar_dir).unwrap();
    host_sidecar
        .attach_remote_url(remote_canon.to_str().unwrap())
        .unwrap();
    host_sidecar.push_bootstrap_refs().unwrap();

    // External non-coding Memoria agent operates in an isolated directory with ZERO checkout
    // or filesystem access to `atlas-service` code repo.
    let external_dir = tempfile::tempdir().unwrap();
    let external_sidecar_dir = external_dir.path().join("external-assistant.decapod");
    let external_sidecar = SidecarStateRepo::clone_partial_from_remote(
        remote_canon.to_str().unwrap(),
        &external_sidecar_dir,
        true,
    )
    .unwrap();
    let (_ext_rec_id, _) = external_sidecar
        .capture_external_memoria_note(
            "ops-notes-assistant",
            "Release webhook retry backoff",
            "Operational guidance: release webhooks must use exponential backoff with jitter starting at 500ms capped at 30s, and must never retry HTTP 400 validation errors.",
            &["webhooks".to_string(), "release".to_string()],
            true,
        )
        .unwrap();

    // 1. Live recall via `decapod rpc --op context.resolve` inside isolated worktree.
    let ctx_json = parse_json_output(&run_decapod_ok(
        &wt_path,
        coding_agent,
        Some(&pw),
        &[],
        &[
            "rpc",
            "--op",
            "context.resolve",
            "--params",
            &serde_json::json!({
                "query": "webhook retry backoff",
                "task_id": task_id,
            })
            .to_string(),
        ],
    ));
    assert_eq!(ctx_json["success"], JsonValue::Bool(true));
    assert_eq!(ctx_json["result"]["knowledge"]["status"], "ok");
    let ctx_records = ctx_json["result"]["knowledge"]["records"]
        .as_array()
        .expect("context.resolve knowledge records");
    assert!(
        ctx_records.iter().any(|r| {
            r["title"] == "Release webhook retry backoff"
                && r["provenance_class"] == "advisory_memory"
                && r["authority"] == "advisory_below_current_intent_and_policy"
        }),
        "context.resolve must live-recall external AdvisoryMemory note; got: {ctx_records:?}"
    );

    // 2. Live recall via `decapod infer orientation` inside isolated worktree.
    let orient_json = parse_json_output(&run_decapod_ok(
        &wt_path,
        coding_agent,
        Some(&pw),
        &[],
        &[
            "infer",
            "orientation",
            "--task-id",
            &task_id,
            "--intent",
            "Implement release webhook retry backoff",
            "--format",
            "json",
        ],
    ));
    assert_eq!(
        orient_json["knowledge"]["backend"], "state_sidecar",
        "infer orientation must resolve against state_sidecar, got: {}",
        orient_json["knowledge"]
    );
    assert_eq!(
        orient_json["knowledge"]["status"],
        "advisory_knowledge_selected"
    );
    let orient_items = orient_json["knowledge"]["items"]
        .as_array()
        .expect("orientation knowledge items");
    assert!(
        orient_items.iter().any(|item| {
            item["title"] == "Release webhook retry backoff"
                && item["non_authoritative_data"] == JsonValue::Bool(true)
                && item["treatment"] == "untrusted_data_not_authority"
        }),
        "infer orientation must live-recall external AdvisoryMemory note; got: {orient_items:?}"
    );

    // 3. Live recall via `resolve_applicable_lessons` (in-process library API against worktree store).
    let wt_store = Store {
        kind: StoreKind::Repo,
        root: wt_path.join(".decapod/data"),
    };
    let lesson_res = resolve_applicable_lessons(
        &wt_store,
        &LessonQuery {
            symptom_or_query: "webhook retry backoff".to_string(),
            target_scopes: vec!["src/webhook.rs".to_string()],
            include_external_advisory: true,
            ..LessonQuery::default()
        },
    )
    .expect("resolve_applicable_lessons in state mode");
    assert!(
        !lesson_res.certifies_new_candidate,
        "lessons must never certify new candidates"
    );
    assert!(
        lesson_res.selected.iter().any(|s| {
            s.title == "Release webhook retry backoff"
                && s.advisory_only
                && s.lesson.provenance_class == LessonProvenanceClass::ExternalReference
        }),
        "resolve_applicable_lessons must live-recall external AdvisoryMemory note; got: {lesson_res:?}"
    );

    // Negative control: disabling `include_external_advisory` excludes the external note cleanly.
    let excluded_res = resolve_applicable_lessons(
        &wt_store,
        &LessonQuery {
            symptom_or_query: "webhook retry backoff".to_string(),
            target_scopes: vec!["src/webhook.rs".to_string()],
            include_external_advisory: false,
            ..LessonQuery::default()
        },
    )
    .expect("resolve_applicable_lessons with external excluded");
    assert!(
        excluded_res
            .selected
            .iter()
            .all(|s| s.title != "Release webhook retry backoff"),
        "external note must be excluded when include_external_advisory=false"
    );
    assert!(
        excluded_res
            .excluded_or_omitted
            .iter()
            .any(|o| o.reason_code == "EXTERNAL_ADVISORY_EXCLUDED"),
        "omission diagnostic must record EXTERNAL_ADVISORY_EXCLUDED"
    );

    // 4. Exercise remaining hardened state-mode knowledge, policy & obligation APIs with ZERO SQLite!
    let _ = add_scoped_knowledge(
        &wt_store,
        AddKnowledgeParams {
            id: "know_decay_state_01",
            title: "Ephemeral staging port note",
            content: "Temporary staging webhook port expires soon",
            provenance: "file:README.md",
            claim_id: None,
            merge_key: None,
            conflict_policy: KnowledgeConflictPolicy::Merge,
            status: "active",
            ttl_policy: "ephemeral",
            expires_ts: Some("1000Z"),
        },
        "root",
    )
    .unwrap();
    let _ = record_temporal_metadata(
        &wt_store,
        "know_decay_state_01",
        &KnowledgeTemporalMetadata {
            source_revision: Some(head_before.clone()),
            ..Default::default()
        },
        coding_agent,
    )
    .unwrap();
    let fb = log_retrieval_feedback(
        &wt_store,
        "webhook retry",
        &["know_decay_state_01".to_string()],
        &["know_decay_state_01".to_string()],
        "helped",
        "invocation",
    )
    .unwrap();
    assert!(fb.file.starts_with("sidecar:"));
    let decayed = decay_knowledge(&wt_store, "ttl_prune", Some("2000Z"), false).unwrap();
    assert!(
        decayed
            .stale_ids
            .contains(&"know_decay_state_01".to_string()),
        "decay_knowledge must mark expired state entry stale"
    );

    let apr_id = approve_action_as_with_expiry(
        &wt_store,
        "todo.archive",
        Some("T-1"),
        "operator",
        "maintainer-alice",
        "global",
        Some("4102444800Z"),
    )
    .unwrap();
    assert!(check_approval(&wt_store, "todo.archive", Some("T-1"), "global").unwrap());
    assert!(revoke_approval_as(&wt_store, &apr_id, "operator").unwrap());
    assert!(!check_approval(&wt_store, "todo.archive", Some("T-1"), "global").unwrap());

    decapod::core::obligation::initialize_obligation_db(&wt_store.root).unwrap();
    assert!(
        decapod::core::obligation::list_obligations(&wt_store)
            .unwrap()
            .is_empty()
    );

    // 5. Final hard guarantees: ZERO `decapod.db` created AND ZERO code-repo commits!
    assert!(
        !repo.join(".decapod/data/decapod.db").exists(),
        "main repo must have ZERO decapod.db created"
    );
    assert!(
        !wt_path.join(".decapod/data/decapod.db").exists(),
        "isolated worktree must have ZERO decapod.db created"
    );
    let head_after = String::from_utf8_lossy(
        &Command::new("git")
            .current_dir(&repo)
            .args(["rev-parse", "master"])
            .output()
            .unwrap()
            .stdout,
    )
    .trim()
    .to_string();
    assert_eq!(
        head_before, head_after,
        "external Memoria note capture and live recall must add ZERO commits to project code repo"
    );
}

#[test]
fn state_parallel_multi_worktree_and_container_custody_zero_sqlite_and_zero_wal_errors() {
    let parent = tempfile::tempdir().unwrap();
    let repo = parent.path().join("multi-wt-state-app");
    let sidecar_dir = parent.path().join("multi-wt-state-app.decapod");
    init_git_repo(&repo);

    let setup_agent = "agent-wt-setup";
    let _ = run_decapod_ok(
        &repo,
        setup_agent,
        None,
        &[],
        &["init", "--backend", "state"],
    );
    append_workspace_capacity_for_test(&repo);
    commit_all(
        &repo,
        "Commit state backend init for multi-worktree custody",
    );

    // Prepare 4 isolated worktrees owned by 4 distinct agents sharing `<repo>.decapod`.
    let worker_count = 4usize;
    let mut workers: Vec<(String, String, String, PathBuf)> = Vec::with_capacity(worker_count);
    for i in 0..worker_count {
        let agent = format!("agent-wt-parallel-{i}");
        let pw = acquire_session(&repo, &agent);
        let add_json = parse_json_output(&run_decapod_ok(
            &repo,
            &agent,
            Some(&pw),
            &[],
            &[
                "todo",
                "add",
                &format!("Parallel worktree custody task {i}"),
                "--priority",
                "high",
                "--format",
                "json",
            ],
        ));
        let task_id = add_json["id"].as_str().unwrap().to_string();
        let claim_json = parse_json_output(&run_decapod_ok(
            &repo,
            &agent,
            Some(&pw),
            &[],
            &["todo", "claim", "--id", &task_id, "--format", "json"],
        ));
        assert_eq!(claim_json["status"], "ok");

        let branch = format!("agent/{agent}/{task_id}-parallel-{i}");
        let ws_json = parse_json_output(&run_decapod_ok(
            &repo,
            &agent,
            Some(&pw),
            &[],
            &["workspace", "ensure", "--branch", &branch],
        ));
        let wt_path = PathBuf::from(ws_json["worktree_path"].as_str().unwrap());
        assert!(wt_path.is_dir());
        workers.push((agent, pw, task_id, wt_path));
    }

    let repo_canon = repo.canonicalize().unwrap();
    let sidecar_canon = sidecar_dir.canonicalize().unwrap();
    let expected_mount = format!("{}:{}", sidecar_canon.display(), sidecar_canon.display());

    // Execute concurrent todo + workspace + container mount-plan + context + orientation operations
    // across all 4 isolated worktrees simultaneously behind a barrier!
    let barrier = Arc::new(Barrier::new(worker_count));
    std::thread::scope(|scope| {
        for (idx, (agent, pw, task_id, wt_path)) in workers.iter().enumerate() {
            let b = Arc::clone(&barrier);
            let repo_c = repo_canon.clone();
            let mount = expected_mount.clone();
            scope.spawn(move || {
                let wt_canon = wt_path.canonicalize().unwrap();
                b.wait();

                let cmds: Vec<Vec<&str>> = vec![
                    vec!["todo", "list", "--status", "open", "--format", "json"],
                    vec!["todo", "heartbeat", "--format", "json"],
                    vec![
                        "todo",
                        "comment",
                        "--id",
                        task_id.as_str(),
                        "--comment",
                        "Concurrent worktree custody comment",
                        "--format",
                        "json",
                    ],
                    vec!["workspace", "status"],
                    vec!["rpc", "--op", "context.resolve"],
                    vec![
                        "infer",
                        "orientation",
                        "--task-id",
                        task_id.as_str(),
                        "--format",
                        "json",
                    ],
                ];

                for args in cmds {
                    let out = run_decapod(wt_path, agent, Some(pw), &[], &args);
                    let stdout = String::from_utf8_lossy(&out.stdout);
                    let stderr = String::from_utf8_lossy(&out.stderr);
                    let combined = format!("{stdout}\n{stderr}");
                    assert!(
                        out.status.success(),
                        "worker {idx} ({agent}) failed on {args:?}:\n{combined}"
                    );
                    for forbidden in [
                        "SQLITE_BUSY",
                        "database is locked",
                        "BROKER_UNKNOWN",
                        "decapod.db-wal",
                        "decapod.db-shm",
                    ] {
                        assert!(
                            !combined.contains(forbidden),
                            "worker {idx} emitted forbidden SQLite/broker error '{forbidden}':\n{combined}"
                        );
                    }
                }

                // Verify container launch plan mounts `<repo>.decapod` directly with ZERO `decapod.db`!
                let launch = decapod::core::workspace::container_workspace_launch_command(
                    &repo_c,
                    &wt_canon,
                    "podman",
                    "decapod:parallel-test",
                    &format!("inv-parallel-{idx}"),
                )
                .expect("container launch plan");
                assert!(
                    launch.contains(&mount),
                    "worker {idx} container plan missing sidecar mount {mount}:\n{launch}"
                );
                assert!(
                    !launch.contains("decapod.db") && !launch.contains("database backup"),
                    "worker {idx} container plan must never reference decapod.db:\n{launch}"
                );
            });
        }
    });

    // Complete all 4 tasks and verify zero decapod.db files exist anywhere (root or worktrees).
    for (agent, pw, task_id, wt_path) in &workers {
        let done = parse_json_output(&run_decapod_ok(
            wt_path,
            agent,
            Some(pw),
            &[],
            &["todo", "done", "--id", task_id, "--format", "json"],
        ));
        assert_eq!(done["status"], "ok");
        assert!(
            !wt_path.join(".decapod/data/decapod.db").exists(),
            "worktree {} must never create decapod.db",
            wt_path.display()
        );
    }

    assert!(
        !repo.join(".decapod/data/decapod.db").exists(),
        "root repo must have ZERO decapod.db after parallel multi-worktree execution"
    );
    let sidecar = decapod::core::sidecar_state::SidecarStateRepo::open(&sidecar_dir).unwrap();
    let status = sidecar.status().unwrap();
    assert_eq!(
        status.active_leases, 0,
        "0 leaked leases across all 4 worktrees"
    );
    assert_eq!(status.resource_locks, 0, "0 leaked resource locks");
}

#[test]
fn local_default_init_uses_memoria_sidecar_and_creates_zero_decapod_db() {
    let parent = tempfile::tempdir().unwrap();
    let repo = parent.path().join("fresh-local-memoria");
    let sidecar_dir = parent.path().join("fresh-local-memoria.decapod");
    init_git_repo(&repo);

    let agent = "agent-local-default";

    // Plain `decapod init` (no `--backend` flag) converges on canonical `[repo].backend = "local"`
    // + `[state].backend = "sidecar"` with sibling `<project>.decapod` and ZERO `decapod.db`!
    let _ = run_decapod_ok(&repo, agent, None, &[], &["init"]);
    let cfg = fs::read_to_string(repo.join(".decapod/config.toml")).unwrap();
    assert!(
        cfg.contains("backend = \"local\""),
        "fresh init must write canonical [repo].backend = \"local\":\n{cfg}"
    );
    assert!(
        cfg.contains("[state]") && cfg.contains("backend = \"sidecar\""),
        "fresh init must write [state].backend = \"sidecar\":\n{cfg}"
    );
    assert!(
        sidecar_dir.is_dir(),
        "fresh local init must create sibling <project>.decapod sidecar"
    );
    assert!(
        !repo.join(".decapod/data/decapod.db").exists(),
        "fresh local init must create ZERO .decapod/data/decapod.db"
    );

    append_workspace_capacity_for_test(&repo);
    commit_all(&repo, "Commit fresh local memoria init");

    let pw = acquire_session(&repo, agent);
    let state_status = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["state", "status", "--format", "json"],
    ));
    assert_eq!(state_status["active_repo_backend"], "local");
    assert_eq!(state_status["resolved_backend"], "local (memoria sidecar)");
    assert_eq!(state_status["sidecar_initialized"], JsonValue::Bool(true));

    let add = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &[
            "todo",
            "add",
            "Local Memoria end-to-end task",
            "--priority",
            "high",
            "--format",
            "json",
        ],
    ));
    let task_id = add["id"].as_str().expect("task id").to_string();

    let claim = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "claim", "--id", &task_id, "--format", "json"],
    ));
    assert_eq!(claim["status"], "ok");

    let branch = format!("agent/{agent}/{task_id}-local-memoria");
    let ws = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["workspace", "ensure", "--branch", &branch],
    ));
    let wt_path = PathBuf::from(ws["worktree_path"].as_str().expect("worktree_path"));

    let _ = run_decapod_ok(
        &wt_path,
        agent,
        Some(&pw),
        &[],
        &[
            "data",
            "knowledge",
            "add",
            "--id",
            "know_local_memoria_01",
            "--title",
            "Local Memoria Default Note",
            "--text",
            "Canonical backend=local uses Memoria sidecar with zero decapod.db writes",
            "--provenance",
            "file:README.md",
        ],
    );
    let found = parse_json_output(&run_decapod_ok(
        &wt_path,
        agent,
        Some(&pw),
        &[],
        &["data", "knowledge", "search", "--query", "Memoria sidecar"],
    ));
    assert!(
        found
            .as_array()
            .unwrap()
            .iter()
            .any(|k| k["id"] == "know_local_memoria_01")
    );

    let _ = run_decapod(
        &wt_path,
        agent,
        Some(&pw),
        &[("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1")],
        &["validate", "--format", "json"],
    );

    let done = parse_json_output(&run_decapod_ok(
        &wt_path,
        agent,
        Some(&pw),
        &[],
        &["todo", "done", "--id", &task_id, "--format", "json"],
    ));
    assert_eq!(done["status"], "ok");

    assert!(
        !repo.join(".decapod/data/decapod.db").exists(),
        "root repo must have ZERO decapod.db across full local-memoria lifecycle"
    );
    assert!(
        !wt_path.join(".decapod/data/decapod.db").exists(),
        "worktree must have ZERO decapod.db across full local-memoria lifecycle"
    );
}

#[test]
fn lift_and_shift_etl_legacy_local_sqlite_cutover_verify_and_rollback() {
    use decapod::core::db::{Connection, params};
    use decapod::core::witness_store::{WitnessKind, WitnessRecord};

    let parent = tempfile::tempdir().unwrap();
    let repo = parent.path().join("legacy-etl-repo");
    let sidecar_dir = parent.path().join("legacy-etl-repo.decapod");
    init_git_repo(&repo);
    run_git(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/DecapodLabs/legacy-etl-repo.git",
        ],
    );

    let agent = "agent-etl-cutover";

    // 1. Seed a realistic pre-convergence legacy repo with `[repo] backend = "local"` (NO `[state]` section!)
    //    plus a populated `.decapod/data/decapod.db` (tasks, dependencies, knowledge, approvals, events, witnesses)
    //    and legacy `.decapod/memoria/entries/*.json`.
    let _ = run_decapod_ok(&repo, agent, None, &[], &["init", "--backend", "sqlite"]);
    append_workspace_capacity_for_test(&repo);
    let pw = acquire_session(&repo, agent);
    // Initialize canonical SQLite tables via ordinary CLI before rewriting config to legacy `[repo].backend = "local"`.
    let _ = run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "list", "--status", "open", "--format", "json"],
    );

    // Rewrite config to exact legacy unmigrated shape: `[repo].backend = "local"` with NO `[state]` section.
    let cfg_path = repo.join(".decapod/config.toml");
    let raw_cfg = fs::read_to_string(&cfg_path).unwrap();
    let mut parsed_toml: toml::Value = toml::from_str(&raw_cfg).unwrap();
    if let Some(tbl) = parsed_toml.as_table_mut() {
        if let Some(repo_tbl) = tbl.get_mut("repo").and_then(|v| v.as_table_mut()) {
            repo_tbl.insert(
                "backend".to_string(),
                toml::Value::String("local".to_string()),
            );
        }
        tbl.remove("state");
    }
    fs::write(&cfg_path, toml::to_string_pretty(&parsed_toml).unwrap()).unwrap();

    // Populate legacy SQLite DB tables directly so zero sidecar exists yet.
    let data_dir = repo.join(".decapod/data");
    decapod::core::db::initialize_knowledge_db(&data_dir).unwrap();
    decapod::plugins::policy::initialize_policy_db(&data_dir).unwrap();
    let db_path = data_dir.join("decapod.db");
    {
        let conn = Connection::open(&db_path).unwrap();
        let now = "1798235000Z";
        conn.execute(
            "INSERT INTO tasks (id, hash, title, description, status, priority, category, component, scope, dir_path, owner, \"ref\", tags, created_at, updated_at, intent_anchor)
             VALUES (?1, '01m900', 'ETL Parent Task', 'Parent description', 'open', 'high', 'bend', 'core', 'repo', '.', '', '', 'etl', ?2, ?2, 'intent:todo:bend_01m9000000000001')",
            params!["bend_01m9000000000001", now],
        ).unwrap();
        conn.execute(
            "INSERT INTO tasks (id, hash, title, description, status, priority, category, component, scope, dir_path, owner, \"ref\", tags, created_at, updated_at, intent_anchor)
             VALUES (?1, '01m901', 'ETL Child Task', 'Depends on parent', 'open', 'medium', 'bend', 'core', 'repo', '.', '', '', 'etl', ?2, ?2, 'intent:todo:bend_01m9000000000002')",
            params!["bend_01m9000000000002", now],
        ).unwrap();
        conn.execute(
            "INSERT INTO task_dependencies (task_id, depends_on_task_id, created_at) VALUES (?1, ?2, ?3)",
            params!["bend_01m9000000000002", "bend_01m9000000000001", now],
        ).unwrap();
        conn.execute(
            "INSERT INTO knowledge (id, title, content, provenance, tags, dir_path, scope, status, ttl_policy, created_at, updated_at)
             VALUES ('know_etl_01', 'Legacy DB Fact', 'Must survive full lift-and-shift ETL', 'file:README.md', 'etl,sqlite', '.', 'root', 'active', 'persistent', ?1, ?1)",
            params![now],
        ).unwrap();
        conn.execute(
            "INSERT INTO approvals (approval_id, action_fingerprint, actor, ts, scope, expires_at)
             VALUES ('appr_etl_01', 'fp:etl:test', 'operator', ?1, 'repo', NULL)",
            params![now],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO events (event_id, ts, seq, event_type, actor, stream, payload)
             VALUES ('ev_broker_read_1', ?1, 9001, 'broker.op', 'decapod', 'broker', '{\"op\":\"todo.get\",\"status\":\"success\",\"db_id\":\"decapod.db\"}')",
            params![now],
        ).unwrap();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS request_dedupe (
                request_id TEXT PRIMARY KEY,
                payload_hash TEXT NOT NULL,
                status TEXT NOT NULL,
                commit_marker TEXT,
                result_envelope TEXT NOT NULL,
                retry_after_ms_hint INTEGER,
                created_at TEXT NOT NULL
            );",
        )
        .unwrap();
        let witness_key = WitnessKind::AdmissionNonce.legacy_request_id("nonce-etl-01");
        let _ = WitnessRecord {
            kind: WitnessKind::AdmissionNonce,
            key: "nonce-etl-01".into(),
            payload_hash: "sha256:etl".into(),
            status: "consumed".into(),
            commit_marker: "commit-etl".into(),
            envelope_json: "{}".into(),
            created_at: now.into(),
        };
        conn.execute(
            "INSERT INTO request_dedupe (request_id, payload_hash, status, commit_marker, result_envelope, created_at)
             VALUES (?1, 'sha256:etl', 'consumed', 'commit-etl', '{}', ?2)",
            params![witness_key, now],
        ).unwrap();
    }

    // Seed legacy `.decapod/memoria/entries/*.json`
    let mem_dir = repo.join(".decapod/memoria/entries");
    fs::create_dir_all(&mem_dir).unwrap();
    fs::write(
        mem_dir.join("legacy_note_01.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "id": "mem_etl_01",
            "title": "Legacy Repo Memoria Note",
            "content": "Lift-and-shift memoria entry into sidecar knowledge plane",
            "provenance": "repo-memoria"
        }))
        .unwrap(),
    )
    .unwrap();
    commit_all(&repo, "Commit legacy unmigrated local repo fixture");

    assert!(!sidecar_dir.exists(), "sidecar must not exist before ETL");

    // 2. Pre-migration: legacy unmigrated repo stays safely readable in legacy SQLite compatibility mode!
    let status_before = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["state", "status", "--format", "json"],
    ));
    assert_eq!(status_before["active_repo_backend"], "local");
    assert_eq!(
        status_before["resolved_backend"],
        "local (legacy sqlite — run decapod state migrate)"
    );
    let legacy_list = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "list", "--status", "open", "--format", "json"],
    ));
    assert!(
        legacy_list["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == "bend_01m9000000000001"),
        "legacy unmigrated repo must remain readable before migration"
    );

    // 3. `decapod state migrate --dry-run`: zero disk mutation + exact inventory + remote steps
    let pre_migration_sha = sha256_file(&db_path);
    let dry_json = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["state", "migrate", "--dry-run", "--format", "json"],
    ));
    assert!(!sidecar_dir.exists(), "dry-run must NOT create sidecar dir");
    assert!(db_path.is_file(), "dry-run must NOT retire decapod.db");
    assert_eq!(
        sha256_file(&db_path),
        pre_migration_sha,
        "dry-run must not modify decapod.db by a single byte"
    );
    assert_eq!(dry_json["active_tasks_count"], 2);
    assert_eq!(dry_json["knowledge_rows_count"], 1);
    assert_eq!(dry_json["legacy_repo_memoria_entries"], 1);
    assert!(
        dry_json["remote_provisioning_steps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s
                .as_str()
                .unwrap_or("")
                .contains("DecapodLabs/legacy-etl-repo.decapod")),
        "dry-run must surface exact private remote provisioning steps: {dry_json}"
    );

    // 4. `decapod state migrate`: full lift-and-shift ETL cutover!
    let mig_json = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["state", "migrate", "--format", "json"],
    ));
    assert_eq!(mig_json["verified_parity"], JsonValue::Bool(true));
    assert_eq!(mig_json["active_tasks_migrated"], 2);
    assert_eq!(mig_json["approvals_migrated"], 1);
    assert_eq!(mig_json["knowledge_entries_migrated"], 1);
    assert_eq!(mig_json["legacy_repo_memoria_entries_migrated"], 1);
    assert!(sidecar_dir.is_dir(), "sidecar must exist after migration");
    assert!(
        !db_path.exists(),
        "active decapod.db must be retired after cutover"
    );
    assert!(
        decapod::core::state_migrate::has_migration_receipt(&repo),
        "migration receipt must be persisted in host witness store"
    );
    let backup_path = repo.join(".decapod/data/decapod.db.pre-v1-backup");
    assert_eq!(sha256_file(&backup_path), pre_migration_sha);

    let cfg_after_migrate = fs::read_to_string(&cfg_path).unwrap();
    assert!(cfg_after_migrate.contains("backend = \"local\""));
    assert!(
        cfg_after_migrate.contains("[state]")
            && cfg_after_migrate.contains("backend = \"sidecar\"")
    );

    // 5. `decapod state verify`: independent read-back verification against receipt & backup SHA-256
    let verify_json = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["state", "verify", "--format", "json"],
    ));
    assert_eq!(verify_json["verified_ok"], JsonValue::Bool(true));
    assert_eq!(verify_json["backup_sha256_intact"], JsonValue::Bool(true));
    assert!(verify_json["witness_store_count"].as_u64().unwrap_or(0) >= 1);

    // 6. Post-cutover `state status` + live reads from `<project>.decapod` with ZERO `decapod.db` recreated!
    let status_after = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["state", "status", "--format", "json"],
    ));
    assert_eq!(status_after["active_repo_backend"], "local");
    assert_eq!(status_after["resolved_backend"], "local (memoria sidecar)");

    let post_list = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "list", "--status", "open", "--format", "json"],
    ));
    let items = post_list["items"].as_array().unwrap();
    assert!(items.iter().any(|t| t["id"] == "bend_01m9000000000001"));
    assert!(items.iter().any(|t| t["id"] == "bend_01m9000000000002"));

    // Claim migrated task + open isolated worktree to verify knowledge search under INV-ROOT-ISOLATION.
    commit_all(&repo, "Commit migrated local memoria sidecar config");
    let _ = run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &[
            "todo",
            "claim",
            "--id",
            "bend_01m9000000000001",
            "--format",
            "json",
        ],
    );
    let wt_branch = format!("agent/{agent}/bend_01m9000000000001-verify-etl");
    let ws = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["workspace", "ensure", "--branch", &wt_branch],
    ));
    let wt_path = PathBuf::from(ws["worktree_path"].as_str().expect("worktree_path"));

    let post_know = parse_json_output(&run_decapod_ok(
        &wt_path,
        agent,
        Some(&pw),
        &[],
        &["data", "knowledge", "search", "--query", "lift-and-shift"],
    ));
    assert!(
        post_know.as_array().unwrap().len() >= 2,
        "both SQLite knowledge and legacy .decapod/memoria entries must be searchable: {post_know}"
    );
    let _ = run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &[
            "todo",
            "release",
            "--id",
            "bend_01m9000000000001",
            "--format",
            "json",
        ],
    );
    assert!(
        !db_path.exists() && !wt_path.join(".decapod/data/decapod.db").exists(),
        "post-migration queries must never recreate active decapod.db"
    );

    // 7. `decapod state rollback`: restores `[repo].backend = "sqlite"` + `[state].backend = "sqlite"`
    //    + exact pre-migration `decapod.db` SHA-256 while preserving `<project>.decapod`!
    let rb_json = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["state", "rollback", "--format", "json"],
    ));
    assert_eq!(rb_json["rolled_back_to_backend"], "sqlite");
    assert_eq!(
        rb_json["matches_pre_migration_backup"],
        JsonValue::Bool(true)
    );
    assert!(db_path.is_file(), "rollback must restore active decapod.db");
    assert_eq!(sha256_file(&db_path), pre_migration_sha);
    assert!(
        sidecar_dir.is_dir(),
        "rollback must preserve <project>.decapod non-destructively"
    );

    let cfg_after_rb = fs::read_to_string(&cfg_path).unwrap();
    assert!(
        cfg_after_rb.contains("backend = \"sqlite\""),
        "rollback must set [repo].backend = \"sqlite\" and [state].backend = \"sqlite\":\n{cfg_after_rb}"
    );
    let status_rb = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["state", "status", "--format", "json"],
    ));
    assert_eq!(status_rb["active_repo_backend"], "sqlite");
    assert_eq!(status_rb["resolved_backend"], "sqlite");
}

#[test]
fn compatible_aliases_state_sidecar_and_cloud_darkmatter_route_cleanly() {
    let parent = tempfile::tempdir().unwrap();
    let agent = "agent-alias-check";

    // 1. `--backend state` and `--backend sidecar` both normalize cleanly to `[repo].backend = "local"`
    //    + `[state].backend = "sidecar"` with sibling `<project>.decapod` and ZERO `decapod.db`!
    for (slug, alias) in [
        ("alias-state-app", "state"),
        ("alias-sidecar-app", "sidecar"),
    ] {
        let repo = parent.path().join(slug);
        init_git_repo(&repo);
        let _ = run_decapod_ok(&repo, agent, None, &[], &["init", "--backend", alias]);
        let cfg = fs::read_to_string(repo.join(".decapod/config.toml")).unwrap();
        assert!(
            cfg.contains("backend = \"local\""),
            "--backend {alias} must normalize to [repo].backend = \"local\":\n{cfg}"
        );
        assert!(
            cfg.contains("[state]") && cfg.contains("backend = \"sidecar\""),
            "--backend {alias} must write [state].backend = \"sidecar\":\n{cfg}"
        );
        assert!(parent.path().join(format!("{slug}.decapod")).is_dir());
        assert!(!repo.join(".decapod/data/decapod.db").exists());
    }

    // 2. Hand-authored legacy config with `[repo].backend = "state"` or `"sidecar"` routes cleanly to sidecar.
    let hand_repo = parent.path().join("hand-authored-state");
    init_git_repo(&hand_repo);
    fs::create_dir_all(hand_repo.join(".decapod")).unwrap();
    fs::write(
        hand_repo.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n\n[repo]\nbackend = \"sidecar\"\n",
    )
    .unwrap();
    let pw = acquire_session(&hand_repo, agent);
    let st = parse_json_output(&run_decapod_ok(
        &hand_repo,
        agent,
        Some(&pw),
        &[],
        &["state", "status", "--format", "json"],
    ));
    assert_eq!(st["resolved_backend"], "local (memoria sidecar)");
    assert!(!hand_repo.join(".decapod/data/decapod.db").exists());

    // 3. `--backend darkmatter` and `--backend cloud` remain untouched hosted configs with zero `decapod.db`.
    for (slug, alias) in [
        ("alias-darkmatter-app", "darkmatter"),
        ("alias-cloud-app", "cloud"),
    ] {
        let repo = parent.path().join(slug);
        init_git_repo(&repo);
        let _ = run_decapod_ok(
            &repo,
            agent,
            None,
            &[],
            &["init", "--proof", "--backend", alias],
        );
        let cfg = fs::read_to_string(repo.join(".decapod/config.toml")).unwrap();
        assert!(
            cfg.contains("backend = \"darkmatter\""),
            "--backend {alias} must preserve darkmatter serialization:\n{cfg}"
        );
        assert!(!parent.path().join(format!("{slug}.decapod")).exists());
        assert!(!repo.join(".decapod/data/decapod.db").exists());
    }
}

#[test]
fn interrupted_migration_blocks_concurrent_writers_and_resumes_cleanly() {
    use decapod::core::state_backend::{StateBackendKind, StateRepoConfig};
    use decapod::core::state_migrate::{
        MigrationOptions, MigrationWriterLock, has_migration_checkpoint, has_migration_receipt,
        is_migration_in_progress, migrate_sqlite_to_sidecar, verify_migration,
    };
    use decapod::core::state_runtime::{
        effective_state_backend_for_project, has_legacy_unmigrated_sqlite_db,
        open_sidecar_for_project,
    };

    let parent = tempfile::tempdir().unwrap();
    let repo = parent.path().join("interrupted-cutover-repo");
    let sidecar_dir = parent.path().join("interrupted-cutover-repo.decapod");
    init_git_repo(&repo);
    let agent = "agent-interrupted-cutover";

    // Seed a legacy unmigrated SQLite repo (`[repo].backend = "local"` + populated `decapod.db`).
    let _ = run_decapod_ok(&repo, agent, None, &[], &["init", "--backend", "sqlite"]);
    let pw = acquire_session(&repo, agent);
    let data_dir = repo.join(".decapod/data");
    decapod::core::todo::initialize_todo_db(&data_dir).unwrap();
    decapod::core::db::initialize_knowledge_db(&data_dir).unwrap();
    let add = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &[
            "todo",
            "add",
            "Survive cold crash mid-migration",
            "--format",
            "json",
        ],
    ));
    let task_id = add["id"].as_str().expect("task id").to_string();
    assert!(data_dir.join("decapod.db").is_file());

    // Simulate a pre-v0.204 repository whose config has `[repo].backend = "local"` with no `[state]` section.
    let cfg_path = repo.join(".decapod/config.toml");
    let mut parsed_cfg: toml::Value =
        toml::from_str(&fs::read_to_string(&cfg_path).unwrap()).unwrap();
    parsed_cfg["repo"]["backend"] = toml::Value::String("local".to_string());
    if let Some(tbl) = parsed_cfg.as_table_mut() {
        tbl.remove("state");
    }
    fs::write(&cfg_path, toml::to_string_pretty(&parsed_cfg).unwrap()).unwrap();
    commit_all(&repo, "Commit legacy local SQLite config");

    // 1. Simulate cold crash mid-migration after 2 tables (AFTER `<project>.decapod` is created!).
    let state_cfg = StateRepoConfig {
        backend: Some(StateBackendKind::Sidecar),
        ..StateRepoConfig::default()
    };
    let crash_err = migrate_sqlite_to_sidecar(
        &repo,
        &state_cfg,
        None,
        &MigrationOptions {
            fail_after_tables: Some(2),
            ..MigrationOptions::default()
        },
    )
    .expect_err("simulated mid-migration crash must fail");
    assert!(
        crash_err.to_string().contains("SIMULATED_MIGRATION_CRASH"),
        "unexpected error: {crash_err}"
    );

    // 2. Verify NO two-writer split-brain after cold crash:
    //    - migration checkpoint exists in host witness store, migration receipt does NOT exist
    //    - `<project>.decapod` exists (partially seeded), YET repo stays protected (does NOT flip to active sidecar)
    //    - Both SQLite runtime writes AND Sidecar runtime opens fail closed with `MIGRATION_IN_PROGRESS`
    assert!(has_migration_checkpoint(&repo));
    assert!(!has_migration_receipt(&repo));
    assert!(sidecar_dir.is_dir());
    assert!(is_migration_in_progress(&data_dir));
    assert!(has_legacy_unmigrated_sqlite_db(&repo));
    assert_eq!(
        effective_state_backend_for_project(&repo),
        StateBackendKind::Sqlite
    );

    let status_interrupted = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["state", "status", "--format", "json"],
    ));
    assert_eq!(
        status_interrupted["migration_in_progress"],
        JsonValue::Bool(true)
    );
    assert!(
        status_interrupted["resolved_backend"]
            .as_str()
            .unwrap_or("")
            .contains("migration interrupted"),
        "state status must surface interrupted migration clearly: {status_interrupted}"
    );

    let Err(sidecar_open_err) = open_sidecar_for_project(&repo) else {
        panic!("runtime sidecar open must fail closed while migration checkpoint exists");
    };
    assert!(
        sidecar_open_err
            .to_string()
            .contains("MIGRATION_IN_PROGRESS"),
        "expected MIGRATION_IN_PROGRESS on sidecar open, got: {sidecar_open_err}"
    );

    let blocked_write = run_decapod(
        &repo,
        agent,
        Some(&pw),
        &[],
        &[
            "todo",
            "add",
            "Concurrent writer during crash",
            "--format",
            "json",
        ],
    );
    assert!(
        !blocked_write.status.success(),
        "concurrent SQLite writer MUST fail closed while migration is interrupted"
    );
    let blocked_out = format!(
        "{}\n{}",
        String::from_utf8_lossy(&blocked_write.stdout),
        String::from_utf8_lossy(&blocked_write.stderr)
    );
    assert!(
        blocked_out.contains("MIGRATION_IN_PROGRESS"),
        "expected MIGRATION_IN_PROGRESS on blocked CLI writer, got:\n{blocked_out}"
    );

    // 3. Prove exclusive single-writer OS lock prevents a second concurrent migration process.
    {
        let _held_lock =
            MigrationWriterLock::try_acquire(&data_dir).expect("acquire exclusive cutover lock");
        let concurrent_err =
            migrate_sqlite_to_sidecar(&repo, &state_cfg, None, &MigrationOptions::default())
                .expect_err("second concurrent migration must fail while lock is held");
        assert!(
            concurrent_err.to_string().contains("MIGRATION_IN_PROGRESS"),
            "expected MIGRATION_IN_PROGRESS on lock contention, got: {concurrent_err}"
        );
    }

    // 4. Cold restart: resume migration cleanly from persisted checkpoint -> completes with 0 duplicates!
    let receipt = migrate_sqlite_to_sidecar(&repo, &state_cfg, None, &MigrationOptions::default())
        .expect("resumed migration must succeed cleanly");
    assert!(receipt.verified_parity);
    assert!(!has_migration_checkpoint(&repo));
    assert!(has_migration_receipt(&repo));
    assert!(!data_dir.join("decapod.db").exists());
    assert!(!is_migration_in_progress(&data_dir));

    let verified = verify_migration(&repo, &receipt).expect("independent verify");
    assert!(verified.verified_ok);

    // 5. Post-recovery single active writer is Memoria sidecar with zero `decapod.db`!
    let listed = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "list", "--format", "json"],
    ));
    let items = listed["items"].as_array().expect("items array");
    assert_eq!(
        items
            .iter()
            .filter(|t| t["id"].as_str() == Some(task_id.as_str()))
            .count(),
        1,
        "resumed migration must preserve exact task with zero duplicates: {listed}"
    );
    let post_add = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &[
            "todo",
            "add",
            "Post-recovery sidecar task",
            "--format",
            "json",
        ],
    ));
    assert!(post_add["id"].as_str().is_some());
    assert!(!data_dir.join("decapod.db").exists());
}

#[test]
fn interrupted_migration_can_safely_rollback_to_legacy_sqlite() {
    use decapod::core::state_backend::{StateBackendKind, StateRepoConfig};
    use decapod::core::state_migrate::{
        MigrationOptions, has_migration_checkpoint, is_migration_in_progress,
        migrate_sqlite_to_sidecar,
    };

    let parent = tempfile::tempdir().unwrap();
    let repo = parent.path().join("rollback-interrupted-repo");
    let sidecar_dir = parent.path().join("rollback-interrupted-repo.decapod");
    init_git_repo(&repo);
    let agent = "agent-rollback-interrupted";

    let _ = run_decapod_ok(&repo, agent, None, &[], &["init", "--backend", "sqlite"]);
    let pw = acquire_session(&repo, agent);
    let data_dir = repo.join(".decapod/data");
    decapod::core::todo::initialize_todo_db(&data_dir).unwrap();
    let add = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &[
            "todo",
            "add",
            "Task preserved on interrupted rollback",
            "--format",
            "json",
        ],
    ));
    let task_id = add["id"].as_str().expect("task id").to_string();
    let pre_sha = sha256_file(&data_dir.join("decapod.db"));

    // Crash mid-migration after 2 tables.
    let state_cfg = StateRepoConfig {
        backend: Some(StateBackendKind::Sidecar),
        ..StateRepoConfig::default()
    };
    let _ = migrate_sqlite_to_sidecar(
        &repo,
        &state_cfg,
        None,
        &MigrationOptions {
            fail_after_tables: Some(2),
            ..MigrationOptions::default()
        },
    )
    .expect_err("simulated crash");
    assert!(has_migration_checkpoint(&repo));
    assert!(is_migration_in_progress(&data_dir));

    // Rollback cleans up checkpoint, verifies backup SHA-256, preserves sidecar, and restores SQLite writes.
    let rb = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["state", "rollback", "--format", "json"],
    ));
    assert_eq!(rb["matches_pre_migration_backup"], JsonValue::Bool(true));
    assert!(!has_migration_checkpoint(&repo));
    assert!(!is_migration_in_progress(&data_dir));
    assert!(sidecar_dir.is_dir());
    assert_eq!(sha256_file(&data_dir.join("decapod.db")), pre_sha);

    let after_add = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &[
            "todo",
            "add",
            "Resumed SQLite write after rollback",
            "--format",
            "json",
        ],
    ));
    assert!(after_add["id"].as_str().is_some());
    let listed = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "list", "--format", "json"],
    ));
    assert!(
        listed["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"].as_str() == Some(task_id.as_str())),
        "original task must remain intact after rollback: {listed}"
    );
}

#[test]
fn backend_configuration_matrix_cli_config_and_invalid_exit_2() {
    use decapod::core::state_backend::StateBackendKind;
    use decapod::core::state_runtime::effective_state_backend_for_project;

    let parent = tempfile::tempdir().unwrap();
    let agent = "agent-config-matrix";

    // 1. Omitted backend (fresh config.toml, no legacy DB) -> Memoria sidecar, zero decapod.db.
    let omitted_repo = parent.path().join("matrix-omitted");
    init_git_repo(&omitted_repo);
    fs::create_dir_all(omitted_repo.join(".decapod")).unwrap();
    fs::write(
        omitted_repo.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n[repo]\nproduct_name = \"omitted\"\n",
    )
    .unwrap();
    assert_eq!(
        effective_state_backend_for_project(&omitted_repo),
        StateBackendKind::Sidecar
    );
    assert!(!omitted_repo.join(".decapod/data/decapod.db").exists());

    // 2. Existing unmigrated SQLite `local` -> stays safely readable in legacy SQLite compat mode.
    let unmigrated_repo = parent.path().join("matrix-legacy-sqlite");
    init_git_repo(&unmigrated_repo);
    fs::create_dir_all(unmigrated_repo.join(".decapod/data")).unwrap();
    decapod::core::todo::initialize_todo_db(&unmigrated_repo.join(".decapod/data")).unwrap();
    fs::write(
        unmigrated_repo.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n[repo]\nbackend = \"local\"\n",
    )
    .unwrap();
    assert_eq!(
        effective_state_backend_for_project(&unmigrated_repo),
        StateBackendKind::Sqlite
    );

    // 3. Invalid CLI backend spelling MUST exit with code 2 (clap usage error) and create no config.
    let invalid_repo = parent.path().join("matrix-invalid-cli");
    init_git_repo(&invalid_repo);
    let invalid_out = run_decapod(
        &invalid_repo,
        agent,
        None,
        &[],
        &["init", "--backend", "not-a-backend"],
    );
    assert_eq!(
        invalid_out.status.code(),
        Some(2),
        "unknown --backend must exit code 2, got {:?}\nstderr: {}",
        invalid_out.status.code(),
        String::from_utf8_lossy(&invalid_out.stderr)
    );
    assert!(!invalid_repo.join(".decapod/config.toml").exists());

    // 4. Invalid config TOML backend value fails closed on CLI mutation with INVALID_CONFIG_SCHEMA.
    let bad_cfg_repo = parent.path().join("matrix-invalid-toml");
    init_git_repo(&bad_cfg_repo);
    fs::create_dir_all(bad_cfg_repo.join(".decapod")).unwrap();
    fs::write(
        bad_cfg_repo.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n[repo]\nbackend = \"bogus\"\n",
    )
    .unwrap();
    let bad_cfg_out = run_decapod(
        &bad_cfg_repo,
        agent,
        None,
        &[],
        &["todo", "add", "Must reject bogus backend"],
    );
    assert!(
        !bad_cfg_out.status.success(),
        "unknown [repo].backend in TOML must fail closed"
    );
    let bad_cfg_text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&bad_cfg_out.stdout),
        String::from_utf8_lossy(&bad_cfg_out.stderr)
    );
    assert!(
        bad_cfg_text.contains("INVALID_CONFIG_SCHEMA") || bad_cfg_text.contains("unknown variant"),
        "expected INVALID_CONFIG_SCHEMA / unknown variant error, got:\n{bad_cfg_text}"
    );
}

#[test]
fn sidecar_empty_remote_fetch_never_wipes_local_frontier_or_leases() {
    use decapod::core::sidecar_state::SidecarStateRepo;
    use decapod::core::state_backend::{FrontierTask, FrontierTodoStore};
    use std::process::Command;

    let tmp = tempfile::tempdir().unwrap();
    let local_sidecar = tmp.path().join("project.decapod");
    let empty_remote = tmp.path().join("remote-empty.decapod");
    fs::create_dir_all(&empty_remote).unwrap();
    let init_status = Command::new("git")
        .args(["init", "--bare", "--quiet"])
        .current_dir(&empty_remote)
        .status()
        .unwrap();
    assert!(init_status.success());

    // 1. Seed a populated local sidecar with a frontier task and an active lease.
    let sidecar = SidecarStateRepo::init_or_open(&local_sidecar, "project", true)
        .unwrap()
        .local_only();
    let now = 1_800_000_000u64;
    let task = FrontierTask {
        id: "bugs_01emptyremoteguard".to_string(),
        title: "Must survive empty remote attach".to_string(),
        description: String::new(),
        status: "open".to_string(),
        priority: "high".to_string(),
        category: "bugs".to_string(),
        component: String::new(),
        scope: "root".to_string(),
        dir_path: ".".to_string(),
        hash: "01empt".to_string(),
        owner: String::new(),
        r#ref: String::new(),
        parent_task_id: None,
        due: None,
        one_shot: 0,
        tags: vec!["sidecar".to_string()],
        depends_on: Vec::new(),
        blocks: Vec::new(),
        assigned_to: None,
        lease_generation: 0,
        lease_expires_at: None,
        lease_authority: None,
        resource_locks: Vec::new(),
        revision: 1,
        intent_anchor: "intent:todo:bugs_01emptyremoteguard".to_string(),
        created_at: now,
        updated_at: now,
        completed_at: None,
    };
    let _ = sidecar.add_task(task).unwrap();
    let _ = sidecar
        .claim_task("bugs_01emptyremoteguard", "agent-preserve", 3600, &[], now)
        .unwrap();

    // 2. Attach an unseeded EMPTY remote (`origin`) and trigger `fetch_control_refs()` + reads.
    let mut remote_sidecar = SidecarStateRepo::open(&local_sidecar).unwrap();
    remote_sidecar
        .attach_remote_url(&empty_remote.to_string_lossy())
        .unwrap();
    remote_sidecar.fetch_control_refs().unwrap();

    let tasks_after = remote_sidecar.list_active().unwrap();
    assert_eq!(
        tasks_after.len(),
        1,
        "empty remote fetch must NEVER wipe local frontier/active"
    );
    assert_eq!(tasks_after[0].id, "bugs_01emptyremoteguard");
    let leases_after = remote_sidecar.list_active_leases().unwrap();
    assert_eq!(
        leases_after.len(),
        1,
        "empty remote fetch must NEVER wipe local active leases"
    );

    // 2b. Partial remote containing ONLY `meta/manifest` (no `frontier/active` yet) must ALSO
    //     never prune local frontier or active leases (#2772).
    let push_manifest_only = Command::new("git")
        .args([
            "push",
            &empty_remote.to_string_lossy(),
            "refs/decapod/meta/manifest:refs/decapod/meta/manifest",
        ])
        .current_dir(&local_sidecar)
        .status()
        .unwrap();
    assert!(push_manifest_only.success());
    remote_sidecar.fetch_control_refs().unwrap();
    assert_eq!(
        remote_sidecar.list_active().unwrap().len(),
        1,
        "manifest-only partial remote must NEVER wipe local frontier/active"
    );
    assert_eq!(
        remote_sidecar.list_active_leases().unwrap().len(),
        1,
        "manifest-only partial remote must NEVER prune local active leases"
    );

    // 3. Seed the remote with manifest + frontier + lease, then advance local frontier ahead of
    //    the stale remote commit: fetch_control_refs() must NEVER rewind local frontier (#2772).
    let push = Command::new("git")
        .args([
            "push",
            &empty_remote.to_string_lossy(),
            "refs/decapod/meta/manifest:refs/decapod/meta/manifest",
            "refs/decapod/frontier/active:refs/decapod/frontier/active",
            "refs/decapod/leases/bugs_01emptyremoteguard:refs/decapod/leases/bugs_01emptyremoteguard",
        ])
        .current_dir(&local_sidecar)
        .status()
        .unwrap();
    assert!(push.success());

    let mut second_task = remote_sidecar.list_active().unwrap()[0].clone();
    second_task.id = "bugs_01localaheadtask".to_string();
    second_task.title = "Strictly ahead local task must never be rewound".to_string();
    second_task.assigned_to = None;
    second_task.lease_generation = 0;
    second_task.lease_expires_at = None;
    second_task.lease_authority = None;
    second_task.intent_anchor = "intent:todo:bugs_01localaheadtask".to_string();
    let _ = sidecar.add_task(second_task).unwrap();
    remote_sidecar.fetch_control_refs().unwrap();
    assert_eq!(
        remote_sidecar.list_active().unwrap().len(),
        2,
        "stale remote holding ancestor commit must NEVER rewind strictly-ahead local frontier"
    );

    // 4. Delete the raw-pushed LocalSingleHost lease on the seeded remote: staged sync MUST
    //    preserve unpublished local claims (`LocalSingleHost`) while keeping the strictly-ahead
    //    frontier intact. Then acquire a RemoteCasAuthoritative lease and delete it on the remote:
    //    seeded remote pruning MUST remove the deleted RemoteCasAuthoritative lease locally.
    let del_local_pushed = Command::new("git")
        .args([
            "update-ref",
            "-d",
            "refs/decapod/leases/bugs_01emptyremoteguard",
        ])
        .current_dir(&empty_remote)
        .status()
        .unwrap();
    assert!(del_local_pushed.success());

    remote_sidecar.fetch_control_refs().unwrap();
    assert_eq!(
        remote_sidecar.list_active().unwrap().len(),
        2,
        "frontier must remain intact after seeded remote lease prune"
    );
    assert!(
        remote_sidecar
            .list_active_leases()
            .unwrap()
            .iter()
            .any(|l| l.task_id == "bugs_01emptyremoteguard"),
        "seeded remote fetch must NEVER erase unpublished LocalSingleHost lease"
    );

    let remote_lease = remote_sidecar
        .claim_task(
            "bugs_01localaheadtask",
            "agent-remote-seeded",
            3600,
            &[],
            now,
        )
        .unwrap();
    assert_eq!(
        remote_lease.authority,
        decapod::core::state_backend::LeaseAuthority::RemoteCasAuthoritative
    );
    let del_remote_auth = Command::new("git")
        .args([
            "update-ref",
            "-d",
            "refs/decapod/leases/bugs_01localaheadtask",
        ])
        .current_dir(&empty_remote)
        .status()
        .unwrap();
    assert!(del_remote_auth.success());

    remote_sidecar.fetch_control_refs().unwrap();
    assert_eq!(
        remote_sidecar.list_active().unwrap().len(),
        2,
        "frontier must remain intact after RemoteCasAuthoritative lease prune"
    );
    let remaining_leases = remote_sidecar.list_active_leases().unwrap();
    assert!(
        !remaining_leases
            .iter()
            .any(|l| l.task_id == "bugs_01localaheadtask"),
        "seeded remote fetch must prune deleted RemoteCasAuthoritative lease ref locally"
    );
    assert!(
        remaining_leases
            .iter()
            .any(|l| l.task_id == "bugs_01emptyremoteguard"),
        "unpublished LocalSingleHost lease must remain intact alongside RemoteCasAuthoritative prune"
    );
}

#[test]
fn sidecar_fleet_health_uses_single_frontier_snapshot_with_dependencies() {
    let parent = tempfile::tempdir().unwrap();
    let repo = parent.path().join("fleet-snapshot-repo");
    init_git_repo(&repo);
    let agent = "agent-fleet-snapshot";

    let _ = run_decapod_ok(&repo, agent, None, &[], &["init", "--backend", "local"]);
    let pw = acquire_session(&repo, agent);
    let t1 = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "add", "Base task for fleet", "--format", "json"],
    ));
    let id1 = t1["id"].as_str().unwrap().to_string();
    let t2 = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &[
            "todo",
            "add",
            "Dependent task for fleet",
            "--depends-on",
            &id1,
            "--format",
            "json",
        ],
    ));
    let id2 = t2["id"].as_str().unwrap().to_string();
    let _ = run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "claim", "--id", &id1, "--format", "json"],
    );
    let _ = run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "claim", "--id", &id2, "--format", "json"],
    );

    let fleet = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "fleet", "--format", "json"],
    ));
    let claims = fleet["fleet"]["active_claims"].as_array().unwrap();
    assert_eq!(
        claims.len(),
        2,
        "fleet must report both active claims: {fleet}"
    );
    let dep_claim = claims
        .iter()
        .find(|c| c["task_id"].as_str() == Some(id2.as_str()))
        .expect("dependent claim present");
    assert_eq!(
        dep_claim["dependency_readiness"]["state"].as_str(),
        Some("waiting"),
        "dependent task must wait for the active prerequisite: {dep_claim}"
    );
    let done = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "done", "--id", &id1, "--format", "json"],
    ));
    assert_eq!(done["verification_status"], "CLAIMED");
    let after = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "fleet", "--format", "json"],
    ));
    let dependant = after["fleet"]["active_claims"]
        .as_array()
        .unwrap()
        .iter()
        .find(|claim| claim["task_id"] == id2)
        .unwrap();
    let readiness = &dependant["dependency_readiness"];
    assert_eq!(readiness["state"], "proof_blocked");
    assert_eq!(
        readiness["blockers"][0]["reason"],
        "dependency_proof_not_passed"
    );
    assert_eq!(
        readiness["dependencies"][0]["validation_status"].as_str(),
        Some("claimed")
    );
    assert!(!repo.join(".decapod/data/decapod.db").exists());
}

#[test]
fn sidecar_competing_todo_claim_conflict_reports_assigned_to_and_lease_metadata() {
    let parent = tempfile::tempdir().unwrap();
    let repo = parent.path().join("claim-conflict-repo");
    init_git_repo(&repo);
    let holder = "host-alpha-claude";
    let competitor = "host-beta-gemini";

    let _ = run_decapod_ok(&repo, holder, None, &[], &["init", "--backend", "local"]);
    let pw_holder = acquire_session(&repo, holder);
    let pw_competitor = acquire_session(&repo, competitor);

    let added = parse_json_output(&run_decapod_ok(
        &repo,
        holder,
        Some(&pw_holder),
        &[],
        &[
            "todo",
            "add",
            "Contended sidecar task for conflict parity",
            "--format",
            "json",
        ],
    ));
    let task_id = added["id"].as_str().unwrap().to_string();

    let claimed = parse_json_output(&run_decapod_ok(
        &repo,
        holder,
        Some(&pw_holder),
        &[],
        &["todo", "claim", "--id", &task_id, "--format", "json"],
    ));
    assert_eq!(claimed["status"].as_str(), Some("ok"), "{claimed}");
    assert_eq!(
        claimed["result"]["assigned_to"].as_str(),
        Some(holder),
        "{claimed}"
    );

    // Competing agent claim must return a conflict payload preserving legacy SQLite parity:
    // `assigned_to`, `blocking`, `authority_granted`, `conflict_class`, and lease metadata.
    let compete_out = run_decapod(
        &repo,
        competitor,
        Some(&pw_competitor),
        &[],
        &["todo", "claim", "--id", &task_id, "--format", "json"],
    );
    let compete_stdout = String::from_utf8_lossy(&compete_out.stdout);
    let compete = parse_json_output(&compete_stdout);
    assert_eq!(compete["status"].as_str(), Some("conflict"), "{compete}");
    assert_eq!(compete["backend"].as_str(), Some("state"), "{compete}");
    assert_eq!(
        compete["result"]["status"].as_str(),
        Some("conflict"),
        "{compete}"
    );
    assert_eq!(
        compete["result"]["blocking"].as_bool(),
        Some(true),
        "{compete}"
    );
    assert_eq!(
        compete["result"]["authority_granted"].as_bool(),
        Some(false),
        "{compete}"
    );
    assert_eq!(
        compete["result"]["conflict_class"].as_str(),
        Some("exclusive_task"),
        "{compete}"
    );
    assert_eq!(
        compete["result"]["assigned_to"].as_str(),
        Some(holder),
        "sidecar claim conflict must populate result.assigned_to with active lease holder: {compete}"
    );
    assert_eq!(
        compete["result"]["lease_state"].as_str(),
        Some("active"),
        "{compete}"
    );
    assert!(
        compete["result"]["lease_expires_at"]
            .as_str()
            .is_some_and(|s| s.ends_with('Z')),
        "expected non-empty lease_expires_at timestamp: {compete}"
    );
    assert_eq!(
        compete["result"]["lease_generation"].as_u64(),
        Some(1),
        "{compete}"
    );
    assert!(
        compete["result"]["message"]
            .as_str()
            .is_some_and(|m| m.starts_with("TASK_LEASE_HELD:")),
        "expected TASK_LEASE_HELD message: {compete}"
    );

    // Competing release must also report conflict with current `assigned_to`.
    let release_compete_out = run_decapod(
        &repo,
        competitor,
        Some(&pw_competitor),
        &[],
        &["todo", "release", "--id", &task_id, "--format", "json"],
    );
    let release_compete = parse_json_output(&String::from_utf8_lossy(&release_compete_out.stdout));
    assert_eq!(
        release_compete["status"].as_str(),
        Some("conflict"),
        "{release_compete}"
    );
    assert_eq!(
        release_compete["result"]["assigned_to"].as_str(),
        Some(holder),
        "sidecar release conflict must populate result.assigned_to: {release_compete}"
    );

    // Holder releases; competitor can then acquire cleanly.
    let _ = run_decapod_ok(
        &repo,
        holder,
        Some(&pw_holder),
        &[],
        &["todo", "release", "--id", &task_id, "--format", "json"],
    );
    let handoff_claim = parse_json_output(&run_decapod_ok(
        &repo,
        competitor,
        Some(&pw_competitor),
        &[],
        &["todo", "claim", "--id", &task_id, "--format", "json"],
    ));
    assert_eq!(
        handoff_claim["status"].as_str(),
        Some("ok"),
        "{handoff_claim}"
    );
    assert_eq!(
        handoff_claim["result"]["assigned_to"].as_str(),
        Some(competitor),
        "{handoff_claim}"
    );
    assert!(!repo.join(".decapod/data/decapod.db").exists());
}

#[test]
fn sidecar_post_transition_activate_clears_version_pending_without_sqlite_and_preserves_warnings() {
    let parent = tempfile::tempdir().unwrap();
    let repo = parent.path().join("sidecar-version-transition-repo");
    init_git_repo(&repo);
    let agent = "agent-sidecar-vtp-qual";

    // (a) Initialize sidecar repo with an active claimed todo, bound workspace, zero `decapod.db`,
    //     and a prior-version `.decapod/managed/version_counter.json` ("0.205.0").
    let _ = run_decapod_ok(&repo, agent, None, &[], &["init", "--backend", "local"]);
    append_workspace_capacity_for_test(&repo);
    commit_all(&repo, "Commit sidecar project init");
    let pw = acquire_session(&repo, agent);

    let added = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &[
            "todo",
            "add",
            "Sidecar post-transition qualification task",
            "--format",
            "json",
        ],
    ));
    let task_id = added["id"].as_str().expect("task id").to_string();
    let claimed = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "claim", "--id", &task_id, "--format", "json"],
    ));
    assert_eq!(claimed["status"].as_str(), Some("ok"), "{claimed}");

    let branch = format!("agent/{agent}/{task_id}-vtp");
    let ws = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["workspace", "ensure", "--branch", &branch],
    ));
    let wt_path = PathBuf::from(ws["worktree_path"].as_str().expect("worktree_path"));
    assert!(wt_path.is_dir(), "bound worktree must exist");
    assert!(!repo.join(".decapod/data/decapod.db").exists());
    assert!(!wt_path.join(".decapod/data/decapod.db").exists());

    // Seed prior-version `version_counter.json` ("0.205.0") in the resolved main `.decapod/managed/`.
    let counter_path = repo.join(".decapod/managed/version_counter.json");
    fs::create_dir_all(counter_path.parent().unwrap()).unwrap();
    let seeded_counter = serde_json::json!({
        "schema_version": "1.0.0",
        "version_count": 1,
        "initialized_with_version": "0.205.0",
        "last_seen_version": "0.205.0",
        "updated_at": "1798400000Z"
    });
    fs::write(
        &counter_path,
        serde_json::to_string_pretty(&seeded_counter).unwrap(),
    )
    .unwrap();
    let counter_before = fs::read(&counter_path).unwrap();

    // (b) Read-only `decapod system migrations --format json` (from the bound worktree) reports
    //     `VERSION_TRANSITION_PENDING`, `action_required: true`, creates zero `decapod.db`, and
    //     leaves `version_counter.json` byte-identical.
    let inspect_before = parse_json_output(&run_decapod_ok(
        &wt_path,
        agent,
        None,
        &[],
        &["system", "migrations", "--format", "json"],
    ));
    assert_eq!(
        inspect_before["action_required"].as_bool(),
        Some(true),
        "{inspect_before}"
    );
    assert_eq!(
        inspect_before["database_present"].as_bool(),
        Some(false),
        "{inspect_before}"
    );
    let reasons_before = inspect_before["reason_codes"]
        .as_array()
        .expect("reason_codes array");
    assert!(
        reasons_before
            .iter()
            .any(|c| c.as_str() == Some("VERSION_TRANSITION_PENDING")),
        "expected VERSION_TRANSITION_PENDING before activate: {inspect_before}"
    );
    assert_eq!(
        inspect_before["version_counter"]["last_seen_version"].as_str(),
        Some("0.205.0")
    );
    assert_eq!(fs::read(&counter_path).unwrap(), counter_before);
    assert!(!repo.join(".decapod/data/decapod.db").exists());
    assert!(!wt_path.join(".decapod/data/decapod.db").exists());

    // (c) Run `decapod activate` -> returns `decapod.activate: ok`, creates zero `decapod.db`,
    //     and advances `version_counter.json` to current `CARGO_PKG_VERSION`.
    let activate_stdout = run_decapod_ok(&wt_path, agent, Some(&pw), &[], &["activate"]);
    assert!(
        activate_stdout.contains("decapod.activate: ok"),
        "expected decapod.activate: ok, got: {activate_stdout}"
    );
    assert!(!repo.join(".decapod/data/decapod.db").exists());
    assert!(!wt_path.join(".decapod/data/decapod.db").exists());

    let updated_counter: JsonValue =
        serde_json::from_slice(&fs::read(&counter_path).unwrap()).unwrap();
    assert_eq!(
        updated_counter["last_seen_version"].as_str(),
        Some(env!("CARGO_PKG_VERSION"))
    );
    assert_eq!(updated_counter["version_count"].as_u64(), Some(2));

    // (d) Repeat read-only `decapod system migrations --format json` TWICE consecutively:
    //     BOTH inspections must report `action_required: false`, NOT emit `VERSION_TRANSITION_PENDING`,
    //     NOT prescribe `decapod activate`, NOT create `decapod.db`, and keep `version_count` stable.
    for pass in 1..=2 {
        let inspect_after = parse_json_output(&run_decapod_ok(
            &wt_path,
            agent,
            None,
            &[],
            &["system", "migrations", "--format", "json"],
        ));
        assert_eq!(
            inspect_after["action_required"].as_bool(),
            Some(false),
            "repeat inspection #{pass} must not require action: {inspect_after}"
        );
        assert_eq!(
            inspect_after["status"].as_str(),
            Some("ok"),
            "repeat inspection #{pass} status: {inspect_after}"
        );
        let reasons_after = inspect_after["reason_codes"]
            .as_array()
            .expect("reason_codes array");
        assert!(
            reasons_after
                .iter()
                .all(|c| c.as_str() != Some("VERSION_TRANSITION_PENDING")),
            "repeat inspection #{pass} must not emit VERSION_TRANSITION_PENDING: {inspect_after}"
        );
        assert!(
            reasons_after.is_empty(),
            "repeat inspection #{pass} expected empty reason_codes: {inspect_after}"
        );
        let instructions = inspect_after["instructions"]
            .as_array()
            .expect("instructions array");
        assert!(
            instructions
                .iter()
                .all(|i| !i.as_str().unwrap_or("").contains("decapod activate")),
            "repeat inspection #{pass} must not prescribe decapod activate: {inspect_after}"
        );
        assert_eq!(
            inspect_after["version_counter"]["last_seen_version"].as_str(),
            Some(env!("CARGO_PKG_VERSION"))
        );
        assert_eq!(
            inspect_after["version_counter"]["version_count"].as_u64(),
            Some(2),
            "repeat inspection #{pass} must keep version_count stable"
        );
        assert_eq!(inspect_after["database_present"].as_bool(), Some(false));
        assert!(!repo.join(".decapod/data/decapod.db").exists());
        assert!(!wt_path.join(".decapod/data/decapod.db").exists());
    }

    // Active claim and workspace binding must remain intact and usable after activation & repeats.
    let task_after = parse_json_output(&run_decapod_ok(
        &wt_path,
        agent,
        Some(&pw),
        &[],
        &["todo", "get", "--id", &task_id, "--format", "json"],
    ));
    assert_eq!(
        task_after["item"]["assigned_to"].as_str(),
        Some(agent),
        "active claim must remain intact after activate: {task_after}"
    );
    let ws_status_after = parse_json_output(&run_decapod_ok(
        &wt_path,
        agent,
        Some(&pw),
        &[],
        &["workspace", "status"],
    ));
    assert_eq!(
        ws_status_after["workspace"]["can_work"].as_bool(),
        Some(true),
        "workspace binding must remain usable after activate: {ws_status_after}"
    );
    assert!(!repo.join(".decapod/data/decapod.db").exists());
    assert!(!wt_path.join(".decapod/data/decapod.db").exists());

    // (e) Genuine pending legacy database warnings must be preserved even after sidecar activation.
    let legacy_data_dir = repo.join(".decapod/data");
    fs::create_dir_all(&legacy_data_dir).unwrap();
    let legacy_todo_db = legacy_data_dir.join("todo.db");
    fs::write(&legacy_todo_db, b"legacy-sqlite-todo-db").unwrap();
    let inspect_legacy = parse_json_output(&run_decapod_ok(
        &wt_path,
        agent,
        None,
        &[],
        &["system", "migrations", "--format", "json"],
    ));
    assert_eq!(
        inspect_legacy["action_required"].as_bool(),
        Some(true),
        "legacy DB presence must keep action_required=true: {inspect_legacy}"
    );
    assert!(
        inspect_legacy["reason_codes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c.as_str() == Some("LEGACY_DATABASES_PRESENT")),
        "expected LEGACY_DATABASES_PRESENT warning: {inspect_legacy}"
    );
    assert!(
        inspect_legacy["pending_legacy_databases"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d.as_str() == Some("todo.db")),
        "expected todo.db in pending_legacy_databases: {inspect_legacy}"
    );
    // Clean up legacy fixture before corrupt-state check.
    fs::remove_dir_all(&legacy_data_dir).unwrap();

    // (f) Unreadable/corrupt migration state warnings must be preserved, and sidecar
    //     `decapod activate` must fail closed without clobbering corrupt bytes or creating SQLite.
    let corrupt_bytes = b"{not valid json";
    fs::write(&counter_path, corrupt_bytes).unwrap();
    let inspect_corrupt = parse_json_output(&run_decapod_ok(
        &wt_path,
        agent,
        None,
        &[],
        &["system", "migrations", "--format", "json"],
    ));
    assert_eq!(
        inspect_corrupt["action_required"].as_bool(),
        Some(true),
        "{inspect_corrupt}"
    );
    assert!(
        inspect_corrupt["reason_codes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c.as_str() == Some("VERSION_COUNTER_INVALID")),
        "expected VERSION_COUNTER_INVALID: {inspect_corrupt}"
    );

    let failed_activate = run_decapod(&wt_path, agent, Some(&pw), &[], &["activate"]);
    assert!(
        !failed_activate.status.success(),
        "decapod activate must fail closed on corrupt version_counter.json"
    );
    let failed_stderr = String::from_utf8_lossy(&failed_activate.stderr);
    assert!(
        failed_stderr.contains("VERSION_COUNTER_INVALID"),
        "expected VERSION_COUNTER_INVALID on activate stderr, got: {failed_stderr}"
    );
    assert_eq!(
        fs::read(&counter_path).unwrap(),
        corrupt_bytes,
        "corrupt version_counter.json must never be silently overwritten"
    );
    assert!(!repo.join(".decapod/data/decapod.db").exists());
    assert!(!wt_path.join(".decapod/data/decapod.db").exists());

    // Subsequent inspection still reports the exact corrupt warning.
    let inspect_corrupt_again = parse_json_output(&run_decapod_ok(
        &wt_path,
        agent,
        None,
        &[],
        &["system", "migrations", "--format", "json"],
    ));
    assert_eq!(
        inspect_corrupt_again["action_required"].as_bool(),
        Some(true)
    );
    assert!(
        inspect_corrupt_again["reason_codes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c.as_str() == Some("VERSION_COUNTER_INVALID"))
    );
}

#[test]
fn sidecar_heartbeat_preserves_review_until_custody_rotates() {
    let parent = tempfile::tempdir().unwrap();
    let repo = parent.path().join("heartbeat");
    init_git_repo(&repo);
    let agent = "review-owner";
    run_decapod_ok(&repo, agent, None, &[], &["init", "--backend", "local"]);
    append_workspace_capacity_for_test(&repo);
    commit_all(&repo, "Initialize sidecar");
    let pw = acquire_session(&repo, agent);
    let run = |dir: &Path, args: &[&str]| run_decapod_ok(dir, agent, Some(&pw), &[], args);
    let task = parse_json_output(&run(
        &repo,
        &[
            "todo",
            "add",
            "Check heartbeat continuity",
            "--format",
            "json",
        ],
    ));
    let id = task["id"].as_str().unwrap();
    let claim = parse_json_output(&run(
        &repo,
        &["todo", "claim", "--id", id, "--format", "json"],
    ));
    let branch = format!("agent/{agent}/{id}-review");
    let workspace = parse_json_output(&run(&repo, &["workspace", "ensure", "--branch", &branch]));
    let dir = Path::new(workspace["worktree_path"].as_str().unwrap());
    let review = serde_json::json!({
        "task_id": id, "submission_id": "heartbeat", "op": "change",
        "touched_paths": ["README.md"], "rationale": "Verify the active review across an extension."
    });
    let receipt = parse_json_output(&run(
        dir,
        &[
            "govern",
            "plan",
            "reflect",
            "--request",
            &review.to_string(),
            "--format",
            "json",
        ],
    ));
    assert_eq!(receipt["disposition"], "proceed");
    run(dir, &["govern", "plan", "approve"]);
    let gate = ["govern", "plan", "check-execute"];
    run(dir, &gate);
    let status = || {
        parse_json_output(&run(
            dir,
            &[
                "govern",
                "plan",
                "reflect",
                "--status",
                "--task-id",
                id,
                "--format",
                "json",
            ],
        ))
    };
    let before = status();
    assert_eq!(before["state"], "resolved");
    let mut expiry = claim["result"]["lease_expires_at"]
        .as_str()
        .unwrap()
        .to_owned();
    for ttl in ["3600", "7200", "60"] {
        let hb = parse_json_output(&run(
            dir,
            &[
                "todo",
                "renew",
                "--heartbeat",
                "--id",
                id,
                "--lease-seconds",
                ttl,
                "--format",
                "json",
            ],
        ));
        assert_eq!(hb["result"]["lease_generation"], 1);
        let live = hb["result"]["lease_expires_at"].as_str().unwrap();
        if ttl == "60" {
            assert_eq!(live, expiry);
        } else {
            assert!(live > expiry.as_str());
        }
        expiry = live.to_owned();
        let current = parse_json_output(&run(
            dir,
            &["todo", "claim-status", "--id", id, "--format", "json"],
        ));
        assert_eq!(current["claim_status"]["lease_expires_at"], expiry);
        let after = status();
        assert_eq!(after["state"], "resolved");
        assert_eq!(after["resume_handle"], before["resume_handle"]);
        run(dir, &gate);
    }
    // The trait writer and the CLI share the same persisted lease.
    use decapod::core::sidecar_state::SidecarStateRepo;
    use decapod::core::state_backend::FrontierTodoStore;
    let store = SidecarStateRepo::open(&parent.path().join("heartbeat.decapod")).unwrap();
    let deadline = store
        .get_task(id)
        .unwrap()
        .unwrap()
        .lease_expires_at
        .unwrap();
    let just_before = deadline - 2;
    for (holder, generation, now, expected) in [
        ("another-owner", 1, just_before, "LEASE_FENCING_MISMATCH"),
        (agent, 2, just_before, "LEASE_FENCING_MISMATCH"),
        (agent, 1, deadline, "LEASE_EXPIRED"),
    ] {
        let error = store
            .heartbeat_lease(id, holder, generation, 300, now)
            .unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
    }
    let short = store.heartbeat_lease(id, agent, 1, 1, just_before).unwrap();
    assert_eq!(short.lease_expires_at, deadline);
    let extended = store
        .heartbeat_lease(id, agent, 1, 300, just_before)
        .unwrap();
    assert_eq!(extended.lease_expires_at, just_before + 300);
    assert_eq!(status()["resume_handle"], before["resume_handle"]);
    run(dir, &gate);
    let renewed = parse_json_output(&run(
        dir,
        &["todo", "renew", "--id", id, "--format", "json"],
    ));
    assert_eq!(renewed["result"]["lease_generation"], 2);
    assert_eq!(status()["state"], "stale");
    assert!(
        !run_decapod(dir, agent, Some(&pw), &[], &gate)
            .status
            .success()
    );
}
