use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

const ACTOR: &str = "tester";

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn git_raw(dir: &Path, args: &[&str]) -> Output {
    Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

fn cli(dir: &Path, actor: &str, password: Option<&str>, args: &[&str]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_decapod"));
    for (k, _) in std::env::vars_os() {
        let s = k.to_string_lossy();
        if s.starts_with("DECAPOD_") || s.starts_with("GIT_") {
            cmd.env_remove(k);
        }
    }
    cmd.current_dir(dir)
        .env("DECAPOD_AGENT_ID", actor)
        .env("DECAPOD_CLAIM_AUTORUN", "0")
        .env("DECAPOD_STORAGE_OWNER", "1");
    if let Some(pw) = password {
        cmd.env("DECAPOD_SESSION_PASSWORD", pw);
    }
    cmd.args(args).output().unwrap()
}

fn success_json(out: Output) -> Value {
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "command failed ({:?}):\nstdout: {stdout}\nstderr: {stderr}",
        out.status.code()
    );
    serde_json::from_str(&stdout).unwrap_or_else(|e| {
        panic!("expected JSON stdout ({e}):\nstdout: {stdout}\nstderr: {stderr}")
    })
}

fn failure_text(out: Output) -> String {
    assert!(
        !out.status.success(),
        "expected failure, got success:\nstdout: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

struct TestRepo {
    _root: TempDir,
    root_path: PathBuf,
    password: String,
    base_commit: String,
}

impl TestRepo {
    fn new() -> Self {
        let dir = TempDir::new().unwrap();
        let root = dir.path().to_path_buf();
        git(&root, &["init", "-b", "master"]);
        git(&root, &["config", "user.name", "Test User"]);
        git(&root, &["config", "user.email", "test@example.invalid"]);
        fs::write(root.join("README.md"), "# test\n").unwrap();
        git(&root, &["add", "README.md"]);
        git(&root, &["commit", "-m", "initial"]);

        let init_out = cli(
            &root,
            ACTOR,
            None,
            &[
                "init",
                "--force",
                "--no-ci",
                "--no-specs",
                "--no-container-workspaces",
            ],
        );
        assert!(
            init_out.status.success(),
            "decapod init failed: {}",
            String::from_utf8_lossy(&init_out.stderr)
        );
        // Ignore runtime sqlite & lock files in git
        let existing_gi = fs::read_to_string(root.join(".gitignore")).unwrap_or_default();
        if !existing_gi.contains(".decapod/data/") {
            fs::write(
                root.join(".gitignore"),
                format!(
                    "{existing_gi}\n.decapod/data/\n.decapod/managed/governance-document.lock\n"
                ),
            )
            .unwrap();
        }
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-m", "chore: decapod init"]);

        let session_out = cli(&root, ACTOR, None, &["session", "acquire"]);
        assert!(
            session_out.status.success(),
            "session acquire failed: {} {}",
            String::from_utf8_lossy(&session_out.stdout),
            String::from_utf8_lossy(&session_out.stderr)
        );
        let session_text = String::from_utf8_lossy(&session_out.stdout);
        let password = session_text
            .lines()
            .find_map(|line| {
                line.trim()
                    .strip_prefix("Password:")
                    .map(|p| p.trim().to_string())
            })
            .unwrap_or_else(|| {
                let parsed: Value = serde_json::from_str(&session_text).unwrap();
                parsed["password"].as_str().unwrap().to_string()
            });

        let base_commit = git(&root, &["rev-parse", "HEAD"]);
        Self {
            _root: dir,
            root_path: root,
            password,
            base_commit,
        }
    }

    fn add_and_claim_todo(&self, title: &str) -> String {
        let added = success_json(cli(
            &self.root_path,
            ACTOR,
            Some(&self.password),
            &["todo", "add", title],
        ));
        let id = added["id"].as_str().unwrap().to_string();
        success_json(cli(
            &self.root_path,
            ACTOR,
            Some(&self.password),
            &["todo", "claim", "--id", &id, "--lease-seconds", "3600"],
        ));
        id
    }

    fn ensure_worktree(&self, branch: &str) -> PathBuf {
        let out = success_json(cli(
            &self.root_path,
            ACTOR,
            Some(&self.password),
            &["workspace", "ensure", "--branch", branch],
        ));
        PathBuf::from(out["worktree_path"].as_str().unwrap())
    }
}

fn commit_checkpoint(wt: &Path, pw: &str, ckpt_id: &str, msg: &str) -> String {
    git(wt, &["add", "-A"]);
    success_json(cli(
        wt,
        ACTOR,
        Some(pw),
        &[
            "govern",
            "artifacts",
            "checkpoint",
            "--id",
            ckpt_id,
            "--summary",
            msg,
        ],
    ));
    git(wt, &["add", ".decapod/governance.json"]);
    git(wt, &["commit", "-m", msg]);
    git(wt, &["rev-parse", "HEAD"])
}

fn setup_shared_workstream(
    repo: &TestRepo,
    _task_id: &str,
    branch: &str,
) -> (PathBuf, String, String) {
    let wt = repo.ensure_worktree(branch);
    git(&wt, &["config", "user.name", "Test User"]);
    git(&wt, &["config", "user.email", "test@example.invalid"]);

    let initial_doc = success_json(cli(
        &wt,
        ACTOR,
        Some(&repo.password),
        &["govern", "artifacts", "status"],
    ));
    let change_id = initial_doc["change"]["id"].as_str().unwrap().to_string();
    let run_id = initial_doc["sections"]["trajectory"]["run_id"]
        .as_str()
        .unwrap()
        .to_string();

    fs::create_dir_all(wt.join("src")).unwrap();
    fs::write(wt.join("src/common.rs"), "pub fn base() -> u32 { 1 }\n").unwrap();
    success_json(cli(
        &wt,
        ACTOR,
        Some(&repo.password),
        &[
            "govern",
            "trajectory",
            "record",
            "--run-id",
            &run_id,
            "--inspected-file",
            "src/common.rs",
            "--modified-file",
            "src/common.rs",
            "--command",
            "cargo check",
            "--tool-call",
            "run_command",
            "--check",
            "baseline=passed",
            "--evidence",
            "base:ok",
        ],
    ));
    commit_checkpoint(&wt, &repo.password, "ckpt-shared-base", "shared base");
    (wt, change_id, run_id)
}

#[test]
fn cli_reconciles_two_branch_no_commit_ours_merge_hash_mismatch_and_verifies_checkpoints() {
    let repo = TestRepo::new();
    let task_id = repo.add_and_claim_todo("Shared merge recovery #1780");
    let main_branch = format!("agent/{ACTOR}/{task_id}-main-wt");
    let (wt, change_id, run_id) = setup_shared_workstream(&repo, &task_id, &main_branch);
    let shared_sha = git(&wt, &["rev-parse", "HEAD"]);
    let intent_id = {
        let doc = success_json(cli(
            &wt,
            ACTOR,
            Some(&repo.password),
            &["govern", "artifacts", "status"],
        ));
        doc["sections"]["trajectory"]["intent_id"]
            .as_str()
            .unwrap()
            .to_string()
    };

    // Branch B modifies an upper trajectory field (`inspected_files` / `modified_files`)
    // separated from `artifact_hash` by unchanged `declared_commands`/`tool_calls`/`checks`
    // lines so `git merge --no-commit -X ours` mixes fields -> `Trajectory artifact hash mismatch`.
    fs::write(wt.join("src/b.rs"), "pub fn b() -> u32 { 3 }\n").unwrap();
    success_json(cli(
        &wt,
        ACTOR,
        Some(&repo.password),
        &[
            "govern",
            "trajectory",
            "record",
            "--run-id",
            &run_id,
            "--inspected-file",
            "src/b.rs",
            "--modified-file",
            "src/b.rs",
        ],
    ));
    let side_sha = commit_checkpoint(&wt, &repo.password, "ckpt-branch-b", "branch b work");
    git(&wt, &["branch", "side-branch-b", &side_sha]);
    git(&wt, &["reset", "--hard", &shared_sha]);

    // Branch A modifies lower fields (`checks`, `loops`, `evidence`) and `src/a.rs`
    fs::write(wt.join("src/a.rs"), "pub fn a() -> u32 { 2 }\n").unwrap();
    let loop_a = json!({
        "intent_id": intent_id,
        "trajectory_id": run_id,
        "loop_id": "verify-a",
        "loop_type": "verification",
        "attempt": 1,
        "trigger": "agent",
        "grader_result": "pass",
        "feedback": "a passed",
        "proof_refs": ["test:a"],
        "mutation_proposal": "none",
        "status": "passed"
    })
    .to_string();
    success_json(cli(
        &wt,
        ACTOR,
        Some(&repo.password),
        &[
            "govern",
            "trajectory",
            "record",
            "--run-id",
            &run_id,
            "--check",
            "unit_a=passed",
            "--evidence",
            "a:passed",
            "--loop-json",
            &loop_a,
        ],
    ));
    commit_checkpoint(&wt, &repo.password, "ckpt-branch-a", "branch a work");

    // Reproduce #1780: `git merge --no-commit -X ours` mixes trajectory fields/hashes
    let merge_out = git_raw(&wt, &["merge", "--no-commit", "-X", "ours", &side_sha]);
    assert!(
        merge_out.status.success(),
        "merge -X ours failed: {}",
        String::from_utf8_lossy(&merge_out.stderr)
    );

    let broken_traj = failure_text(cli(
        &wt,
        ACTOR,
        Some(&repo.password),
        &["govern", "trajectory", "status", "--run-id", &run_id],
    ));
    assert!(
        broken_traj.contains("Trajectory artifact hash mismatch"),
        "expected Trajectory artifact hash mismatch before reconciliation, got: {broken_traj}"
    );
    let broken_artifacts = failure_text(cli(
        &wt,
        ACTOR,
        Some(&repo.password),
        &["govern", "artifacts", "status"],
    ));
    assert!(
        broken_artifacts.contains("Trajectory artifact hash mismatch"),
        "expected artifacts status to fail on hash mismatch before reconciliation, got: {broken_artifacts}"
    );

    // Supported recovery via `decapod govern artifacts reconcile-merge`
    let reconciled = success_json(cli(
        &wt,
        ACTOR,
        Some(&repo.password),
        &["govern", "artifacts", "reconcile-merge"],
    ));
    assert_eq!(reconciled["change"]["id"], change_id);
    let ckpt_ids: Vec<&str> = reconciled["checkpoints"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ckpt_ids,
        vec!["ckpt-shared-base", "ckpt-branch-a", "ckpt-branch-b"]
    );

    // Both status surfaces must now pass without manual hash editing
    let artifacts_ok = success_json(cli(
        &wt,
        ACTOR,
        Some(&repo.password),
        &["govern", "artifacts", "status"],
    ));
    assert_eq!(artifacts_ok["change"]["id"], change_id);

    let traj_ok = success_json(cli(
        &wt,
        ACTOR,
        Some(&repo.password),
        &["govern", "trajectory", "status", "--run-id", &run_id],
    ));
    assert_eq!(traj_ok["status"], "ok", "{traj_ok:?}");
    assert_eq!(traj_ok["proof_status"], "passed", "{traj_ok:?}");

    let traj_section = &artifacts_ok["sections"]["trajectory"];
    let modified: Vec<&str> = traj_section["modified_files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(modified.contains(&"src/common.rs"));
    assert!(modified.contains(&"src/b.rs"));

    let check_names: Vec<&str> = traj_section["checks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert!(check_names.contains(&"baseline"));
    assert!(check_names.contains(&"unit_a"));

    // Record merge checkpoint and commit the merge; checkpoint history must prove cleanly
    let merged_sha = commit_checkpoint(&wt, &repo.password, "ckpt-merge-1780", "merge branches");
    let report = success_json(cli(
        &wt,
        ACTOR,
        Some(&repo.password),
        &[
            "govern",
            "artifacts",
            "verify-checkpoints",
            "--base-branch",
            &repo.base_commit,
            "--head-ref",
            &merged_sha,
            "--target-base",
            "master",
            "--format",
            "json",
        ],
    ));
    assert_eq!(report["disposition"], "proven", "{report:?}");
    assert_eq!(report["history_proven"], true, "{report:?}");
    assert_eq!(report["findings"], json!([]), "{report:?}");
}

#[test]
fn cli_reconcile_merge_never_promotes_failed_or_missing_proof_and_refuses_conflicts() {
    let repo = TestRepo::new();
    let task_id = repo.add_and_claim_todo("Negative controls #1780");
    let main_branch = format!("agent/{ACTOR}/{task_id}-neg-main");
    let (wt, _change_id, run_id) = setup_shared_workstream(&repo, &task_id, &main_branch);
    let shared_sha = git(&wt, &["rev-parse", "HEAD"]);

    // 1. Non-merge invocation must fail closed with GOVERNANCE_MERGE_NOT_IN_PROGRESS
    let non_merge_err = failure_text(cli(
        &wt,
        ACTOR,
        Some(&repo.password),
        &["govern", "artifacts", "reconcile-merge"],
    ));
    assert!(
        non_merge_err.contains("GOVERNANCE_MERGE_NOT_IN_PROGRESS"),
        "{non_merge_err}"
    );

    // 2. Merging a branch with a FAILED check must preserve failure (never become passing)
    fs::write(wt.join("src/fail.rs"), "pub fn fail() {}\n").unwrap();
    success_json(cli(
        &wt,
        ACTOR,
        Some(&repo.password),
        &[
            "govern",
            "trajectory",
            "record",
            "--run-id",
            &run_id,
            "--inspected-file",
            "src/fail.rs",
            "--check",
            "security_gate=failed",
        ],
    ));
    let fail_sha = commit_checkpoint(&wt, &repo.password, "ckpt-fail", "failing check");
    git(&wt, &["branch", "neg-fail-branch", &fail_sha]);
    git(&wt, &["reset", "--hard", &shared_sha]);

    // 3a. Prepare conflicting-check branch off shared_sha (`unit_pass=failed`)
    success_json(cli(
        &wt,
        ACTOR,
        Some(&repo.password),
        &[
            "govern",
            "trajectory",
            "record",
            "--run-id",
            &run_id,
            "--check",
            "unit_pass=failed",
        ],
    ));
    let conflict_sha = commit_checkpoint(
        &wt,
        &repo.password,
        "ckpt-conflict",
        "conflicting unit_pass=failed",
    );
    git(&wt, &["branch", "neg-conflict-branch", &conflict_sha]);
    git(&wt, &["reset", "--hard", &shared_sha]);

    // Advance main branch with an unrelated passing check (`unit_pass=passed`)
    fs::write(wt.join("src/pass.rs"), "pub fn pass() {}\n").unwrap();
    success_json(cli(
        &wt,
        ACTOR,
        Some(&repo.password),
        &[
            "govern",
            "trajectory",
            "record",
            "--run-id",
            &run_id,
            "--inspected-file",
            "src/pass.rs",
            "--check",
            "unit_pass=passed",
        ],
    ));
    commit_checkpoint(&wt, &repo.password, "ckpt-pass", "passing work");

    let merge_fail = git_raw(&wt, &["merge", "--no-commit", "-X", "ours", &fail_sha]);
    assert!(merge_fail.status.success());

    let reconciled_fail = success_json(cli(
        &wt,
        ACTOR,
        Some(&repo.password),
        &["govern", "artifacts", "reconcile-merge"],
    ));
    assert!(
        reconciled_fail["sections"].get("validation").is_none(),
        "stale validation receipt must be cleared after trajectory merge"
    );
    let traj_after = success_json(cli(
        &wt,
        ACTOR,
        Some(&repo.password),
        &["govern", "trajectory", "status", "--run-id", &run_id],
    ));
    assert_eq!(traj_after["proof_status"], "failed", "{traj_after:?}");
    assert_eq!(
        traj_after["verdicts"]["completion_proof"], "unsupported",
        "{traj_after:?}"
    );
    git(&wt, &["merge", "--abort"]);

    // 3b. Conflicting status for the SAME check name must fail closed with GOVERNANCE_MERGE_PROOF_CONFLICT
    let _ = git_raw(&wt, &["merge", "--no-commit", "-X", "ours", &conflict_sha]);
    let proof_conflict = failure_text(cli(
        &wt,
        ACTOR,
        Some(&repo.password),
        &["govern", "artifacts", "reconcile-merge"],
    ));
    assert!(
        proof_conflict.contains("GOVERNANCE_MERGE_PROOF_CONFLICT"),
        "{proof_conflict}"
    );
    git(&wt, &["merge", "--abort"]);

    // 4. Unaccepted distinct change.id must fail closed with GOVERNANCE_MERGE_AUTHORITY_CONFLICT
    let other_task = repo.add_and_claim_todo("Competing unaccepted PR #1780");
    let other_branch = format!("agent/{ACTOR}/{other_task}-other-pr");
    let other_wt = repo.ensure_worktree(&other_branch);
    git(&other_wt, &["config", "user.name", "Test User"]);
    git(&other_wt, &["config", "user.email", "test@example.invalid"]);
    fs::create_dir_all(other_wt.join("src")).unwrap();
    fs::write(other_wt.join("src/competing.rs"), "pub fn c() {}\n").unwrap();
    let other_sha = commit_checkpoint(
        &other_wt,
        &repo.password,
        "ckpt-competing",
        "competing unaccepted PR",
    );
    let _ = git_raw(&wt, &["merge", "--no-commit", "-X", "ours", &other_sha]);
    let auth_conflict = failure_text(cli(
        &wt,
        ACTOR,
        Some(&repo.password),
        &["govern", "artifacts", "reconcile-merge"],
    ));
    assert!(
        auth_conflict.contains("GOVERNANCE_MERGE_AUTHORITY_CONFLICT"),
        "{auth_conflict}"
    );
    git(&wt, &["merge", "--abort"]);
}

impl TestRepo {
    fn new_with_specs() -> Self {
        let dir = TempDir::new().unwrap();
        let root = dir.path().to_path_buf();
        git(&root, &["init", "-b", "master"]);
        git(&root, &["config", "user.name", "Test User"]);
        git(&root, &["config", "user.email", "test@example.invalid"]);
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("README.md"), "# test\n").unwrap();
        fs::write(root.join("src/lib.rs"), "pub fn base() -> u32 { 1 }\n").unwrap();
        git(&root, &["add", "README.md", "src/lib.rs"]);
        git(&root, &["commit", "-m", "initial"]);

        let init_out = cli(
            &root,
            ACTOR,
            None,
            &[
                "init",
                "--force",
                "--no-ci",
                "--no-container-workspaces",
                "--product-name",
                "reconcile-fixture",
                "--product-summary",
                "Fixture repository for managed spec projection reconciliation tests.",
            ],
        );
        assert!(
            init_out.status.success(),
            "decapod init failed: {}",
            String::from_utf8_lossy(&init_out.stderr)
        );
        let existing_gi = fs::read_to_string(root.join(".gitignore")).unwrap_or_default();
        if !existing_gi.contains(".decapod/data/") {
            fs::write(
                root.join(".gitignore"),
                format!(
                    "{existing_gi}\n.decapod/data/\n.decapod/managed/governance-document.lock\n"
                ),
            )
            .unwrap();
        }
        let existing_cfg =
            fs::read_to_string(root.join(".decapod/config.toml")).unwrap_or_default();
        if !existing_cfg.contains("[workspace]") {
            fs::write(
                root.join(".decapod/config.toml"),
                format!("{existing_cfg}\n[workspace]\nmin_free_bytes = 1\n"),
            )
            .unwrap();
        }
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-m", "chore: decapod init with specs"]);

        let session_out = cli(&root, ACTOR, None, &["session", "acquire"]);
        assert!(
            session_out.status.success(),
            "session acquire failed: {} {}",
            String::from_utf8_lossy(&session_out.stdout),
            String::from_utf8_lossy(&session_out.stderr)
        );
        let session_text = String::from_utf8_lossy(&session_out.stdout);
        let password = session_text
            .lines()
            .find_map(|line| {
                line.trim()
                    .strip_prefix("Password:")
                    .map(|p| p.trim().to_string())
            })
            .unwrap_or_else(|| {
                let parsed: Value = serde_json::from_str(&session_text).unwrap();
                parsed["password"].as_str().unwrap().to_string()
            });

        let base_commit = git(&root, &["rev-parse", "HEAD"]);
        Self {
            _root: dir,
            root_path: root,
            password,
            base_commit,
        }
    }
}

fn record_canonical_spec_reviews(wt: &Path, password: &str, updated_spec: &str) {
    for path in [
        ".decapod/managed/specs/ARCHITECTURE.md",
        ".decapod/managed/specs/INTERFACES.md",
        ".decapod/managed/specs/OPERATIONS.md",
        ".decapod/managed/specs/SECURITY.md",
    ] {
        let disposition = if path == updated_spec {
            "updated"
        } else {
            "unchanged-with-reason"
        };
        let reason =
            format!("Reviewed {path} against current candidate code bytes for #2108 fixture.");
        let out = cli(
            wt,
            ACTOR,
            Some(password),
            &[
                "govern",
                "plan",
                "review-spec",
                "--path",
                path,
                "--disposition",
                disposition,
                "--reason",
                &reason,
            ],
        );
        assert!(
            out.status.success(),
            "review-spec {path} failed: {} {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn cli_workspace_reconcile_recovers_two_workstream_projection_conflicts_and_surfaces_stale_spec_review()
 {
    let repo = TestRepo::new_with_specs();

    // Workstream A (will be accepted onto master first)
    let task_a = repo.add_and_claim_todo("Workstream A architecture change (#2108)");
    let branch_a = format!("agent/{ACTOR}/{task_a}-workstream-a");
    let wt_a = repo.ensure_worktree(&branch_a);
    git(&wt_a, &["config", "user.name", "Test User"]);
    git(&wt_a, &["config", "user.email", "test@example.invalid"]);
    fs::write(wt_a.join("src/alpha.rs"), "pub fn alpha() -> u32 { 10 }\n").unwrap();
    let arch_path = wt_a.join(".decapod/managed/specs/ARCHITECTURE.md");
    let arch_body = fs::read_to_string(&arch_path).unwrap();
    fs::write(
        &arch_path,
        arch_body.replacen(
            "<!-- decapod:codebase-attestation:start -->",
            "## Workstream A Component\nWorkstream A authored architecture contract.\n\n<!-- decapod:codebase-attestation:start -->",
            1,
        ),
    )
    .unwrap();
    let refresh_a = cli(
        &wt_a,
        ACTOR,
        Some(&repo.password),
        &["rpc", "--op", "specs.refresh", "--params", "{}"],
    );
    assert!(
        refresh_a.status.success(),
        "specs.refresh A failed: {}",
        String::from_utf8_lossy(&refresh_a.stderr)
    );
    record_canonical_spec_reviews(
        &wt_a,
        &repo.password,
        ".decapod/managed/specs/ARCHITECTURE.md",
    );
    let sha_a = commit_checkpoint(
        &wt_a,
        &repo.password,
        "ckpt-ws-a-2108",
        "Workstream A implementation and architecture spec",
    );

    // Workstream B (independent concurrent branch from original master)
    let task_b = repo.add_and_claim_todo("Workstream B operations change (#2108)");
    let branch_b = format!("agent/{ACTOR}/{task_b}-workstream-b");
    let wt_b = repo.ensure_worktree(&branch_b);
    git(&wt_b, &["config", "user.name", "Test User"]);
    git(&wt_b, &["config", "user.email", "test@example.invalid"]);
    fs::write(wt_b.join("src/beta.rs"), "pub fn beta() -> u32 { 20 }\n").unwrap();
    let ops_path = wt_b.join(".decapod/managed/specs/OPERATIONS.md");
    let ops_body = fs::read_to_string(&ops_path).unwrap();
    fs::write(
        &ops_path,
        ops_body.replacen(
            "<!-- decapod:codebase-attestation:start -->",
            "## Workstream B Runbook\nWorkstream B authored operations contract.\n\n<!-- decapod:codebase-attestation:start -->",
            1,
        ),
    )
    .unwrap();
    let refresh_b = cli(
        &wt_b,
        ACTOR,
        Some(&repo.password),
        &["rpc", "--op", "specs.refresh", "--params", "{}"],
    );
    assert!(
        refresh_b.status.success(),
        "specs.refresh B failed: {}",
        String::from_utf8_lossy(&refresh_b.stderr)
    );
    record_canonical_spec_reviews(
        &wt_b,
        &repo.password,
        ".decapod/managed/specs/OPERATIONS.md",
    );
    let sha_b = commit_checkpoint(
        &wt_b,
        &repo.password,
        "ckpt-ws-b-2108",
        "Workstream B implementation and operations spec",
    );

    // Accept Workstream A onto master
    git(&repo.root_path, &["merge", "--ff-only", &sha_a]);
    let accepted_master = git(&repo.root_path, &["rev-parse", "HEAD"]);
    assert_eq!(accepted_master, sha_a);

    // 1. Read-only preview in Workstream B must report only projection/governance
    //    conflicts and leave Git objects, index, and worktree untouched.
    let before_objects = git(&wt_b, &["count-objects", "-v"]);
    let before_index = git(&wt_b, &["ls-files", "--stage"]);
    let preview = success_json(cli(
        &wt_b,
        ACTOR,
        Some(&repo.password),
        &[
            "workspace",
            "reconcile",
            "--dry-run",
            "--base-branch",
            "master",
            "--json",
        ],
    ));
    assert_eq!(preview["outcome"], "preview", "{preview:?}");
    assert_eq!(
        preview["status"], "recoverable_projection_only",
        "{preview:?}"
    );
    assert_eq!(preview["auto_recoverable"], true, "{preview:?}");
    assert_eq!(preview["mutated"], false, "{preview:?}");
    assert_eq!(preview["head_commit"], sha_b);
    assert_eq!(preview["base_commit"], accepted_master);
    assert_eq!(preview["blocking_paths"], json!([]), "{preview:?}");
    let families: Vec<&str> = preview["conflicts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["family"].as_str().unwrap())
        .collect();
    assert!(
        families.contains(&"managed_spec_projection"),
        "expected managed_spec_projection in {families:?}"
    );
    assert!(
        families.contains(&"managed_spec_manifest"),
        "expected managed_spec_manifest in {families:?}"
    );
    assert!(
        families.contains(&"governance_lineage"),
        "expected governance_lineage in {families:?}"
    );
    assert_eq!(git(&wt_b, &["count-objects", "-v"]), before_objects);
    assert_eq!(git(&wt_b, &["ls-files", "--stage"]), before_index);
    assert!(git(&wt_b, &["status", "--porcelain"]).is_empty());

    // 1b. RPC surface returns matching read-only preview structurally.
    let rpc_preview = success_json(cli(
        &wt_b,
        ACTOR,
        Some(&repo.password),
        &[
            "rpc",
            "--op",
            "workspace.reconcile",
            "--params",
            r#"{"dry_run":true,"base_branch":"master"}"#,
        ],
    ));
    assert_eq!(rpc_preview["success"], true, "{rpc_preview:?}");
    assert_eq!(
        rpc_preview["result"]["status"],
        "recoverable_projection_only"
    );

    // 2. Apply deterministic projection-only reconciliation with --commit.
    let applied = success_json(cli(
        &wt_b,
        ACTOR,
        Some(&repo.password),
        &[
            "workspace",
            "reconcile",
            "--apply",
            "--commit",
            "--base-branch",
            "master",
            "--json",
        ],
    ));
    assert_eq!(applied["outcome"], "applied", "{applied:?}");
    assert_eq!(applied["merge_committed"], true, "{applied:?}");
    assert_eq!(applied["governance_reconciled"], true, "{applied:?}");
    assert_eq!(applied["refreshed_manifest"], true, "{applied:?}");
    assert_eq!(
        applied["spec_review"]["fresh"], false,
        "inherited code changes must surface STALE_SPEC_REVIEW: {applied:?}"
    );
    assert!(
        applied["spec_review"]["stale_or_missing_reason"]
            .as_str()
            .unwrap_or("")
            .contains("STALE_SPEC_REVIEW"),
        "expected STALE_SPEC_REVIEW diagnostic: {applied:?}"
    );
    let step_names: Vec<&str> = applied["completed_steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["step"].as_str().unwrap())
        .collect();
    for required_step in [
        "preflight_preview",
        "git_merge_start",
        "recover_managed_specs",
        "reconcile_governance_journal",
        "refresh_managed_specs",
        "verify_base_unchanged",
        "checkpoint_and_commit",
        "inspect_spec_reviews",
    ] {
        assert!(
            step_names.contains(&required_step),
            "missing completed step {required_step} in {step_names:?}"
        );
    }

    // Both branches' authored source files and authored living specs are retained.
    assert!(wt_b.join("src/alpha.rs").is_file());
    assert!(wt_b.join("src/beta.rs").is_file());
    let merged_arch =
        fs::read_to_string(wt_b.join(".decapod/managed/specs/ARCHITECTURE.md")).unwrap();
    let merged_ops = fs::read_to_string(wt_b.join(".decapod/managed/specs/OPERATIONS.md")).unwrap();
    assert!(merged_arch.contains("Workstream A authored architecture contract."));
    assert!(merged_ops.contains("Workstream B authored operations contract."));

    // Checkpoint history remains proven against the new accepted master.
    let reconciled_head = applied["resulting_head_commit"]
        .as_str()
        .unwrap()
        .to_string();
    let verify_report = success_json(cli(
        &wt_b,
        ACTOR,
        Some(&repo.password),
        &[
            "govern",
            "artifacts",
            "verify-checkpoints",
            "--base-branch",
            &accepted_master,
            "--head-ref",
            &reconciled_head,
            "--target-base",
            "master",
            "--format",
            "json",
        ],
    ));
    assert_eq!(verify_report["disposition"], "proven", "{verify_report:?}");
    assert_eq!(verify_report["history_proven"], true, "{verify_report:?}");

    // 3. Concurrent base advance: master advances again; preview reports the new base SHA.
    fs::write(
        repo.root_path.join("src/gamma.rs"),
        "pub fn gamma() -> u32 { 30 }\n",
    )
    .unwrap();
    git(&repo.root_path, &["add", "src/gamma.rs"]);
    git(
        &repo.root_path,
        &["commit", "-m", "chore: concurrent master advance"],
    );
    let advanced_master = git(&repo.root_path, &["rev-parse", "HEAD"]);
    let after_advance = success_json(cli(
        &wt_b,
        ACTOR,
        Some(&repo.password),
        &[
            "workspace",
            "reconcile",
            "--dry-run",
            "--base-branch",
            "master",
            "--json",
        ],
    ));
    assert_eq!(after_advance["base_commit"], advanced_master);
    assert_eq!(after_advance["head_commit"], reconciled_head);
    assert_eq!(after_advance["status"], "clean");
}

#[test]
fn cli_workspace_reconcile_refuses_authored_spec_overlap_and_reviewed_config_without_mutation() {
    let repo = TestRepo::new_with_specs();

    let task = repo.add_and_claim_todo("Conflicting authored spec and config (#2108)");
    let branch = format!("agent/{ACTOR}/{task}-conflict-branch");
    let wt = repo.ensure_worktree(&branch);
    git(&wt, &["config", "user.name", "Test User"]);
    git(&wt, &["config", "user.email", "test@example.invalid"]);

    // Candidate edits line 1 of INTERFACES.md and protection policy in config.toml
    let iface_path = wt.join(".decapod/managed/specs/INTERFACES.md");
    let orig_iface = fs::read_to_string(&iface_path).unwrap();
    fs::write(
        &iface_path,
        format!("# Candidate Interface Contract\n{orig_iface}"),
    )
    .unwrap();
    let cfg_path = wt.join(".decapod/config.toml");
    let orig_cfg = fs::read_to_string(&cfg_path).unwrap();
    fs::write(
        &cfg_path,
        format!("{orig_cfg}\n# candidate policy review marker\n"),
    )
    .unwrap();
    commit_checkpoint(
        &wt,
        &repo.password,
        "ckpt-conflict-candidate",
        "Candidate interface and config edits",
    );

    // Master makes an overlapping edit to INTERFACES.md line 1 and config.toml
    let root_iface = repo.root_path.join(".decapod/managed/specs/INTERFACES.md");
    fs::write(
        &root_iface,
        format!("# Accepted Master Interface Contract\n{orig_iface}"),
    )
    .unwrap();
    let root_cfg = repo.root_path.join(".decapod/config.toml");
    fs::write(
        &root_cfg,
        format!("{orig_cfg}\n# accepted master policy review marker\n"),
    )
    .unwrap();
    git(
        &repo.root_path,
        &[
            "add",
            ".decapod/managed/specs/INTERFACES.md",
            ".decapod/config.toml",
        ],
    );
    git(
        &repo.root_path,
        &[
            "commit",
            "-m",
            "chore: overlapping interface and config on master",
        ],
    );

    let before_objects = git(&wt, &["count-objects", "-v"]);
    let before_index = git(&wt, &["ls-files", "--stage"]);
    let before_head = git(&wt, &["rev-parse", "HEAD"]);

    let preview = success_json(cli(
        &wt,
        ACTOR,
        Some(&repo.password),
        &[
            "workspace",
            "reconcile",
            "--dry-run",
            "--base-branch",
            "master",
            "--json",
        ],
    ));
    assert_eq!(
        preview["status"], "manual_resolution_required",
        "{preview:?}"
    );
    assert_eq!(preview["auto_recoverable"], false, "{preview:?}");
    assert!(
        preview["blocking_paths"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p == ".decapod/managed/specs/INTERFACES.md"),
        "{preview:?}"
    );
    assert!(
        preview["blocking_paths"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p == ".decapod/config.toml"),
        "{preview:?}"
    );

    let err = failure_text(cli(
        &wt,
        ACTOR,
        Some(&repo.password),
        &[
            "workspace",
            "reconcile",
            "--apply",
            "--base-branch",
            "master",
        ],
    ));
    assert!(
        err.contains("RECONCILE_MANUAL_RESOLUTION_REQUIRED"),
        "{err}"
    );
    assert!(err.contains("authored_spec_review"), "{err}");
    assert!(err.contains("reviewed_configuration"), "{err}");

    // Zero Git mutations occurred on refusal.
    assert_eq!(git(&wt, &["rev-parse", "HEAD"]), before_head);
    assert_eq!(git(&wt, &["count-objects", "-v"]), before_objects);
    assert_eq!(git(&wt, &["ls-files", "--stage"]), before_index);
    assert!(git(&wt, &["status", "--porcelain"]).is_empty());
    assert!(
        !git_raw(&wt, &["rev-parse", "--verify", "MERGE_HEAD"])
            .status
            .success()
    );
}

#[test]
fn reconcile_merge_consolidate_workstreams_audited_opt_in_2830() {
    let repo = TestRepo::new();
    let master_sha = git(&repo.root_path, &["rev-parse", "master"]);

    // Workstream A (primary)
    let task_a = repo.add_and_claim_todo("Consolidation primary workstream (#2830)");
    let branch_a = format!("agent/{ACTOR}/{task_a}-primary");
    let wt_a = repo.ensure_worktree(&branch_a);
    git(&wt_a, &["config", "user.name", "Test User"]);
    git(&wt_a, &["config", "user.email", "test@example.invalid"]);
    fs::create_dir_all(wt_a.join("src")).unwrap();
    fs::write(
        wt_a.join("src/primary.rs"),
        "pub fn primary() -> u32 { 1 }\n",
    )
    .unwrap();
    let claim_a = cli(
        &wt_a,
        ACTOR,
        Some(&repo.password),
        &[
            "govern",
            "artifacts",
            "claim",
            "--id",
            "claim:primary-2830",
            "--statement",
            "Primary workstream adds src/primary.rs",
            "--falsifier",
            "src/primary.rs missing",
            "--status",
            "open",
            "--proof-ref",
            "src/primary.rs",
        ],
    );
    assert!(
        claim_a.status.success(),
        "{}",
        String::from_utf8_lossy(&claim_a.stderr)
    );
    let sha_a = commit_checkpoint(
        &wt_a,
        &repo.password,
        "ckpt-primary-1",
        "primary workstream commit",
    );
    let doc_a: Value =
        serde_json::from_str(&fs::read_to_string(wt_a.join(".decapod/governance.json")).unwrap())
            .unwrap();
    let change_a = doc_a["change"]["id"].as_str().unwrap().to_string();

    // Workstream B (independently checkpoint-proven branch off master)
    let task_b = repo.add_and_claim_todo("Consolidation absorbed workstream (#2830)");
    let branch_b = format!("agent/{ACTOR}/{task_b}-absorbed");
    let wt_b = repo.ensure_worktree(&branch_b);
    git(&wt_b, &["config", "user.name", "Test User"]);
    git(&wt_b, &["config", "user.email", "test@example.invalid"]);
    fs::create_dir_all(wt_b.join("src")).unwrap();
    fs::write(
        wt_b.join("src/absorbed.rs"),
        "pub fn absorbed() -> u32 { 2 }\n",
    )
    .unwrap();
    let claim_b = cli(
        &wt_b,
        ACTOR,
        Some(&repo.password),
        &[
            "govern",
            "artifacts",
            "claim",
            "--id",
            "claim:absorbed-2830",
            "--statement",
            "Absorbed workstream adds src/absorbed.rs",
            "--falsifier",
            "src/absorbed.rs missing",
            "--status",
            "open",
            "--proof-ref",
            "src/absorbed.rs",
        ],
    );
    assert!(
        claim_b.status.success(),
        "{}",
        String::from_utf8_lossy(&claim_b.stderr)
    );
    let sha_b = commit_checkpoint(
        &wt_b,
        &repo.password,
        "ckpt-absorbed-1",
        "absorbed workstream commit",
    );
    let doc_b: Value =
        serde_json::from_str(&fs::read_to_string(wt_b.join(".decapod/governance.json")).unwrap())
            .unwrap();
    let change_b = doc_b["change"]["id"].as_str().unwrap().to_string();
    assert_ne!(change_a, change_b);

    // Workstream C (unproven branch with an uncheckpointed commit)
    let task_c = repo.add_and_claim_todo("Unproven workstream (#2830)");
    let branch_c = format!("agent/{ACTOR}/{task_c}-unproven");
    let wt_c = repo.ensure_worktree(&branch_c);
    git(&wt_c, &["config", "user.name", "Test User"]);
    git(&wt_c, &["config", "user.email", "test@example.invalid"]);
    fs::create_dir_all(wt_c.join("src")).unwrap();
    fs::write(wt_c.join("src/unproven.rs"), "pub fn bad() {}\n").unwrap();
    git(
        &wt_c,
        &["add", "src/unproven.rs", ".decapod/governance.json"],
    );
    git(&wt_c, &["commit", "-m", "uncheckpointed workstream commit"]);
    let sha_c = git(&wt_c, &["rev-parse", "HEAD"]);
    let doc_c: Value =
        serde_json::from_str(&fs::read_to_string(wt_c.join(".decapod/governance.json")).unwrap())
            .unwrap();
    let change_c = doc_c["change"]["id"].as_str().unwrap().to_string();

    // Negative control 1: merging unproven workstream C with --consolidate-workstreams must fail closed.
    let _ = git_raw(&wt_a, &["merge", "--no-commit", "--no-ff", &sha_c]);
    let unproven_err = failure_text(cli(
        &wt_a,
        ACTOR,
        Some(&repo.password),
        &[
            "govern",
            "artifacts",
            "reconcile-merge",
            "--consolidate-workstreams",
            "--primary",
            &change_a,
            "--absorbed",
            &change_c,
            "--reason",
            "Attempt to consolidate unproven branch",
        ],
    ));
    assert!(
        unproven_err.contains("GOVERNANCE_CONSOLIDATION_UNPROVEN_WORKSTREAM"),
        "{unproven_err}"
    );
    git(&wt_a, &["merge", "--abort"]);

    // Start real --no-ff merge of proven workstream B into primary A.
    let _ = git_raw(&wt_a, &["merge", "--no-commit", "--no-ff", &sha_b]);

    // Negative control 2: default reconcile-merge without --consolidate-workstreams still fails closed
    // and emits actionable consolidation guidance.
    let default_err = failure_text(cli(
        &wt_a,
        ACTOR,
        Some(&repo.password),
        &["govern", "artifacts", "reconcile-merge"],
    ));
    assert!(
        default_err.contains("GOVERNANCE_MERGE_AUTHORITY_CONFLICT"),
        "{default_err}"
    );
    assert!(
        default_err.contains("--consolidate-workstreams"),
        "{default_err}"
    );

    // Negative control 3: wrong --absorbed change ID fails closed.
    let mismatch_err = failure_text(cli(
        &wt_a,
        ACTOR,
        Some(&repo.password),
        &[
            "govern",
            "artifacts",
            "reconcile-merge",
            "--consolidate-workstreams",
            "--primary",
            &change_a,
            "--absorbed",
            "wrong_change_id",
            "--reason",
            "Wrong absorbed id",
        ],
    ));
    assert!(
        mismatch_err.contains("GOVERNANCE_CONSOLIDATION_IDENTITY_MISMATCH"),
        "{mismatch_err}"
    );

    // Negative control 4: blank --reason fails closed.
    let blank_reason_err = failure_text(cli(
        &wt_a,
        ACTOR,
        Some(&repo.password),
        &[
            "govern",
            "artifacts",
            "reconcile-merge",
            "--consolidate-workstreams",
            "--primary",
            &change_a,
            "--absorbed",
            &change_b,
            "--reason",
            "   ",
        ],
    ));
    assert!(
        blank_reason_err.contains("GOVERNANCE_CONSOLIDATION_REASON_REQUIRED"),
        "{blank_reason_err}"
    );

    // Positive E2E: explicit audited --consolidate-workstreams succeeds, preserves primary custody,
    // carries forward absorbed claims, records WorkstreamConsolidation audit entry, and passes verify-checkpoints.
    let consolidated = success_json(cli(
        &wt_a,
        ACTOR,
        Some(&repo.password),
        &[
            "govern",
            "artifacts",
            "reconcile-merge",
            "--consolidate-workstreams",
            "--primary",
            &change_a,
            "--absorbed",
            &change_b,
            "--reason",
            "Maintainer-authorized consolidation of proven workstreams A and B",
        ],
    ));
    assert_eq!(consolidated["change"]["id"], change_a);
    assert!(consolidated["claims"]["claim:primary-2830"].is_object());
    assert!(consolidated["claims"]["claim:absorbed-2830"].is_object());
    assert!(consolidated["sections"]["validation"].is_null());
    let records = consolidated["consolidations"]
        .as_array()
        .expect("consolidations audit array");
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0]["primary_change_id"], change_a);
    assert_eq!(records[0]["absorbed_change_id"], change_b);
    assert_eq!(records[0]["primary_head_commit"], sha_a);
    assert_eq!(records[0]["absorbed_head_commit"], sha_b);
    assert_eq!(
        records[0]["reason"],
        "Maintainer-authorized consolidation of proven workstreams A and B"
    );
    assert_eq!(
        records[0]["absorbed_checkpoint_ids"],
        json!(["ckpt-absorbed-1"])
    );

    // Stage merged files + reconciled governance, record checkpoint, commit merge, and verify-checkpoints.
    let _merge_sha = commit_checkpoint(
        &wt_a,
        &repo.password,
        "ckpt-consolidated-merge-2830",
        "Consolidated merge of workstream B into primary A",
    );
    let verify = success_json(cli(
        &wt_a,
        ACTOR,
        Some(&repo.password),
        &[
            "govern",
            "artifacts",
            "verify-checkpoints",
            "--base-branch",
            &master_sha,
            "--head-ref",
            "HEAD",
            "--target-base",
            "master",
            "--format",
            "json",
        ],
    ));
    assert_eq!(verify["history_proven"], true, "{verify:?}");
    assert_eq!(verify["findings"], json!([]), "{verify:?}");
    assert!(wt_a.join("src/primary.rs").is_file());
    assert!(wt_a.join("src/absorbed.rs").is_file());
}
