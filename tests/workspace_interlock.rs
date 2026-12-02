use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

fn resolve_decapod_bin() -> PathBuf {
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
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        let path = parent.join("decapod");
        if path.exists() {
            return path;
        }
    }
    PathBuf::from(cargo_bin)
}

fn worktree_fixture_tools() -> TempDir {
    let tools = TempDir::new().expect("fixture tool directory");
    #[cfg(unix)]
    {
        // Worktree custody uses real Git without initializing ambient Podman
        // storage in the test runner's disposable home.
        let search = std::env::var_os("PATH").expect("test tool search path");
        for name in [
            "git", "sh", "bash", "env", "cat", "dirname", "basename", "date", "mkdir", "rm",
            "mktemp", "chmod", "head", "tail", "grep", "sed", "cut", "tr", "wc", "sort", "uname",
        ] {
            if let Some(source) = std::env::split_paths(&search)
                .map(|dir| dir.join(name))
                .find(|candidate| candidate.is_file())
            {
                std::os::unix::fs::symlink(source, tools.path().join(name))
                    .expect("link the fixture tool");
            }
        }
    }
    tools
}

fn worktree_fixture_command(binary: &Path, tools: &TempDir) -> Command {
    let mut command = Command::new(binary);
    if cfg!(unix) {
        command.env("PATH", tools.path());
    }
    command
}

#[test]
fn workspace_ensure_preserves_dirty_protected_branch_and_isolates_committed_base() {
    let tmp = TempDir::new().expect("tempdir");
    let dir = tmp.path();
    let tools = worktree_fixture_tools();
    let decapod = resolve_decapod_bin();

    Command::new("git")
        .args(["init", "-q"])
        .current_dir(dir)
        .status()
        .expect("git init");
    Command::new("git")
        .args(["config", "user.email", "test@test.com"])
        .current_dir(dir)
        .status()
        .expect("git config email");
    Command::new("git")
        .args(["config", "user.name", "Test"])
        .current_dir(dir)
        .status()
        .expect("git config name");

    std::fs::write(dir.join("README.md"), "# test\n").expect("write readme");
    Command::new("git")
        .args(["add", "."])
        .current_dir(dir)
        .status()
        .expect("git add");
    Command::new("git")
        .args(["commit", "-m", "init"])
        .current_dir(dir)
        .status()
        .expect("git commit");

    // This fixture verifies Git worktree isolation. Container lifecycle has
    // dedicated tests and must not create rootless storage inside this fixture.
    let init_out = worktree_fixture_command(&decapod, &tools)
        .env("DECAPOD_AGENT_ID", "interlock-agent")
        .args([
            "init",
            "--force",
            "--no-container-workspaces",
            "--isolation-mode",
            "worktree",
        ])
        .current_dir(dir)
        .output()
        .expect("decapod init");
    assert!(init_out.status.success(), "init failed");
    let committed_readme =
        std::fs::read_to_string(dir.join("README.md")).expect("read committed readme");
    assert!(committed_readme.starts_with("# test\n"));

    // The isolated workspace starts from the committed initialized project, never
    // from uncommitted root configuration or source bytes.
    assert!(
        Command::new("git")
            .args(["add", "."])
            .current_dir(dir)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["commit", "-m", "initialize governed project"])
            .current_dir(dir)
            .status()
            .unwrap()
            .success()
    );

    // Dirty the protected branch checkout.
    std::fs::write(dir.join("README.md"), "# changed\n").expect("mutate readme");

    let out = worktree_fixture_command(&decapod, &tools)
        .env("DECAPOD_AGENT_ID", "interlock-agent")
        .args(["workspace", "ensure"])
        .current_dir(dir)
        .output()
        .expect("workspace ensure");

    assert!(
        out.status.success(),
        "workspace ensure should return success status with JSON response: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout_str = String::from_utf8_lossy(&out.stdout);
    let val: serde_json::Value = serde_json::from_str(&stdout_str).expect("parse JSON");
    assert_eq!(val["status"], "ok");
    assert!(val["can_work"].as_bool().unwrap());
    assert!(val["blockers"].as_array().unwrap().is_empty());
    if cfg!(unix) {
        assert_eq!(val["docker_available"], false);
    }
    assert_eq!(
        std::fs::read_to_string(dir.join("README.md")).unwrap(),
        "# changed\n"
    );
    let workspace = PathBuf::from(val["worktree_path"].as_str().unwrap());
    assert_ne!(workspace, dir);
    assert_eq!(
        std::fs::read_to_string(workspace.join("README.md")).unwrap(),
        committed_readme
    );
    assert_eq!(
        val["root_isolation"]["strategy"],
        "committed_base_only_preserve_source"
    );
}

#[test]
fn nested_commands_keep_the_checkout_authoring_boundary() {
    let directory = TempDir::new().expect("fixture directory");
    let tools = worktree_fixture_tools();
    let repository = directory.path();
    let app = repository.join("app");
    std::fs::create_dir(&app).expect("tracked fixture child");
    std::fs::write(app.join("state.txt"), "fixture\n").expect("fixture content");

    let git = |directory: &Path, args: &[&str]| {
        let output = Command::new("git")
            .args(args)
            .current_dir(directory)
            .output()
            .expect("fixture git command");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(repository, &["init", "-q", "-b", "main"]);
    git(
        repository,
        &["config", "user.name", "Managed Checkout Fixture"],
    );
    git(
        repository,
        &["config", "user.email", "test@example.invalid"],
    );
    git(repository, &["add", "app/state.txt"]);
    git(repository, &["commit", "-qm", "Initialize fixture"]);

    let decapod = resolve_decapod_bin();
    let run = |directory: &Path, actor: &str, args: &[&str]| {
        worktree_fixture_command(&decapod, &tools)
            .env_remove("DECAPOD_VALIDATE_SKIP_GIT_GATES")
            .env("DECAPOD_AGENT_ID", actor)
            .current_dir(directory)
            .args(args)
            .output()
            .expect("fixture Decapod command")
    };
    let owner = "fixture-nested-owner";
    let init = run(
        repository,
        owner,
        &[
            "init",
            "--backend",
            "local",
            "--proof",
            "--all",
            "--no-ci",
            "--no-container-workspaces",
            "--isolation-mode",
            "worktree",
            "--product-name",
            "Managed checkout fixture",
            "--product-summary",
            "Verify authoring custody in a tracked child directory",
            "--architecture-direction",
            "application",
            "--product-type",
            "application",
            "--done-criteria",
            "Only the registered task owner can orient",
            "--primary-language",
            "text",
        ],
    );
    assert!(
        init.status.success(),
        "{}",
        String::from_utf8_lossy(&init.stderr)
    );
    git(repository, &["add", "."]);
    git(
        repository,
        &["commit", "-qm", "Record generated instruction contract"],
    );

    let add = run(
        repository,
        owner,
        &[
            "todo",
            "add",
            "Verify the fixture workspace",
            "--format",
            "json",
        ],
    );
    assert!(
        add.status.success(),
        "{}",
        String::from_utf8_lossy(&add.stderr)
    );
    let task: serde_json::Value = serde_json::from_slice(&add.stdout).expect("task receipt");
    let task_id = task["id"].as_str().expect("task ID");
    let claim = run(repository, owner, &["todo", "claim", "--id", task_id]);
    assert!(
        claim.status.success(),
        "{}",
        String::from_utf8_lossy(&claim.stderr)
    );
    let branch = format!("agent/{owner}/{task_id}-nested");
    let ensured = run(
        repository,
        owner,
        &["workspace", "ensure", "--branch", &branch],
    );
    assert!(
        ensured.status.success(),
        "{}",
        String::from_utf8_lossy(&ensured.stderr)
    );
    let workspace: serde_json::Value =
        serde_json::from_slice(&ensured.stdout).expect("workspace receipt");
    assert_eq!(workspace["can_work"], true);
    if cfg!(unix) {
        assert_eq!(workspace["docker_available"], false);
    }
    let workspace = PathBuf::from(workspace["worktree_path"].as_str().expect("worktree path"));
    let child = workspace.join("app");
    let orientation = ["infer", "orientation", "--task-id", task_id];
    for directory in [&workspace, &child] {
        let output = run(directory, owner, &orientation);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let result: serde_json::Value =
            serde_json::from_slice(&output.stdout).expect("orientation");
        assert_eq!(result["task_id"], task_id);
    }
    let rpc = run(
        &child,
        owner,
        &["rpc", "--op", "specs.refresh", "--params", "{}"],
    );
    assert!(
        rpc.status.success(),
        "{}",
        String::from_utf8_lossy(&rpc.stderr)
    );
    let rpc: serde_json::Value = serde_json::from_slice(&rpc.stdout).expect("RPC receipt");
    assert_eq!(rpc["success"], true, "{rpc}");

    let wrong_owner = run(&child, "fixture-other-owner", &orientation);
    assert!(!wrong_owner.status.success());
    assert!(String::from_utf8_lossy(&wrong_owner.stderr).contains("AUTHORING_CUSTODY_STALE"));
    assert!(!run(&app, owner, &orientation).status.success());

    let separate = child.join("other-repository");
    std::fs::create_dir(&separate).expect("separate repository");
    git(&separate, &["init", "-q", "-b", "main"]);
    assert!(!run(&separate, owner, &orientation).status.success());
}
