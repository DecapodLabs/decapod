use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

fn setup_repo_with_config(
    extra_toml: &str,
    disable_containers: bool,
) -> (TempDir, PathBuf, PathBuf) {
    let tmp = TempDir::new().expect("tempdir");
    let base_dir = tmp.path().join("repo");
    fs::create_dir_all(&base_dir).expect("mkdir repo");

    for args in [
        &["init", "-q", "-b", "master"][..],
        &["config", "user.email", "test@test.com"][..],
        &["config", "user.name", "Test"][..],
    ] {
        let status = Command::new("git")
            .args(args)
            .current_dir(&base_dir)
            .status()
            .expect("git setup");
        assert!(status.success(), "git {args:?} failed");
    }

    fs::write(base_dir.join("README.md"), "# test\n").expect("write readme");
    fs::write(base_dir.join("lib.rs"), "pub fn answer() -> u32 { 42 }\n").expect("write lib.rs");
    for args in [&["add", "."][..], &["commit", "-m", "init"][..]] {
        assert!(
            Command::new("git")
                .args(args)
                .current_dir(&base_dir)
                .status()
                .expect("git commit")
                .success()
        );
    }

    let init_out = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .args([
            "init",
            "--force",
            "--product-summary",
            "Test repository verifying container custody policy contradiction diagnostics.",
        ])
        .current_dir(&base_dir)
        .output()
        .expect("decapod init");
    assert!(
        init_out.status.success(),
        "decapod init failed: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );

    let cfg_path = base_dir.join(".decapod/config.toml");
    let mut cfg = fs::read_to_string(&cfg_path).expect("read config.toml");
    if disable_containers {
        cfg = cfg
            .replace("isolation = \"container\"", "isolation = \"worktree\"")
            .replace(
                "container_workspaces = true",
                "container_workspaces = false",
            );
    }
    cfg.push_str("\n[workspace]\nmin_free_bytes = 0\n");
    if !extra_toml.is_empty() {
        cfg.push('\n');
        cfg.push_str(extra_toml);
        cfg.push('\n');
    }
    fs::write(&cfg_path, cfg).expect("write config.toml");

    for args in [
        &["add", "-A"][..],
        &["commit", "-m", "configure policy"][..],
    ] {
        assert!(
            Command::new("git")
                .args(args)
                .current_dir(&base_dir)
                .status()
                .expect("git commit policy")
                .success()
        );
    }

    // Initialize canonical task datastore and claim a task so `decapod validate`
    // reaches `validate_git_isolation_gate` instead of failing on missing task custody.
    let add_out = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .args(["todo", "add", "Test #2671 container custody check"])
        .current_dir(&base_dir)
        .env("DECAPOD_AGENT_ID", "test-2671")
        .output()
        .expect("decapod todo add");
    assert!(
        add_out.status.success(),
        "todo add failed: {}",
        String::from_utf8_lossy(&add_out.stderr)
    );
    let add_json: serde_json::Value =
        serde_json::from_slice(&add_out.stdout).expect("todo add json");
    let task_id = add_json["id"].as_str().expect("todo id");
    let claim_out = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .args(["todo", "claim", "--id", task_id])
        .current_dir(&base_dir)
        .env("DECAPOD_AGENT_ID", "test-2671")
        .env("DECAPOD_AUTO_CONTAINER_ON_CLAIM", "0")
        .output()
        .expect("decapod todo claim");
    assert!(
        claim_out.status.success(),
        "todo claim failed: {}",
        String::from_utf8_lossy(&claim_out.stderr)
    );

    let ensure_out = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .args([
            "workspace",
            "ensure",
            "--branch",
            &format!("agent/test-2671/{task_id}-check"),
        ])
        .current_dir(&base_dir)
        .env("DECAPOD_AGENT_ID", "test-2671")
        .output()
        .expect("decapod workspace ensure");
    assert!(
        ensure_out.status.success(),
        "workspace ensure failed: {}",
        String::from_utf8_lossy(&ensure_out.stderr)
    );
    let ensure_json: serde_json::Value =
        serde_json::from_slice(&ensure_out.stdout).expect("workspace ensure json");
    let worktree_dir = PathBuf::from(
        ensure_json["worktree_path"]
            .as_str()
            .expect("worktree_path"),
    );

    (tmp, base_dir, worktree_dir)
}

fn run_validate(dir: &Path) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .args(["validate", "--format", "json"])
        .current_dir(dir)
        .env("DECAPOD_AGENT_ID", "test-2671")
        .env_remove("DECAPOD_CONTAINER")
        .output()
        .expect("decapod validate");
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), combined)
}

#[test]
fn container_isolation_without_db_backup_surfaces_contradiction_upfront() {
    let (_tmp, base_dir, worktree_dir) = setup_repo_with_config("", false);

    // 1. `decapod init --dry-run` surfaces the contradiction upfront.
    let init_dry = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .args(["init", "--dry-run"])
        .current_dir(&base_dir)
        .output()
        .expect("decapod init --dry-run");
    let init_stdout = String::from_utf8_lossy(&init_dry.stdout);
    assert!(
        init_stdout.contains("WORKSPACE_CONTAINER_SNAPSHOT_DENIED (POLICY_OPT_IN_DISABLED)"),
        "expected init --dry-run to surface container snapshot policy contradiction, got:\n{init_stdout}"
    );

    // 2. `decapod workspace status` surfaces `container_snapshot_blocker` upfront.
    let ws_out = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .args(["workspace", "status"])
        .current_dir(&worktree_dir)
        .env("DECAPOD_AGENT_ID", "test-2671")
        .env_remove("DECAPOD_CONTAINER")
        .output()
        .expect("decapod workspace status");
    assert!(
        ws_out.status.success(),
        "workspace status failed: {}",
        String::from_utf8_lossy(&ws_out.stderr)
    );
    let ws_json: serde_json::Value =
        serde_json::from_slice(&ws_out.stdout).expect("workspace status json");
    let snapshot_msg = ws_json["workspace"]["container_snapshot_blocker"]["message"]
        .as_str()
        .expect("workspace.container_snapshot_blocker.message must be populated");
    assert!(
        snapshot_msg.contains("WORKSPACE_CONTAINER_SNAPSHOT_DENIED (POLICY_OPT_IN_DISABLED)"),
        "unexpected blocker message: {snapshot_msg}"
    );

    // 3. Host `decapod validate` on a code change reports CONTAINER_CUSTODY_POLICY_CONTRADICTION
    //    instead of misclassifying as AUTOREMEDIABLE_VALIDATION_ERROR.
    fs::write(
        worktree_dir.join("lib.rs"),
        "pub fn answer() -> u32 { 43 }\n",
    )
    .expect("modify code file");
    let (_ok, output) = run_validate(&worktree_dir);
    assert!(
        output.contains("CONTAINER_CUSTODY_POLICY_CONTRADICTION"),
        "expected CONTAINER_CUSTODY_POLICY_CONTRADICTION in validate output:\n{output}"
    );
    assert!(
        output.contains("WORKSPACE_CONTAINER_SNAPSHOT_DENIED (POLICY_OPT_IN_DISABLED)"),
        "expected POLICY_OPT_IN_DISABLED detail in validate output:\n{output}"
    );
    assert!(
        !output.contains("AUTOREMEDIABLE_VALIDATION_ERROR"),
        "must not misclassify policy contradiction as AUTOREMEDIABLE_VALIDATION_ERROR:\n{output}"
    );
}

#[test]
fn container_isolation_with_narrow_db_backup_grant_allows_standard_remediation() {
    let (_tmp, _base_dir, worktree_dir) = setup_repo_with_config(
        "[governance.db_maintenance]\nenabled = true\nallowed = [\"db.backup\"]",
        false,
    );

    let ws_out = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .args(["workspace", "status"])
        .current_dir(&worktree_dir)
        .env("DECAPOD_AGENT_ID", "test-2671")
        .env_remove("DECAPOD_CONTAINER")
        .output()
        .expect("decapod workspace status");
    assert!(ws_out.status.success());
    let ws_json: serde_json::Value =
        serde_json::from_slice(&ws_out.stdout).expect("workspace status json");
    assert!(
        ws_json["workspace"]
            .get("container_snapshot_blocker")
            .is_none()
            || ws_json["workspace"]["container_snapshot_blocker"].is_null(),
        "narrow db.backup grant must clear container_snapshot_blocker, got: {ws_json}"
    );

    fs::write(
        worktree_dir.join("lib.rs"),
        "pub fn answer() -> u32 { 43 }\n",
    )
    .expect("modify code file");
    let (_ok, output) = run_validate(&worktree_dir);
    assert!(
        !output.contains("CONTAINER_CUSTODY_POLICY_CONTRADICTION"),
        "must not report policy contradiction when db.backup is granted:\n{output}"
    );
    assert!(
        output.contains("container_workspace_required"),
        "expected standard container_workspace_required gate:\n{output}"
    );
}

#[test]
fn container_isolation_with_non_backup_allowlist_surfaces_capability_not_allowlisted() {
    let (_tmp, _base_dir, worktree_dir) = setup_repo_with_config(
        "[governance.db_maintenance]\nenabled = true\nallowed = [\"db.inspect\"]",
        false,
    );

    let ws_out = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .args(["workspace", "status"])
        .current_dir(&worktree_dir)
        .env("DECAPOD_AGENT_ID", "test-2671")
        .env_remove("DECAPOD_CONTAINER")
        .output()
        .expect("decapod workspace status");
    assert!(ws_out.status.success());
    let ws_json: serde_json::Value =
        serde_json::from_slice(&ws_out.stdout).expect("workspace status json");
    let snapshot_msg = ws_json["workspace"]["container_snapshot_blocker"]["message"]
        .as_str()
        .expect("workspace.container_snapshot_blocker.message must be populated");
    assert!(
        snapshot_msg.contains("CAPABILITY_NOT_ALLOWLISTED"),
        "expected CAPABILITY_NOT_ALLOWLISTED, got: {snapshot_msg}"
    );
}

#[test]
fn worktree_isolation_without_db_backup_reports_no_contradiction() {
    let (_tmp, _base_dir, worktree_dir) = setup_repo_with_config("", true);

    let ws_out = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .args(["workspace", "status"])
        .current_dir(&worktree_dir)
        .env("DECAPOD_AGENT_ID", "test-2671")
        .env_remove("DECAPOD_CONTAINER")
        .output()
        .expect("decapod workspace status");
    assert!(ws_out.status.success());
    let ws_json: serde_json::Value =
        serde_json::from_slice(&ws_out.stdout).expect("workspace status json");
    assert!(
        ws_json["workspace"]
            .get("container_snapshot_blocker")
            .is_none()
            || ws_json["workspace"]["container_snapshot_blocker"].is_null(),
        "worktree isolation must not emit container_snapshot_blocker, got: {ws_json}"
    );
}
