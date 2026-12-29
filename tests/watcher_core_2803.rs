//! Integration tests for mandatory offline one-shot `decapod govern watcher run`
//! in the slim kernel (#2803).
//!
//! Proves:
//! 1. Plugin-free clean repo, git worktree, and detached HEAD all execute
//!    `decapod govern watcher run` and produce `"watcher_stale": false` in
//!    `decapod govern health summary`.
//! 2. Optional extended watcher subcommands (e.g. `decapod govern watcher daemon`)
//!    route to `OPTIONAL_PLUGIN_NOT_INSTALLED` (`decapod.plugin.watcher`) without
//!    disabling core watcher observation or health summary.
//! 3. Real probe failures (e.g. non-git directory or corrupt `WATCHLIST.json`)
//!    return a non-zero error (`WATCHER_PROBE_FAILED`) and never emit a fake
//!    fresh watcher event (`"watcher_stale": true`).

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

fn decapod_bin() -> PathBuf {
    let cargo_bin = env!("CARGO_BIN_EXE_decapod");
    Path::new(cargo_bin)
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(cargo_bin))
}

fn run_git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {:?} failed in {}: {}",
        args,
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn run_decapod(dir: &Path, args: &[&str], extra_env: &[(&str, &str)]) -> std::process::Output {
    let mut cmd = Command::new(decapod_bin());
    cmd.current_dir(dir)
        .args(args)
        .env("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1")
        .env("DECAPOD_AGENT_ID", "watcher-test-agent");
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    cmd.output().expect("run decapod")
}

fn init_clean_git_repo_with_decapod() -> (TempDir, PathBuf, String) {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(&repo).expect("create repo dir");

    run_git(&repo, &["init", "-b", "master"]);
    run_git(&repo, &["config", "user.email", "test@example.com"]);
    run_git(&repo, &["config", "user.name", "Test User"]);
    std::fs::write(repo.join("README.md"), "hello\n").expect("write readme");
    run_git(&repo, &["add", "README.md"]);
    run_git(&repo, &["commit", "-m", "initial"]);

    let init = run_decapod(&repo, &["init", "--force"], &[]);
    assert!(
        init.status.success(),
        "decapod init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    let acq = run_decapod(&repo, &["session", "acquire"], &[]);
    assert!(
        acq.status.success(),
        "session acquire failed: {}",
        String::from_utf8_lossy(&acq.stderr)
    );
    let password = String::from_utf8_lossy(&acq.stdout)
        .lines()
        .find_map(|line| {
            line.strip_prefix("Password: ")
                .map(|s| s.trim().to_string())
        })
        .expect("session password");

    run_git(&repo, &["add", "-A"]);
    run_git(&repo, &["commit", "-m", "init decapod"]);

    (tmp, repo, password)
}

#[test]
fn mandatory_oneshot_watcher_succeeds_across_clean_repo_worktree_and_detached_head() {
    let (tmp, repo, password) = init_clean_git_repo_with_decapod();
    let env = [("DECAPOD_SESSION_PASSWORD", password.as_str())];

    // 1. Clean repo on a plugin-free installation
    let run_clean = run_decapod(&repo, &["govern", "watcher", "run"], &env);
    assert!(
        run_clean.status.success(),
        "clean repo watcher run failed: {}",
        String::from_utf8_lossy(&run_clean.stderr)
    );
    let report: Value = serde_json::from_slice(&run_clean.stdout).expect("watcher report json");
    assert_eq!(report["repo_dirty"], Value::Bool(false));

    let health = run_decapod(&repo, &["govern", "health", "summary"], &env);
    assert!(
        health.status.success(),
        "health summary failed: {}",
        String::from_utf8_lossy(&health.stderr)
    );
    let summary: Value = serde_json::from_slice(&health.stdout).expect("health summary json");
    assert_eq!(summary["watcher_stale"], Value::Bool(false));
    assert!(summary["watcher_last_run"].is_string());

    // 2. Optional extended watcher subcommand remains extracted without disabling core watcher
    let ext = run_decapod(&repo, &["govern", "watcher", "daemon"], &env);
    assert!(
        !ext.status.success(),
        "extended watcher subcommand should fail when optional plugin is absent"
    );
    let ext_err = String::from_utf8_lossy(&ext.stderr);
    assert!(
        ext_err.contains("OPTIONAL_PLUGIN_NOT_INSTALLED")
            && ext_err.contains("decapod.plugin.watcher"),
        "expected OPTIONAL_PLUGIN_NOT_INSTALLED for decapod.plugin.watcher, got: {ext_err}"
    );

    // 3. Git worktree
    let wt = tmp.path().join("wt-branch");
    run_git(
        &repo,
        &[
            "worktree",
            "add",
            "-b",
            "work/wt-check",
            wt.to_str().unwrap(),
        ],
    );
    let run_wt = run_decapod(&wt, &["govern", "watcher", "run"], &env);
    assert!(
        run_wt.status.success(),
        "worktree watcher run failed: {}",
        String::from_utf8_lossy(&run_wt.stderr)
    );
    let wt_report: Value = serde_json::from_slice(&run_wt.stdout).expect("worktree report json");
    assert_eq!(wt_report["repo_dirty"], Value::Bool(false));

    // 4. Detached HEAD
    let detached = tmp.path().join("wt-detached");
    run_git(
        &repo,
        &["worktree", "add", "--detach", detached.to_str().unwrap()],
    );
    let run_detached = run_decapod(&detached, &["govern", "watcher", "run"], &env);
    assert!(
        run_detached.status.success(),
        "detached HEAD watcher run failed: {}",
        String::from_utf8_lossy(&run_detached.stderr)
    );
    let detached_report: Value =
        serde_json::from_slice(&run_detached.stdout).expect("detached report json");
    assert_eq!(detached_report["repo_dirty"], Value::Bool(false));
    assert_eq!(
        detached_report["protected_branch_violations"]
            .as_array()
            .map(Vec::len),
        Some(0),
        "detached HEAD must not trigger protected branch violations"
    );
}

#[test]
fn watcher_real_probe_failure_fails_closed_without_emitting_fresh_event() {
    let tmp = TempDir::new().expect("tempdir");
    let non_git = tmp.path().join("non-git-repo");
    std::fs::create_dir_all(&non_git).expect("create dir");

    let init = run_decapod(&non_git, &["init", "--force", "--no-git"], &[]);
    assert!(
        init.status.success(),
        "decapod init --no-git failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    let acq = run_decapod(&non_git, &["session", "acquire"], &[]);
    assert!(acq.status.success(), "session acquire failed");
    let password = String::from_utf8_lossy(&acq.stdout)
        .lines()
        .find_map(|line| {
            line.strip_prefix("Password: ")
                .map(|s| s.trim().to_string())
        })
        .expect("session password");
    let env = [("DECAPOD_SESSION_PASSWORD", password.as_str())];

    // Real git probe error in a non-git directory must fail non-zero
    let out = run_decapod(&non_git, &["govern", "watcher", "run"], &env);
    assert!(
        !out.status.success(),
        "watcher run must fail when git probes fail"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("WATCHER_PROBE_FAILED"),
        "expected WATCHER_PROBE_FAILED error, got: {stderr}"
    );

    // Health summary must still report watcher_stale: true (no fabricated event)
    let health = run_decapod(&non_git, &["govern", "health", "summary"], &env);
    assert!(health.status.success(), "health summary failed");
    let summary: Value = serde_json::from_slice(&health.stdout).expect("health summary json");
    assert_eq!(summary["watcher_stale"], Value::Bool(true));
}
