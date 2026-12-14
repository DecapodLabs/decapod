use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;
use tempfile::TempDir;

fn resolve_decapod_bin() -> std::path::PathBuf {
    let cargo_bin = env!("CARGO_BIN_EXE_decapod");
    if let Ok(p) = std::path::Path::new(cargo_bin).canonicalize() {
        return p;
    }
    if let Ok(runfiles_dir) = std::env::var("RUNFILES_DIR") {
        let p = std::path::Path::new(&runfiles_dir)
            .join("_main")
            .join("decapod");
        if p.exists() {
            return p;
        }
    }
    if let Some(parent) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|p| p.to_path_buf()))
    {
        let p = parent.join("decapod");
        if p.exists() {
            return p;
        }
    }
    std::path::PathBuf::from(cargo_bin)
}

fn run_decapod(dir: &Path, args: &[&str]) -> std::process::Output {
    let exe = resolve_decapod_bin();
    Command::new(exe)
        .current_dir(dir)
        .args(args)
        .output()
        .expect("run decapod")
}

fn setup_repo() -> (TempDir, PathBuf) {
    let tmp = TempDir::new().expect("tmpdir");
    let dir = tmp.path().to_path_buf();

    let git_init = Command::new("git")
        .current_dir(&dir)
        .args(["init", "-b", "master"])
        .output()
        .expect("git init");
    assert!(git_init.status.success(), "git init failed");

    let init = run_decapod(&dir, &["init", "--force"]);
    assert!(
        init.status.success(),
        "decapod init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    (tmp, dir)
}

fn running_decapod_pids(exe_path: &str) -> Vec<u32> {
    let out = Command::new("ps")
        .args(["-eo", "pid=,args="])
        .output()
        .expect("ps output");
    assert!(out.status.success(), "ps command failed");
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            let mut parts = trimmed.split_whitespace();
            let pid = parts.next()?.parse::<u32>().ok()?;
            let args = parts.collect::<Vec<_>>().join(" ");
            if args.contains(exe_path) {
                Some(pid)
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn decapod_has_no_lingering_background_process() {
    let (_tmp, dir) = setup_repo();
    let exe_path = env!("CARGO_BIN_EXE_decapod");

    let before = running_decapod_pids(exe_path);

    for args in [
        vec!["system", "version"],
        vec!["capabilities", "--format", "json"],
        vec!["docs", "show", "docs/agent/api-index.md"],
    ] {
        let out = run_decapod(&dir, &args);
        assert!(
            out.status.success(),
            "decapod command {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    thread::sleep(Duration::from_millis(500));
    let after = running_decapod_pids(exe_path);

    if before != after {
        println!("before: {:?}", before);
        println!("after: {:?}", after);
        for pid in &after {
            if !before.contains(pid) {
                let out = Command::new("ps")
                    .args(["-p", &pid.to_string(), "-o", "args="])
                    .output();
                if let Ok(o) = out {
                    println!(
                        "lingering pid {} args: {}",
                        pid,
                        String::from_utf8_lossy(&o.stdout).trim()
                    );
                }
            }
        }
    }

    assert_eq!(
        before, after,
        "daemonless contract violated: unexpected lingering decapod process(es)"
    );
}

fn run_isolated_decapod(
    dir: &Path,
    isolated_home: &Path,
    agent_id: &str,
    session_pw: Option<&str>,
    args: &[&str],
) -> std::process::Output {
    let exe = resolve_decapod_bin();
    let mut cmd = Command::new(exe);
    cmd.current_dir(dir);
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy();
        if [
            "DECAPOD_",
            "OPENAI_",
            "ANTHROPIC_",
            "GEMINI_",
            "GOOGLE_",
            "GH_",
            "GITHUB_",
            "BUILDKITE",
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
        ]
        .iter()
        .any(|prefix| name.starts_with(prefix))
        {
            cmd.env_remove(key);
        }
    }
    cmd.env("HOME", isolated_home)
        .env("XDG_CONFIG_HOME", isolated_home.join("config"))
        .env("XDG_CACHE_HOME", isolated_home.join("cache"))
        .env("XDG_DATA_HOME", isolated_home.join("data"))
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("DECAPOD_AGENT_ID", agent_id)
        .env("DECAPOD_CLAIM_AUTORUN", "0");
    if let Some(pw) = session_pw {
        cmd.env("DECAPOD_SESSION_PASSWORD", pw);
    }
    cmd.args(args).output().expect("run isolated decapod")
}

fn parse_session_password(stdout: &str) -> String {
    stdout
        .lines()
        .find_map(|line| line.strip_prefix("Password: "))
        .map(str::trim)
        .filter(|pw| !pw.is_empty())
        .expect("session acquire must emit Password: <token>")
        .to_string()
}

fn parse_first_json_object(stdout: &str) -> serde_json::Value {
    let start = stdout
        .find('{')
        .expect("expected JSON object in decapod stdout");
    serde_json::from_str(&stdout[start..]).expect("valid JSON output")
}

fn init_isolated_git_repo() -> (TempDir, PathBuf, PathBuf) {
    let tmp = TempDir::new().expect("tmpdir");
    let dir = tmp.path().join("repo");
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&dir).expect("mkdir repo");
    std::fs::create_dir_all(&home).expect("mkdir home");

    let run_git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&dir)
            .env("HOME", &home)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(args)
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };

    run_git(&["init", "-b", "master"]);
    run_git(&["config", "user.name", "Decapod Test"]);
    run_git(&["config", "user.email", "test@decapod.local"]);

    let init = run_isolated_decapod(
        &dir,
        &home,
        "provider-free-init",
        None,
        &["init", "--force"],
    );
    assert!(
        init.status.success(),
        "decapod init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    run_git(&["add", "."]);
    run_git(&["commit", "-m", "chore: initial decapod scaffold"]);

    (tmp, dir, home)
}

/// Proves #2130: ordinary Decapod orientation, custody, task lifecycle, and RPC
/// dispatch work completely offline without any model-provider API keys, hosted
/// governance tokens, or lingering resident Decapod daemon process.
#[test]
fn provider_independent_daemonless_full_lifecycle_without_keys_or_cloud_2130() {
    let (_tmp, dir, home) = init_isolated_git_repo();
    let exe_path = env!("CARGO_BIN_EXE_decapod");
    let before = running_decapod_pids(exe_path);

    let agent = "provider-free-client";
    let ingest = run_isolated_decapod(&dir, &home, agent, None, &["docs", "ingest"]);
    assert!(
        ingest.status.success(),
        "docs ingest failed without provider keys: {}",
        String::from_utf8_lossy(&ingest.stderr)
    );

    let acq = run_isolated_decapod(&dir, &home, agent, None, &["session", "acquire"]);
    assert!(
        acq.status.success(),
        "session acquire failed offline: {}",
        String::from_utf8_lossy(&acq.stderr)
    );
    let pw = parse_session_password(&String::from_utf8_lossy(&acq.stdout));

    let init_rpc = run_isolated_decapod(
        &dir,
        &home,
        agent,
        Some(&pw),
        &["rpc", "--op", "agent.init", "--params", "{}"],
    );
    assert!(
        init_rpc.status.success(),
        "rpc agent.init failed offline: {}",
        String::from_utf8_lossy(&init_rpc.stderr)
    );

    let add_out = run_isolated_decapod(
        &dir,
        &home,
        agent,
        Some(&pw),
        &[
            "todo",
            "add",
            "Verify offline daemonless task custody (#2130)",
        ],
    );
    assert!(
        add_out.status.success(),
        "todo add failed offline: {}",
        String::from_utf8_lossy(&add_out.stderr)
    );
    let added = parse_first_json_object(&String::from_utf8_lossy(&add_out.stdout));
    let task_id = added["id"]
        .as_str()
        .expect("todo add must return task id")
        .to_string();

    let claim_out = run_isolated_decapod(
        &dir,
        &home,
        agent,
        Some(&pw),
        &["todo", "claim", "--id", &task_id],
    );
    assert!(
        claim_out.status.success(),
        "todo claim failed offline: {}",
        String::from_utf8_lossy(&claim_out.stderr)
    );

    // Durable state belongs strictly to the governed project repo, with zero lingering daemon.
    assert!(dir.join(".decapod/data/decapod.db").exists());
    thread::sleep(Duration::from_millis(300));
    let after = running_decapod_pids(exe_path);
    assert_eq!(
        before, after,
        "provider-independent lifecycle must leave zero resident decapod processes"
    );
}

/// Proves #2121: unregistered independent agent clients share canonical CLI/RPC
/// state, spoofed caller labels never grant elevated policy authority, and cold
/// handoff to a second independent client preserves canonical task state without
/// requiring any prior chat transcript.
#[test]
fn independent_unregistered_client_cli_rpc_parity_and_cold_handoff_2121() {
    let (_tmp, dir, home) = init_isolated_git_repo();

    // 1. Unregistered client A initializes session and claims a task.
    let client_a = "unregistered-independent-alpha";
    let acq_a = run_isolated_decapod(&dir, &home, client_a, None, &["session", "acquire"]);
    assert!(acq_a.status.success());
    let pw_a = parse_session_password(&String::from_utf8_lossy(&acq_a.stdout));

    let add_out = run_isolated_decapod(
        &dir,
        &home,
        client_a,
        Some(&pw_a),
        &["todo", "add", "Cross-client cold handoff task (#2121)"],
    );
    assert!(add_out.status.success());
    let task_id = parse_first_json_object(&String::from_utf8_lossy(&add_out.stdout))["id"]
        .as_str()
        .expect("task id")
        .to_string();

    let claim_a = run_isolated_decapod(
        &dir,
        &home,
        client_a,
        Some(&pw_a),
        &["todo", "claim", "--id", &task_id],
    );
    assert!(claim_a.status.success());

    // 2. CLI `workspace status` and RPC `workspace.status` must agree on canonical branch & protection.
    let cli_ws = run_isolated_decapod(&dir, &home, client_a, Some(&pw_a), &["workspace", "status"]);
    assert!(cli_ws.status.success());
    let cli_json = parse_first_json_object(&String::from_utf8_lossy(&cli_ws.stdout));

    let rpc_ws = run_isolated_decapod(
        &dir,
        &home,
        client_a,
        Some(&pw_a),
        &["rpc", "--op", "workspace.status", "--params", "{}"],
    );
    assert!(rpc_ws.status.success());
    let rpc_json = parse_first_json_object(&String::from_utf8_lossy(&rpc_ws.stdout));
    let rpc_ws_result = if rpc_json.get("result").is_some() {
        &rpc_json["result"]
    } else {
        &rpc_json
    };
    assert_eq!(cli_json["branch"], rpc_ws_result["branch"]);
    assert_eq!(cli_json["is_protected"], rpc_ws_result["is_protected"]);

    // 3. Spoofed caller label MUST NOT grant core-trust policy approval authority!
    let spoof = "admin-super-spoof";
    let acq_spoof = run_isolated_decapod(&dir, &home, spoof, None, &["session", "acquire"]);
    assert!(acq_spoof.status.success());
    let pw_spoof = parse_session_password(&String::from_utf8_lossy(&acq_spoof.stdout));
    let denied_approve = run_isolated_decapod(
        &dir,
        &home,
        spoof,
        Some(&pw_spoof),
        &[
            "govern",
            "policy",
            "approve",
            "--id",
            "policy.test.spoof",
            "--actor",
            "spoofed-human",
        ],
    );
    assert!(
        !denied_approve.status.success(),
        "basic-trust spoofed caller label must be denied policy.approve"
    );

    // 4. Cold handoff: Client A releases custody; completely fresh Client B resumes the same task!
    let release_a = run_isolated_decapod(
        &dir,
        &home,
        client_a,
        Some(&pw_a),
        &["todo", "release", "--id", &task_id],
    );
    assert!(
        release_a.status.success(),
        "client A release failed: {}",
        String::from_utf8_lossy(&release_a.stderr)
    );

    let client_b = "unregistered-independent-beta";
    let acq_b = run_isolated_decapod(&dir, &home, client_b, None, &["session", "acquire"]);
    assert!(acq_b.status.success());
    let pw_b = parse_session_password(&String::from_utf8_lossy(&acq_b.stdout));

    let claim_b = run_isolated_decapod(
        &dir,
        &home,
        client_b,
        Some(&pw_b),
        &["todo", "claim", "--id", &task_id],
    );
    assert!(
        claim_b.status.success(),
        "cold client B failed to claim handed-off task: {}",
        String::from_utf8_lossy(&claim_b.stderr)
    );

    let list_b = run_isolated_decapod(
        &dir,
        &home,
        client_b,
        Some(&pw_b),
        &[
            "todo",
            "list",
            "--format",
            "json",
            "--status",
            "in_progress",
        ],
    );
    assert!(list_b.status.success());
    let list_stdout = String::from_utf8_lossy(&list_b.stdout);
    assert!(
        list_stdout.contains(&task_id),
        "cold client B must observe resumed canonical task id {task_id}; got: {list_stdout}"
    );
}
