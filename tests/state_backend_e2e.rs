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

    // 7. Complete task & verify completion archive
    let done = parse_json_output(&run_decapod_ok(
        &repo,
        agent,
        Some(&pw),
        &[],
        &["todo", "done", "--id", &task_id, "--format", "json"],
    ));
    assert_eq!(done["status"], "ok");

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

    // 1. Initialize legacy `local` SQLite repo and populate tasks + knowledge
    let _ = run_decapod_ok(&repo, agent, None, &[], &["init", "--backend", "local"]);
    append_workspace_capacity_for_test(&repo);
    commit_all(&repo, "Commit legacy local decapod init");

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
    assert!(db_path.is_file(), "legacy local repo must have decapod.db");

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

    // Record exact SHA-256 of frozen legacy decapod.db immediately after cutover.
    let sha_before = sha256_file(&db_path);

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

    // 4. Assert legacy `decapod.db` remained 100% byte-identical!
    let sha_after = sha256_file(&db_path);
    assert_eq!(
        sha_before, sha_after,
        "legacy decapod.db MUST remain byte-identical after state cutover!"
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
    let remote_toml_snippet = format!(
        "\n[state]\nbackend = \"sidecar\"\nremote_url = \"{}\"\n",
        remote_str.display()
    );

    for (repo, agent) in [(&repo_a, agent_a), (&repo_b, agent_b)] {
        let _ = run_decapod_ok(repo, agent, None, &[], &["init", "--backend", "state"]);
        let cfg_path = repo.join(".decapod/config.toml");
        let mut text = fs::read_to_string(&cfg_path).unwrap();
        text.push_str(&remote_toml_snippet);
        fs::write(&cfg_path, text).unwrap();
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
    let cfg_path = repo.join(".decapod/config.toml");
    let mut cfg_text = fs::read_to_string(&cfg_path).unwrap();
    cfg_text.push_str(&format!(
        "\n[state]\nbackend = \"sidecar\"\nremote_url = \"{}\"\n",
        remote_canon.display()
    ));
    fs::write(&cfg_path, cfg_text).unwrap();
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
                && r["authority"] == "advisory"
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
