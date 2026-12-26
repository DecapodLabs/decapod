use decapod::core::todo;
use regex::Regex;
use std::collections::HashSet;
#[path = "support/cli_bin.rs"]
mod cli_bin;
pub use cli_bin::{contract_fixture, resolve_decapod_bin};

fn run_decapod(args: &[&str]) -> String {
    let fixture = contract_fixture();
    let initialized = std::process::Command::new(resolve_decapod_bin())
        .current_dir(fixture.path())
        .env("XDG_CONFIG_HOME", fixture.path().join(".config"))
        .env("DECAPOD_GROUP_BROKER_IDLE_SECS", "1")
        .env_remove("DECAPOD_SESSION_PASSWORD")
        .args(["init", "--force"])
        .output()
        .expect("initialize private contract fixture");
    assert!(
        initialized.status.success(),
        "fixture init failed: {initialized:?}"
    );
    let output = std::process::Command::new(resolve_decapod_bin())
        .current_dir(fixture.path())
        .env("XDG_CONFIG_HOME", fixture.path().join(".config"))
        .env("DECAPOD_GROUP_BROKER_IDLE_SECS", "1")
        .env_remove("DECAPOD_SESSION_PASSWORD")
        .args(args)
        .env("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1")
        .output()
        .expect("failed to execute decapod");
    assert!(
        output.status.success(),
        "decapod {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).to_string()
}

#[test]
fn todo_help_schema_and_docs_stay_in_sync() {
    let expected = [
        "add",
        "list",
        "get",
        "done",
        "archive",
        "comment",
        "edit",
        "claim",
        "delegate",
        "release",
        "rebuild",
        "categories",
        "register-agent",
        "ownerships",
        "heartbeat",
        "presence",
        "worker-run",
        "handoff",
        "add-owner",
        "remove-owner",
        "list-owners",
        "register-expertise",
        "expertise",
    ];

    let help = run_decapod(&["todo", "--help"]);
    for command in &expected {
        let re = Regex::new(&format!(r"(?m)^\s+{}\s+", regex::escape(command)))
            .expect("valid help regex");
        assert!(re.is_match(&help), "todo --help missing command: {command}");
    }

    let schema = todo::schema();
    let schema_cmds: HashSet<String> = schema["commands"]
        .as_array()
        .expect("commands array")
        .iter()
        .filter_map(|item| {
            item.get("name")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        })
        .collect();

    for command in &expected {
        assert!(
            schema_cmds.contains(*command),
            "todo schema missing command: {command}"
        );
    }
}

#[test]
fn container_help_schema_and_docs_stay_in_sync() {
    let help = run_decapod(&["auto", "container", "run", "--help"]);
    for flag in [
        "--agent",
        "--cmd",
        "--task-id",
        "--push",
        "--pr",
        "--pr-base",
        "--pr-title",
        "--pr-body",
        "--cgroup-parent",
        "--keep-worktree",
        "--inherit-env",
        "--local-only",
    ] {
        assert!(
            help.contains(flag),
            "container run --help missing flag: {flag}"
        );
    }

    let schema_out = run_decapod(&[
        "data",
        "schema",
        "--subsystem",
        "container",
        "--deterministic",
    ]);
    for field in [
        "\"task_id\"",
        "\"pr\"",
        "\"pr_base\"",
        "\"pr_title\"",
        "\"pr_body\"",
        "\"cgroup_parent\"",
        "\"cgroup_parent_env\"",
        "\"keep_worktree\"",
        "\"inherit_env\"",
        "\"local_only\"",
        "\"dockerfile_template\"",
        "\"extra_packages_env\"",
    ] {
        assert!(
            schema_out.contains(field),
            "container schema missing field: {field}"
        );
    }
}

#[cfg(unix)]
#[test]
fn contract_fixture_is_private_at_creation() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = contract_fixture();
    assert_eq!(
        std::fs::metadata(fixture.path())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
}
// The required CLI target must execute these real-terminal setup regressions.
#[cfg(unix)]
mod terminal_onboarding {
    use std::fs::{self, File};
    use std::io::{self, Read, Write};
    use std::os::fd::{AsRawFd, FromRawFd, RawFd};
    use std::os::unix::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, ExitStatus, Stdio};
    use std::time::{Duration, Instant};

    fn binary() -> PathBuf {
        let cargo = PathBuf::from(env!("CARGO_BIN_EXE_decapod"));
        if let Ok(path) = cargo.canonicalize() {
            return path;
        }
        if let Ok(runfiles) = std::env::var("RUNFILES_DIR") {
            let path = Path::new(&runfiles).join("_main/decapod");
            if path.exists() {
                return path;
            }
        }
        std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join("decapod")
    }

    fn terminal_pair() -> (File, File) {
        let (mut master, mut slave) = (-1, -1);
        let mut size = libc::winsize {
            ws_row: 30,
            ws_col: 80,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        assert_eq!(
            unsafe {
                libc::openpty(
                    &mut master,
                    &mut slave,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::addr_of_mut!(size),
                )
            },
            0
        );
        let master = unsafe { File::from_raw_fd(master) };
        let slave = unsafe { File::from_raw_fd(slave) };
        (master, slave)
    }

    struct SetupTerminal {
        child: Child,
        master: File,
        slave: File,
        original_flags: libc::tcflag_t,
        output: String,
        _home: tempfile::TempDir,
    }

    fn terminal_settings(fd: RawFd) -> io::Result<libc::termios> {
        let mut settings = unsafe { std::mem::zeroed() };
        if unsafe { libc::tcgetattr(fd, &mut settings) } == 0 {
            Ok(settings)
        } else {
            Err(io::Error::last_os_error())
        }
    }

    impl SetupTerminal {
        fn start(directory: &Path, args: &[&str]) -> Self {
            Self::start_with_env(directory, args, &[])
        }

        fn start_with_env(directory: &Path, args: &[&str], environment: &[(&str, &str)]) -> Self {
            Self::start_in_session(directory, args, environment, true)
        }

        fn start_in_session(
            directory: &Path,
            args: &[&str],
            environment: &[(&str, &str)],
            attach_controlling_terminal: bool,
        ) -> Self {
            let (master, slave) = terminal_pair();
            let termios = terminal_settings(slave.as_raw_fd()).unwrap();
            let flags = unsafe { libc::fcntl(master.as_raw_fd(), libc::F_GETFL) };
            assert_ne!(
                unsafe { libc::fcntl(master.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) },
                -1
            );
            let home = tempfile::tempdir().unwrap();
            let mut command = Command::new(binary());
            command
                .args(args)
                .current_dir(directory)
                .env_clear()
                .env("PATH", std::env::var_os("PATH").unwrap_or_default())
                .env("HOME", home.path())
                .env("TERM", "xterm-256color")
                .env("NO_COLOR", "1")
                .envs(environment.iter().copied())
                .stdin(Stdio::from(slave.try_clone().unwrap()))
                .stdout(Stdio::from(slave.try_clone().unwrap()))
                .stderr(Stdio::from(slave.try_clone().unwrap()));
            unsafe {
                command.pre_exec(move || {
                    if libc::setsid() < 0 {
                        return Err(io::Error::last_os_error());
                    }
                    if attach_controlling_terminal && libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                        return Err(io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            Self {
                child: command.spawn().unwrap(),
                master,
                slave,
                original_flags: termios.c_lflag,
                output: String::new(),
                _home: home,
            }
        }

        fn pump(&mut self) {
            let mut bytes = [0; 16384];
            loop {
                match self.master.read(&mut bytes) {
                    Ok(0) => break,
                    Ok(count) => self
                        .output
                        .push_str(&String::from_utf8_lossy(&bytes[..count])),
                    Err(error)
                        if error.kind() == io::ErrorKind::WouldBlock
                            || error.raw_os_error() == Some(libc::EIO) =>
                    {
                        break;
                    }
                    Err(error) => panic!("PTY read: {error}"),
                }
            }
        }

        fn expect(&mut self, text: &str) {
            let start = self.output.len();
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                self.pump();
                if self.output[start..].contains(text) {
                    return;
                }
                assert!(
                    self.child.try_wait().unwrap().is_none(),
                    "setup exited waiting for {text:?}: {}",
                    self.output
                );
                assert!(
                    Instant::now() < deadline,
                    "setup stalled waiting for {text:?}: {}",
                    self.output
                );
                std::thread::sleep(Duration::from_millis(15));
            }
        }

        fn send(&mut self, input: &str) {
            self.master.write_all(input.as_bytes()).unwrap();
        }

        fn finish(&mut self) -> ExitStatus {
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                self.pump();
                if let Some(status) = self.child.try_wait().unwrap() {
                    self.pump();
                    let settings = terminal_settings(self.slave.as_raw_fd());
                    #[cfg(target_os = "macos")]
                    let settings = settings.or_else(|error| {
                        // The session leader's exit can revoke the slave on macOS.
                        // The master still exposes the terminal mode it left behind.
                        if error.raw_os_error() == Some(libc::ENOTTY) {
                            terminal_settings(self.master.as_raw_fd())
                        } else {
                            Err(error)
                        }
                    });
                    let termios = settings.expect("read terminal mode after setup exits");
                    assert_eq!(
                        termios.c_lflag & (libc::ICANON | libc::ECHO),
                        self.original_flags & (libc::ICANON | libc::ECHO),
                        "terminal mode leaked"
                    );
                    return status;
                }
                assert!(
                    Instant::now() < deadline,
                    "setup failed to terminate: {}",
                    self.output
                );
                std::thread::sleep(Duration::from_millis(15));
            }
        }

        fn recommended(&mut self) {
            self.expect("What are you building?");
            self.send("A quiet place to plan good work.\n");
            self.expect("How would you like to set up?");
            self.send("\r");
            self.expect("Ready when you are");
        }
    }

    impl Drop for SetupTerminal {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    #[test]
    fn recommended_setup_has_three_decisions_and_an_agent_handoff() {
        let project = tempfile::tempdir().unwrap();
        let mut terminal = SetupTerminal::start(project.path(), &["init", "--dir", "."]);
        terminal.recommended();
        assert!(!terminal.output.contains("Define the user-visible outcome"));
        assert!(
            !terminal
                .output
                .contains("Architecture is not established by repository shape")
        );
        assert!(
            !project.path().join(".git").exists(),
            "Git changed before review"
        );
        assert!(
            !project.path().join(".decapod").exists(),
            "governance changed before review"
        );
        terminal.send("\r");
        assert!(terminal.finish().success(), "{}", terminal.output);
        assert!(
            terminal
                .output
                .contains("Your project is ready for your agent.")
        );
        assert!(
            terminal.output.contains("Required validation has not run")
                || terminal.output.contains("does not run validation")
        );
        assert!(
            !terminal.output.contains("\x1b[1;36m"),
            "NO_COLOR was ignored"
        );
        assert!(!terminal.output.contains("DEBUG:"));
        let config = fs::read_to_string(project.path().join(".decapod/config.toml")).unwrap();
        assert!(config.contains("A quiet place to plan good work."));
        assert!(config.contains("backend = \"local\""));
        assert!(!project.path().join(".decapod/data/decapod.db").exists());
        assert!(project.path().join("AGENTS.md").exists());
    }

    #[test]
    fn edit_then_cancel_leaves_a_new_project_uncreated() {
        let root = tempfile::tempdir().unwrap();
        let mut terminal = SetupTerminal::start(root.path(), &["init"]);
        terminal.expect("Where would you like to begin?");
        terminal.send("Create a project\r");
        terminal.expect("Project directory");
        terminal.send("new-project\n");
        terminal.recommended();
        terminal.send("Edit choices\r");
        terminal.expect("Make it yours");
        terminal.send("Workspace\r");
        terminal.expect("Where should agent work run?");
        terminal.send("Git worktrees\r");
        terminal.expect("Make it yours");
        terminal.send("\r");
        terminal.expect("Ready when you are");
        terminal.send("Cancel\r");
        assert!(terminal.finish().success(), "{}", terminal.output);
        assert!(!root.path().join("new-project").exists());
        assert!(!root.path().join(".git").exists());
        assert!(terminal.output.contains("No setup changes were applied."));
    }

    #[test]
    fn cloud_review_can_cancel_without_creating_state_or_contacting_the_service() {
        let project = tempfile::tempdir().unwrap();
        let service = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        service.set_nonblocking(true).unwrap();
        let origin = format!("http://{}", service.local_addr().unwrap());
        let mut terminal = SetupTerminal::start_with_env(
            project.path(),
            &["init", "--dir", ".", "--backend", "cloud"],
            &[
                ("DECAPOD_TEST_MODE", "1"),
                ("DECAPOD_CLOUD_TEST_ORIGIN", &origin),
            ],
        );
        terminal.recommended();
        assert!(
            terminal
                .output
                .contains("service confirms repository access")
        );
        assert!(!terminal.output.contains("Cloud seats"));
        assert!(!terminal.output.contains("USD"));
        terminal.send("Cancel\r");
        assert!(terminal.finish().success(), "{}", terminal.output);
        assert!(!project.path().join(".git").exists());
        assert!(!project.path().join(".decapod").exists());
        assert!(
            matches!(service.accept(), Err(error) if error.kind() == io::ErrorKind::WouldBlock)
        );
    }

    #[test]
    fn lone_escape_cancels_without_hanging_or_leaking_raw_mode() {
        let project = tempfile::tempdir().unwrap();
        for attach_controlling_terminal in [true, false] {
            let mut terminal = SetupTerminal::start_in_session(
                project.path(),
                &["init", "--dir", "."],
                &[],
                attach_controlling_terminal,
            );
            terminal.expect("What are you building?");
            terminal.send("\n");
            // The question is printed before the selector switches to raw input.
            terminal.expect("1. Recommended");
            let mode = terminal_settings(terminal.slave.as_raw_fd()).unwrap();
            assert_eq!(
                mode.c_lflag & (libc::ICANON | libc::ECHO),
                0,
                "selector did not enter raw mode (controlling terminal attached: {attach_controlling_terminal})"
            );
            terminal.send("\x1b[B");
            terminal.expect("› Darkmatter");
            terminal.send("\x1b[B");
            terminal.expect("› Customize");
            terminal.send("\x1b");
            assert!(!terminal.finish().success());
            assert!(terminal.output.contains("Setup cancelled"));
            assert!(!project.path().join(".decapod").exists());
            assert!(!project.path().join(".git").exists());
        }
    }

    #[test]
    fn preview_creates_neither_git_nor_governance_state() {
        let project = tempfile::tempdir().unwrap();
        let mut terminal =
            SetupTerminal::start(project.path(), &["init", "--dir", ".", "--dry-run"]);
        terminal.recommended();
        terminal.send("\r");
        assert!(terminal.finish().success(), "{}", terminal.output);
        assert!(terminal.output.contains("Preview complete."));
        assert_eq!(
            fs::read_dir(project.path()).unwrap().count(),
            0,
            "preview wrote project state"
        );
    }

    #[test]
    fn redirected_output_never_waits_for_terminal_setup_input() {
        let project = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let (_master, slave) = terminal_pair();
        let mut child = Command::new(binary())
            .args(["init", "--dir", ".", "--dry-run"])
            .current_dir(project.path())
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", home.path())
            .env("TERM", "xterm-256color")
            .stdin(Stdio::from(slave))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        while child.try_wait().unwrap().is_none() {
            if Instant::now() >= deadline {
                let _ = child.kill();
                let output = child.wait_with_output().unwrap();
                panic!(
                    "redirected output opened an interactive prompt: {}",
                    String::from_utf8_lossy(&output.stdout)
                );
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(!stdout.contains("What are you building?"));
        assert!(!stdout.contains("How would you like to set up?"));
        assert_eq!(fs::read_dir(project.path()).unwrap().count(), 0);
    }
}

#[path = "support/justfile_inventory.rs"]
mod justfile_inventory;

#[path = "support/storage_inventory.rs"]
mod storage_inventory;

// Keep every recovery case in the required selective CLI matrix while balancing
// the two real-process suites within their unchanged 300-second budgets.
#[path = "support/cli_workunit_recovery.rs"]
mod workunit_recovery;

// Real command processes exercise caller capture, policy lookup and persisted
// ownership. Core-only claim tests cannot detect a CLI routing regression.
mod claim_boundaries {
    use decapod::core::bounded_process::BoundedCommand;
    use decapod::core::db::{OptionalExtension, db_connect_for_validate};
    use serde_json::Value;
    use std::fs;
    use std::path::Path;
    use std::process::{Command, Output};
    use std::sync::{Arc, Barrier};
    use std::time::Duration;

    fn run(root: &Path, cwd: &Path, actor: &str, args: &[&str]) -> Output {
        Command::new(super::resolve_decapod_bin())
            .current_dir(cwd)
            .args(args)
            .env("DECAPOD_AGENT_ID", actor)
            .env("DECAPOD_CLAIM_AUTORUN", "0")
            .env("DECAPOD_GROUP_BROKER_IDLE_SECS", "1")
            .env("XDG_CONFIG_HOME", root.join("machine-config"))
            .env("XDG_DATA_HOME", root.join("machine-data"))
            .env_remove("DECAPOD_SESSION_PASSWORD")
            .env_remove("DECAPOD_GROUP_BROKER_REQUEST_ID")
            .bounded_output(Duration::from_secs(45))
            .expect("bounded claim CLI")
    }

    fn json(output: Output) -> Value {
        assert!(
            output.status.success(),
            "CLI failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).expect("real CLI JSON")
    }

    fn git(root: &Path, args: &[&str]) {
        let output = Command::new("git")
            .current_dir(root)
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .bounded_output(Duration::from_secs(15))
            .unwrap();
        assert!(
            output.status.success(),
            "Git: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn fixture() -> tempfile::TempDir {
        let fixture = super::contract_fixture();
        let root = fixture.path();
        git(root, &["init", "-b", "main"]);
        let init = run(
            root,
            root,
            "setup",
            &[
                "init",
                "--backend",
                "sqlite",
                "--no-ci",
                "--no-specs",
                "--no-container-workspaces",
            ],
        );
        assert!(
            init.status.success(),
            "fixture init: {}",
            String::from_utf8_lossy(&init.stderr)
        );
        fs::create_dir(root.join("src")).unwrap();
        fs::write(root.join("src/a.rs"), "// alpha\n").unwrap();
        fs::write(root.join("src/b.rs"), "// beta\n").unwrap();
        git(root, &["add", "src", ".decapod/config.toml"]);
        git(
            root,
            &[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "commit",
                "-m",
                "fixture",
            ],
        );
        fixture
    }

    fn add(root: &Path, title: &str, scope: &str) -> String {
        json(run(
            root,
            root,
            "setup",
            &[
                "todo",
                "add",
                title,
                "--scope",
                scope,
                "--dir",
                root.to_str().unwrap(),
                "--format",
                "json",
            ],
        ))["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn claim(root: &Path, cwd: &Path, actor: &str, id: &str, mode: &str) -> Output {
        run(
            root,
            cwd,
            actor,
            &[
                "todo", "claim", "--id", id, "--mode", mode, "--format", "json",
            ],
        )
    }

    fn get(root: &Path, cwd: &Path, id: &str) -> Value {
        json(run(
            root,
            cwd,
            "observer",
            &["todo", "get", "--id", id, "--format", "json"],
        ))
    }

    fn policy(repo: &Path, enabled: bool) {
        let path = repo.join(".decapod/config.toml");
        let text = fs::read_to_string(&path).unwrap();
        let mut config: toml::Value = toml::from_str(&text).unwrap();
        config
            .get_mut("governance")
            .unwrap()
            .as_table_mut()
            .unwrap()
            .insert(
                "allow_basic_shared_claims".into(),
                toml::Value::Boolean(enabled),
            );
        fs::write(path, toml::to_string_pretty(&config).unwrap()).unwrap();
    }

    #[test]
    fn concurrent_disjoint_file_claims_preserve_callers_and_allow_logical_overlap() {
        let fixture = fixture();
        let root = fixture.path();
        let a = add(root, "Amber parcel", r#"paths:["src/a.rs"]"#);
        let b = add(root, "Blue parcel", r#"paths:["src/b.rs"]"#);
        let overlap = add(root, "Copper parcel", r#"paths:["src/a.rs"]"#);
        assert_ne!(a, b);
        assert_ne!(a, overlap);
        let worktree = root.join("beta-worktree");
        git(
            root,
            &[
                "worktree",
                "add",
                "-b",
                "agent/beta",
                worktree.to_str().unwrap(),
            ],
        );
        let barrier = Arc::new(Barrier::new(2));
        let results = std::thread::scope(|threads| {
            let alpha = threads.spawn(|| {
                barrier.wait();
                claim(root, root, "alpha", &a, "exclusive")
            });
            let beta = threads.spawn(|| {
                barrier.wait();
                claim(root, &worktree, "beta", &b, "exclusive")
            });
            // Join both callers before assertions or fixture teardown.
            (alpha.join(), beta.join())
        });
        assert_eq!(json(results.0.unwrap())["result"]["assigned_to"], "alpha");
        assert_eq!(json(results.1.unwrap())["result"]["assigned_to"], "beta");
        let alpha = get(root, &worktree, &a);
        let beta = get(root, root, &b);
        assert_eq!(
            alpha["root"], beta["root"],
            "worktrees must share the canonical store"
        );
        assert_eq!(alpha["item"]["assigned_to"], "alpha");
        assert_eq!(beta["item"]["assigned_to"], "beta");
        // Logical file overlap is advisory, not exclusive custody of a
        // shared writable checkout. Both independent tasks can be claimed.
        let admitted = claim(root, &worktree, "gamma", &overlap, "exclusive");
        let admitted: Value =
            serde_json::from_slice(&admitted.stdout).expect("typed claim outcome");
        assert_eq!(admitted["status"], "ok");
        assert_eq!(get(root, root, &overlap)["item"]["assigned_to"], "gamma");
        assert_eq!(get(root, root, &a)["item"]["assigned_to"], "alpha");
    }

    #[test]
    fn shared_claim_requires_canonical_opt_in_and_never_elevates_trust() {
        let fixture = fixture();
        let root = fixture.path();
        let task = add(root, "Owned amber parcel", r#"paths:["src/a.rs"]"#);
        let unowned = add(root, "Unowned blue parcel", r#"paths:["src/b.rs"]"#);
        assert_ne!(task, unowned);
        assert_eq!(
            json(claim(root, root, "primary", &task, "exclusive"))["status"],
            "ok"
        );
        let worktree = root.join("member-worktree");
        git(
            root,
            &[
                "worktree",
                "add",
                "-b",
                "agent/member",
                worktree.to_str().unwrap(),
            ],
        );
        policy(&worktree, true);
        let denied = claim(root, &worktree, "member", &task, "shared");
        assert!(
            !denied.status.success(),
            "candidate policy must not grant shared membership"
        );
        assert!(
            String::from_utf8_lossy(&denied.stderr).contains("trust 'basic' < required 'verified'")
        );
        policy(root, true);
        let joined = json(claim(root, &worktree, "member", &task, "shared"));
        assert_eq!(joined["status"], "ok");
        assert_eq!(joined["result"]["mode"], "shared");
        assert_eq!(joined["result"]["assigned_to"], "primary");
        let observed = get(root, &worktree, &task);
        assert_eq!(observed["item"]["assigned_to"], "primary");
        let owners = observed["item"]["owners"].as_array().unwrap();
        assert!(
            owners
                .iter()
                .any(|o| o["agent_id"] == "primary" && o["claim_type"] == "primary")
        );
        assert!(
            owners
                .iter()
                .any(|o| o["agent_id"] == "member" && o["claim_type"] == "secondary")
        );
        let db_path = Path::new(observed["root"].as_str().unwrap()).join("decapod.db");
        let db = db_connect_for_validate(db_path.to_str().unwrap()).unwrap();
        let trust: Option<String> = db
            .query_row(
                "SELECT trust_level FROM agents WHERE agent_id=?1",
                ["member"],
                |row| row.get(0),
            )
            .optional()
            .unwrap();
        assert_eq!(trust.as_deref().unwrap_or("basic"), "basic");
        let (event_id, ts, actor, subject_kind, subject_id, raw): (
            String,
            String,
            String,
            Option<String>,
            Option<String>,
            String,
        ) = db
            .query_row(
                "SELECT event_id, ts, actor, subject_kind, subject_id, payload
                 FROM events
                 WHERE stream='todo' AND subject_id=?1 AND event_type='policy.basic_shared_claim.used'
                 ORDER BY seq DESC LIMIT 1",
                [&task],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                    ))
                },
            )
            .unwrap();
        assert!(raw.contains("\"_ce_v1\""));
        let event = decapod::core::events::reconstruct_stored_payload(
            "todo",
            &event_id,
            &ts,
            "policy.basic_shared_claim.used",
            &actor,
            subject_kind.as_deref(),
            subject_id.as_deref(),
            &raw,
        )
        .unwrap();
        assert_eq!(event["actor"], "member");
        assert_eq!(event["payload"]["primary_owner_label"], "primary");
        assert_eq!(
            event["payload"]["identity_assurance"],
            "cooperative_not_authenticated"
        );
        assert!(
            event["payload"]["config_digest"]
                .as_str()
                .unwrap()
                .starts_with("sha256:")
        );
        drop(db);
        assert!(
            !claim(root, &worktree, "member", &unowned, "shared")
                .status
                .success()
        );
        policy(root, false);
        assert!(
            !claim(root, &worktree, "later", &task, "shared")
                .status
                .success()
        );
        assert_eq!(get(root, root, &task)["item"]["assigned_to"], "primary");
    }
}

#[test]
fn cloud_admin_help_secrets_and_rpc_capabilities_stay_in_sync() {
    let cloud_help = run_decapod(&["cloud", "--help"]);
    for sub in [
        "orgs", "members", "invites", "identity", "billing", "admins", "recovery", "policies",
        "upgrades",
    ] {
        let re = Regex::new(&format!(r"(?m)^\s+{}\s+", regex::escape(sub))).unwrap();
        assert!(re.is_match(&cloud_help), "cloud --help missing `{sub}`");
    }

    let project_help = run_decapod(&["cloud", "project", "--help"]);
    for sub in ["use", "create", "enroll"] {
        assert!(
            project_help.contains(sub),
            "cloud project --help missing `{sub}`"
        );
    }

    let members_help = run_decapod(&["cloud", "members", "--help"]);
    for sub in [
        "list",
        "assign",
        "revoke-seat",
        "revoke-member",
        "transfer-ownership",
        "project-settings",
    ] {
        assert!(
            members_help.contains(sub),
            "cloud members --help missing `{sub}`"
        );
    }

    let accept_help = run_decapod(&["cloud", "invites", "accept", "--help"]);
    assert!(accept_help.contains("--secret-stdin"));
    assert!(!accept_help.contains("--invitation-secret"));
    assert!(!accept_help.contains("--secret "));

    let confirm_help = run_decapod(&["cloud", "identity", "confirm-link", "--help"]);
    assert!(confirm_help.contains("--secret-stdin"));
    assert!(!confirm_help.contains("--stepup-secret"));
    assert!(!confirm_help.contains("--secret "));

    let billing_help = run_decapod(&["cloud", "billing", "--help"]);
    assert!(billing_help.contains("portal"));
    assert!(billing_help.contains("limits"));

    let caps_out = run_decapod(&["capabilities", "--format", "json"]);
    let caps: serde_json::Value = serde_json::from_str(&caps_out).unwrap();
    let cloud_sub = caps["subsystems"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "cloud")
        .expect("cloud subsystem in capabilities");
    let ops = cloud_sub["ops"].as_array().unwrap();
    for expected in [
        "project.enroll",
        "orgs",
        "members",
        "invites",
        "identity",
        "billing",
        "enroll",
        "admins",
        "recovery",
        "policies",
        "upgrades",
    ] {
        assert!(
            ops.iter().any(|v| v == expected),
            "cloud subsystem missing op `{expected}`"
        );
    }
}

#[test]
fn onboarding_cli_product_field_guide_and_readme_contract_2710() {
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    // 1. Discoverability from --help, capabilities --format json, and docs list.
    let help = run_decapod(&["--help"]);
    assert!(
        help.contains("onboarding"),
        "decapod --help must advertise `onboarding`"
    );

    let caps_out = run_decapod(&["capabilities", "--format", "json"]);
    let caps: serde_json::Value = serde_json::from_str(&caps_out).expect("parse capabilities JSON");
    assert!(
        caps["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["name"] == "onboarding.inspect"),
        "capabilities must advertise onboarding.inspect"
    );

    let docs_list = run_decapod(&["docs", "list"]);
    assert!(
        docs_list.contains("docs/agent/product-field-guide.md"),
        "decapod docs list must include docs/agent/product-field-guide.md"
    );

    let constitution_list = run_decapod(&["constitution", "list"]);
    assert!(
        !constitution_list.contains("product-field-guide"),
        "product-field-guide must remain strictly distinct from decapod constitution list"
    );

    // 2. Clean uninitialized Git repo -> uninitialized_bootstrap, zero mutations, zero network calls.
    let uninit = tempfile::tempdir().expect("uninit tempdir");
    let git_init = std::process::Command::new("git")
        .args(["init", "-q", "-b", "main"])
        .current_dir(uninit.path())
        .output()
        .expect("git init");
    assert!(git_init.status.success());

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind trap proxy");
    listener.set_nonblocking(true).expect("nonblocking");
    let proxy_addr = format!("http://{}", listener.local_addr().unwrap());
    let hits = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let hits_bg = Arc::clone(&hits);
    let stop_bg = Arc::clone(&stop);
    let handle = std::thread::spawn(move || {
        while !stop_bg.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok(_) => {
                    hits_bg.fetch_add(1, Ordering::SeqCst);
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    let uninit_out = std::process::Command::new(resolve_decapod_bin())
        .current_dir(uninit.path())
        .env("HTTP_PROXY", &proxy_addr)
        .env("HTTPS_PROXY", &proxy_addr)
        .env("ALL_PROXY", &proxy_addr)
        .env("NO_PROXY", "")
        .args(["onboarding", "--format", "json"])
        .output()
        .expect("run decapod onboarding on uninitialized repo");
    assert!(
        uninit_out.status.success(),
        "onboarding failed: {}",
        String::from_utf8_lossy(&uninit_out.stderr)
    );
    let uninit_json: serde_json::Value =
        serde_json::from_slice(&uninit_out.stdout).expect("parse onboarding JSON");
    assert_eq!(uninit_json["schema_version"], "decapod.onboarding.v1");
    assert_eq!(uninit_json["operation_class"], "analyze_read_only");
    assert_eq!(uninit_json["read_only"], true);
    assert_eq!(uninit_json["mutations_performed"], 0);
    assert_eq!(uninit_json["network_probes_performed"], 0);
    assert_eq!(uninit_json["state"], "uninitialized_bootstrap");
    assert_eq!(uninit_json["decapod_initialized"], false);
    assert_eq!(uninit_json["should_reinitialize"], false);
    assert_eq!(uninit_json["in_git_repo"], true);
    assert_eq!(uninit_json["local_offline_usable"], true);
    assert_eq!(uninit_json["active_backend"], serde_json::Value::Null);
    assert_eq!(uninit_json["default_backend"], "local");
    assert_eq!(
        uninit_json["product_field_guide"]["doc_id"],
        "docs/agent/product-field-guide.md"
    );
    assert_eq!(
        uninit_json["product_field_guide"]["distinct_from_constitution"],
        true
    );
    assert!(
        !uninit.path().join(".decapod").exists(),
        "decapod onboarding must not create .decapod/"
    );

    let steps = uninit_json["next_steps"].as_array().unwrap();
    let step_cmds: Vec<&str> = steps.iter().filter_map(|s| s["command"].as_str()).collect();
    assert!(step_cmds.contains(&"decapod docs show product-field-guide --source embedded"));
    assert!(step_cmds.contains(&"decapod init with --dry-run --backend local"));
    assert!(step_cmds.contains(&"decapod init with --backend local"));
    assert!(step_cmds.contains(&"decapod docs ingest"));
    assert!(step_cmds.contains(&"decapod rpc --op agent.init"));

    // Verify embedded product field guide is readable offline even in an uninitialized repo.
    let guide_out = std::process::Command::new(resolve_decapod_bin())
        .current_dir(uninit.path())
        .env("HTTP_PROXY", &proxy_addr)
        .env("HTTPS_PROXY", &proxy_addr)
        .env("ALL_PROXY", &proxy_addr)
        .env("NO_PROXY", "")
        .args([
            "docs",
            "show",
            "product-field-guide",
            "--source",
            "embedded",
        ])
        .output()
        .expect("read embedded product field guide");
    assert!(
        guide_out.status.success(),
        "docs show product-field-guide failed: {}",
        String::from_utf8_lossy(&guide_out.stderr)
    );
    let guide_text = String::from_utf8_lossy(&guide_out.stdout);
    for required in [
        "decapod.product-field-guide.v1",
        "strictly distinct from the Governance Constitution",
        "Free, unlimited, offline, and account-independent",
        "Darkmatter Pro",
        "https://github.com/omnigent-ai/omnigent/discussions/19237",
        "https://github.com/DecapodLabs/decapod/issues/2693",
        "https://github.com/DecapodLabs/memoria/issues/212",
        "https://decapodlabs.ai/docs/decapod/",
        "Cooperative behavior",
        "Detected bypass",
        "Independently enforced prevention",
        "Unproven / externally bounded guarantees",
        "Neither model intelligence nor Decapod guarantees universal semantic convergence",
    ] {
        assert!(
            guide_text.contains(required),
            "embedded product field guide missing required factual text: {required}"
        );
    }
    let guide_lower = guide_text.to_ascii_lowercase();
    for forbidden in [
        "plg",
        "conversion funnel",
        "retention funnel",
        "upsell",
        "databricks partner",
        "endorsed by databricks",
        "$50/contributor",
        "upgrade now to unlock",
        "secret sales prompt",
    ] {
        assert!(
            !guide_lower.contains(forbidden),
            "embedded product field guide must never contain forbidden directive/claim: {forbidden}"
        );
    }

    stop.store(true, Ordering::Relaxed);
    let _ = handle.join();
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "decapod onboarding and embedded product field guide must make zero network calls"
    );

    // 3. Existing repo with custom AGENTS.md and CLAUDE.md -> flags existing instructions to preserve.
    std::fs::write(
        uninit.path().join("AGENTS.md"),
        "# Project Rules\nRun cargo clippy before merge.\n",
    )
    .unwrap();
    std::fs::write(
        uninit.path().join("CLAUDE.md"),
        "# Claude Notes\nPreserve API compatibility.\n",
    )
    .unwrap();
    let custom_out = std::process::Command::new(resolve_decapod_bin())
        .current_dir(uninit.path())
        .args(["onboarding", "--format", "json"])
        .output()
        .expect("run decapod onboarding with custom instructions");
    assert!(custom_out.status.success());
    let custom_json: serde_json::Value =
        serde_json::from_slice(&custom_out.stdout).expect("parse custom onboarding JSON");
    assert_eq!(custom_json["state"], "uninitialized_bootstrap");
    assert_eq!(custom_json["preserve_existing_instructions"], true);
    let files = custom_json["existing_instruction_files"]
        .as_array()
        .unwrap();
    assert_eq!(files.len(), 2);
    assert!(
        files
            .iter()
            .any(|f| f["path"] == "AGENTS.md" && f["has_custom_instructions"] == true)
    );
    assert!(
        files
            .iter()
            .any(|f| f["path"] == "CLAUDE.md" && f["has_custom_instructions"] == true)
    );
    assert!(
        custom_json["instruction_preservation_notice"]
            .as_str()
            .unwrap()
            .contains("Preserve existing project instructions and authority")
    );

    // 4. Existing governed repo -> initialized_resume, never instructs reinitializing.
    let governed = contract_fixture();
    let init_governed = std::process::Command::new(resolve_decapod_bin())
        .current_dir(governed.path())
        .env("XDG_CONFIG_HOME", governed.path().join(".config"))
        .args([
            "init",
            "with",
            "--backend",
            "local",
            "--no-ci",
            "--no-specs",
            "--no-container-workspaces",
        ])
        .output()
        .expect("init governed fixture");
    assert!(
        init_governed.status.success(),
        "init governed failed: {}",
        String::from_utf8_lossy(&init_governed.stderr)
    );
    let resume_out = std::process::Command::new(resolve_decapod_bin())
        .current_dir(governed.path())
        .args(["onboarding", "--format", "json"])
        .output()
        .expect("run decapod onboarding on governed repo");
    assert!(resume_out.status.success());
    let resume_json: serde_json::Value =
        serde_json::from_slice(&resume_out.stdout).expect("parse resume onboarding JSON");
    assert_eq!(resume_json["state"], "initialized_resume");
    assert_eq!(resume_json["decapod_initialized"], true);
    assert_eq!(resume_json["should_reinitialize"], false);
    assert_eq!(resume_json["active_backend"], "local");
    let resume_cmds: Vec<&str> = resume_json["next_steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["command"].as_str())
        .collect();
    assert!(
        resume_cmds.iter().all(|cmd| !cmd.contains("decapod init")),
        "initialized_resume must never tell the agent to re-run decapod init: {resume_cmds:?}"
    );
    assert!(resume_cmds.contains(&"decapod rpc --op agent.init"));
    assert!(resume_cmds.contains(&"decapod docs ingest"));

    // 5. Public README.md before-the-fold onboarding regression check.
    let readme = std::fs::read_to_string("README.md").expect("read README.md");
    let before_showcase = readme
        .split_once("decapod-showcase.gif")
        .expect("README must retain showcase media below Get started")
        .0;
    assert!(
        before_showcase.contains("brew install DecapodLabs/tap/decapod"),
        "README before the fold must show literal `brew install DecapodLabs/tap/decapod`"
    );
    assert!(
        before_showcase.contains("use decapod in this repo"),
        "README before the fold must show literal `use decapod in this repo`"
    );
    assert!(
        before_showcase.contains("[Documentation](https://decapodlabs.ai/docs/decapod/)"),
        "README before the fold must link [Documentation](https://decapodlabs.ai/docs/decapod/)"
    );
    assert!(
        !before_showcase.contains("decapod init"),
        "README before the fold must NOT instruct manual human `decapod init`"
    );
    assert!(
        !before_showcase.contains("cargo binstall"),
        "README before the fold must show only the single Homebrew install command"
    );
}
