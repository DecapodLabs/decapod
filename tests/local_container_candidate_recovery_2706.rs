use decapod::core::todo::{
    CONTAINER_CANDIDATE_CUSTODY_FILENAME, check_authoring, verify_host_live_claim_for_candidate,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?} failed in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn git_value(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn setup_claimed_local_repo_without_db_backup() -> (TempDir, PathBuf, PathBuf, String, String) {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path().join("repo");
    fs::create_dir_all(&repo).expect("mkdir repo");

    git(&repo, &["init", "-q", "-b", "master"]);
    git(&repo, &["config", "user.email", "test@test.com"]);
    git(&repo, &["config", "user.name", "Test"]);
    fs::write(repo.join("README.md"), "# test\n").expect("write readme");
    fs::write(repo.join("lib.rs"), "pub fn answer() -> u32 { 42 }\n").expect("write lib.rs");
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "init"]);

    let init_out = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .args([
            "init",
            "--force",
            "--product-summary",
            "Test repository verifying local container candidate recovery (#2706).",
        ])
        .current_dir(&repo)
        .output()
        .expect("decapod init");
    assert!(
        init_out.status.success(),
        "decapod init failed: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );

    // Keep container isolation enabled and DO NOT grant db.backup.
    let cfg_path = repo.join(".decapod/config.toml");
    let mut cfg = fs::read_to_string(&cfg_path).expect("read config.toml");
    cfg.push_str("\n[workspace]\nmin_free_bytes = 0\n");
    fs::write(&cfg_path, cfg).expect("write config.toml");
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-m", "configure local container policy"]);

    let add_out = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .args([
            "todo",
            "add",
            "Test #2706 local container candidate recovery",
        ])
        .current_dir(&repo)
        .env("DECAPOD_AGENT_ID", "agent-2706")
        .output()
        .expect("todo add");
    assert!(
        add_out.status.success(),
        "todo add failed: {}",
        String::from_utf8_lossy(&add_out.stderr)
    );
    let add_json: serde_json::Value =
        serde_json::from_slice(&add_out.stdout).expect("todo add json");
    let task_id = add_json["id"].as_str().expect("todo id").to_string();

    let claim_out = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .args(["todo", "claim", "--id", &task_id])
        .current_dir(&repo)
        .env("DECAPOD_AGENT_ID", "agent-2706")
        .env("DECAPOD_AUTO_CONTAINER_ON_CLAIM", "0")
        .output()
        .expect("todo claim");
    assert!(
        claim_out.status.success(),
        "todo claim failed: {}",
        String::from_utf8_lossy(&claim_out.stderr)
    );

    let branch = format!("agent/agent-2706/{task_id}-recovery");
    let ensure_out = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .args(["workspace", "ensure", "--branch", &branch])
        .current_dir(&repo)
        .env("DECAPOD_AGENT_ID", "agent-2706")
        .output()
        .expect("workspace ensure");
    assert!(
        ensure_out.status.success(),
        "workspace ensure failed: {}",
        String::from_utf8_lossy(&ensure_out.stderr)
    );
    let ensure_json: serde_json::Value =
        serde_json::from_slice(&ensure_out.stdout).expect("workspace ensure json");
    let worktree = PathBuf::from(
        ensure_json["worktree_path"]
            .as_str()
            .expect("worktree_path"),
    );

    // Commit a distinct candidate tip on the claimed task branch.
    fs::write(worktree.join("lib.rs"), "pub fn answer() -> u32 { 43 }\n").expect("edit lib.rs");
    git(&worktree, &["add", "lib.rs"]);
    git(&worktree, &["commit", "-m", "candidate tip"]);

    (tmp, repo, worktree, task_id, branch)
}

#[test]
fn local_container_candidate_clone_admits_matching_claim_and_denies_mismatches() {
    let (_tmp, repo, worktree, task_id, branch) = setup_claimed_local_repo_without_db_backup();
    let base_commit = git_value(&repo, &["rev-parse", "HEAD"]);
    let candidate_sha = git_value(&worktree, &["rev-parse", "HEAD"]);
    assert_ne!(
        base_commit, candidate_sha,
        "candidate tip must be distinct from base"
    );

    // Simulate a disposable standalone container clone under .decapod/workspaces/
    let clone_dir = repo.join(".decapod/workspaces/container-clone-2706");
    git(
        &repo,
        &[
            "clone",
            "--no-local",
            repo.to_str().unwrap(),
            clone_dir.to_str().unwrap(),
        ],
    );
    git(
        &clone_dir,
        &[
            "fetch",
            "--no-tags",
            repo.to_str().unwrap(),
            &format!("refs/heads/{branch}"),
        ],
    );
    git(&clone_dir, &["checkout", "-B", &branch, "FETCH_HEAD"]);
    assert_eq!(git_value(&clone_dir, &["rev-parse", "HEAD"]), candidate_sha);

    let store_root = repo.join(".decapod/data");

    // 1. Without host container custody attestation, standalone clone is strictly denied.
    let unverified = check_authoring(&store_root, &clone_dir, "agent-2706", false);
    assert!(
        unverified.is_err(),
        "standalone clone without host custody attestation must fail closed"
    );
    assert!(
        unverified
            .unwrap_err()
            .to_string()
            .contains("AUTHORING_CHECKOUT_UNVERIFIED")
    );

    // 2. Host live-claim check strictly denies mismatched actor and mismatched branch.
    assert!(
        verify_host_live_claim_for_candidate(
            &repo,
            &clone_dir,
            "impostor-agent",
            &task_id,
            &branch,
            &candidate_sha,
            &base_commit,
        )
        .is_err(),
        "mismatched actor must be denied on host"
    );
    assert!(
        verify_host_live_claim_for_candidate(
            &repo,
            &clone_dir,
            "agent-2706",
            &task_id,
            &format!("agent/agent-2706/{task_id}-wrong-branch"),
            &candidate_sha,
            &base_commit,
        )
        .is_err(),
        "mismatched branch must be denied on host"
    );

    // 3. Matching actor, branch, task, and candidate SHA produces verifiable host custody.
    let custody = verify_host_live_claim_for_candidate(
        &repo,
        &clone_dir,
        "agent-2706",
        &task_id,
        &branch,
        &candidate_sha,
        &base_commit,
    )
    .expect("matching live claim must succeed");

    // Write the read-only host custody file into <repo>/.git/ (simulating the :ro policy_view mount).
    let custody_path = repo.join(".git").join(CONTAINER_CANDIDATE_CUSTODY_FILENAME);
    fs::write(&custody_path, serde_json::to_vec_pretty(&custody).unwrap())
        .expect("write custody attestation");

    // 4. Outside container runtime (DECAPOD_CONTAINER unset), standalone clone is STILL denied.
    //    Inside container runtime (DECAPOD_CONTAINER=1), matching actor/branch/SHA passes!
    let ws_status_host = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .args(["workspace", "status"])
        .current_dir(&clone_dir)
        .env("DECAPOD_AGENT_ID", "agent-2706")
        .env_remove("DECAPOD_CONTAINER")
        .output()
        .expect("workspace status on host");
    let ws_host_json: serde_json::Value =
        serde_json::from_slice(&ws_status_host.stdout).expect("host status json");
    assert_eq!(
        ws_host_json["workspace"]["can_work"], false,
        "standalone clone outside container must remain blocked: {ws_host_json}"
    );

    let ws_status_container = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .args(["workspace", "status"])
        .current_dir(&clone_dir)
        .env("DECAPOD_AGENT_ID", "agent-2706")
        .env("DECAPOD_CONTAINER", "1")
        .output()
        .expect("workspace status in container");
    assert!(ws_status_container.status.success());
    let ws_container_json: serde_json::Value =
        serde_json::from_slice(&ws_status_container.stdout).expect("container status json");
    assert_eq!(
        ws_container_json["workspace"]["can_work"], true,
        "verified container candidate clone must pass custody verification: {ws_container_json}"
    );

    // 5. Inside container runtime, mismatched actor is strictly denied.
    let ws_wrong_actor = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .args(["workspace", "status"])
        .current_dir(&clone_dir)
        .env("DECAPOD_AGENT_ID", "impostor-agent")
        .env("DECAPOD_CONTAINER", "1")
        .output()
        .expect("workspace status wrong actor");
    let ws_wrong_actor_json: serde_json::Value =
        serde_json::from_slice(&ws_wrong_actor.stdout).expect("wrong actor status json");
    assert_eq!(
        ws_wrong_actor_json["workspace"]["can_work"], false,
        "mismatched actor inside container must be denied: {ws_wrong_actor_json}"
    );

    // 6. Inside container runtime, mismatched SHA (advancing HEAD) is strictly denied.
    fs::write(clone_dir.join("lib.rs"), "pub fn answer() -> u32 { 99 }\n").expect("tamper lib.rs");
    git(&clone_dir, &["add", "lib.rs"]);
    git(&clone_dir, &["commit", "-m", "unattested commit"]);
    let ws_wrong_sha = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .args(["workspace", "status"])
        .current_dir(&clone_dir)
        .env("DECAPOD_AGENT_ID", "agent-2706")
        .env("DECAPOD_CONTAINER", "1")
        .output()
        .expect("workspace status wrong sha");
    let ws_wrong_sha_json: serde_json::Value =
        serde_json::from_slice(&ws_wrong_sha.stdout).expect("wrong sha status json");
    assert_eq!(
        ws_wrong_sha_json["workspace"]["can_work"], false,
        "mismatched SHA inside container must be denied: {ws_wrong_sha_json}"
    );

    let _ = fs::remove_file(&custody_path);
}
