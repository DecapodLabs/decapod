use decapod::core::db::Connection;
use serde_json::Value;
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;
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

// These subprocesses validate independently initialized scratch repositories.
// Provider context belongs to the outer CI checkout; explicit test values win.
const PARENT_CI_CONTEXT: &[&str] = &[
    "GITHUB_ACTIONS",
    "BUILDKITE",
    "GITHUB_EVENT_NAME",
    "GITHUB_WORKSPACE",
    "BUILDKITE_BUILD_CHECKOUT_PATH",
    "CHANGE_EVENT",
    "CHANGE_BASE",
    "CHANGE_HEAD",
    "DECAPOD_VALIDATE_REQUIRE_CHANGE_CONTEXT",
];

fn decapod_command(dir: &Path, args: &[&str], envs: &[(&str, &str)]) -> Command {
    let mut cmd = Command::new(resolve_decapod_bin());
    for name in PARENT_CI_CONTEXT {
        cmd.env_remove(name);
    }
    cmd.current_dir(dir).args(args);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    if !envs.iter().any(|(key, _)| *key == "DECAPOD_TASK_ID") {
        let mut hasher = DefaultHasher::new();
        dir.hash(&mut hasher);
        cmd.env("DECAPOD_TASK_ID", format!("test_{:016x}", hasher.finish()));
    }
    cmd
}

fn run_decapod(dir: &Path, args: &[&str], envs: &[(&str, &str)]) -> std::process::Output {
    decapod_command(dir, args, envs)
        .output()
        .expect("run decapod")
}

#[test]
fn scratch_validation_children_remove_inherited_ci_context() {
    let command = decapod_command(Path::new("fixture"), &["validate"], &[]);
    for name in PARENT_CI_CONTEXT {
        assert_eq!(
            command.get_envs().find(|(key, _)| key == name),
            Some((std::ffi::OsStr::new(name), None)),
            "scratch child must remove inherited {name}"
        );
    }
    let command = decapod_command(
        Path::new("fixture"),
        &["validate"],
        &[("GITHUB_ACTIONS", "true")],
    );
    assert_eq!(
        command
            .get_envs()
            .find(|(name, _)| *name == "GITHUB_ACTIONS")
            .and_then(|(_, value)| value),
        Some(std::ffi::OsStr::new("true"))
    );
}

fn setup_repo() -> (TempDir, PathBuf, String) {
    let tmp = TempDir::new().expect("tmpdir");
    let dir = tmp.path().to_path_buf();

    let init = Command::new("git")
        .current_dir(&dir)
        .args(["init", "-b", "master"])
        .output()
        .expect("git init");
    assert!(init.status.success(), "git init failed");

    let out = run_decapod(
        &dir,
        &[
            "init",
            "--force",
            "--backend",
            "sqlite",
            "--product-summary",
            "Local Records stores and retrieves structured records through bounded commands.",
        ],
        &[],
    );
    assert!(
        out.status.success(),
        "decapod init failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let acquire = run_decapod(
        &dir,
        &["session", "acquire"],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        acquire.status.success(),
        "session acquire failed: {}",
        String::from_utf8_lossy(&acquire.stderr)
    );
    let acquire_stdout = String::from_utf8_lossy(&acquire.stdout);
    let password = acquire_stdout
        .lines()
        .find_map(|line| {
            line.strip_prefix("Password: ")
                .map(|s| s.trim().to_string())
        })
        .expect("session password in output");

    let todo_list = run_decapod(
        &dir,
        &["todo", "list"],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        todo_list.status.success(),
        "todo list failed: {}",
        String::from_utf8_lossy(&todo_list.stderr)
    );

    (tmp, dir, password)
}

fn validation_task_dir(task_id: &str) -> PathBuf {
    std::env::temp_dir().join("decapod_validate").join(task_id)
}

#[test]
fn remote_validate_names_the_configured_provider_on_early_failure() {
    let (_tmp, dir, password) = setup_repo();
    let config_path = dir.join(".decapod/config.toml");
    let mut config: toml::Value =
        toml::from_str(&fs::read_to_string(&config_path).unwrap()).unwrap();
    let config_table = config.as_table_mut().unwrap();

    for (github_actions, provider) in [(true, "GitHub Actions"), (false, "Buildkite")] {
        // The missing proof profile stops readiness before any provider runs.
        config_table.insert(
            "proof".into(),
            toml::Value::Table(toml::map::Map::from_iter([
                (
                    "validation_github_actions_preflights".into(),
                    toml::Value::Boolean(github_actions),
                ),
                (
                    "validation_buildkite_preflights".into(),
                    toml::Value::Boolean(!github_actions),
                ),
            ])),
        );
        fs::write(&config_path, toml::to_string(&config_table).unwrap()).unwrap();
        let result = decapod_command(
            &dir,
            &["validate"],
            &[
                ("DECAPOD_AGENT_ID", "unknown"),
                ("DECAPOD_SESSION_PASSWORD", &password),
            ],
        )
        .env_remove("DECAPOD_VALIDATE_SKIP_GIT_GATES")
        .output()
        .expect("run remote validate");
        let stdout = String::from_utf8_lossy(&result.stdout);
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(!result.status.success(), "{stdout}\n{stderr}");
        assert!(stderr.contains("READINESS_PROFILE_REQUIRED"), "{stderr}");
        assert!(
            stdout.contains(&format!("Configured validation backend: {provider}.")),
            "{stdout}"
        );
        assert!(!stdout.contains("proof passed"), "{stdout}");
    }
}

fn commit_validation_journal(root: &Path) {
    for args in [
        vec!["add", ".decapod/governance.json"],
        vec![
            "-c",
            "user.name=Validation Test",
            "-c",
            "user.email=validation@example.com",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "Preserve validation evidence before starting a new trajectory",
        ],
    ] {
        let output = Command::new("git")
            .current_dir(root)
            .args(args)
            .output()
            .expect("commit validation journal");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

fn validation_temp_dirs() -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(std::env::temp_dir().join("decapod_validate")) else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            path.is_dir().then_some(path)
        })
        .collect()
}

#[test]
fn successful_validation_cleans_only_its_temporary_artifacts() {
    // Measure ownership-safe cleanup by the bounded project prerequisite stage.
    // This prerequisite result is not full publication-readiness proof.

    let (_tmp, dir, password) = setup_repo();
    let unowned =
        std::env::temp_dir().join(format!("decapod_validate_unowned_{}", std::process::id()));
    fs::create_dir_all(&unowned).expect("create unowned validation-shaped temp directory");
    let validate = run_decapod(
        &dir,
        &[
            "govern",
            "project-check",
            "--store",
            "user",
            "--format",
            "json",
        ],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        validate.status.success(),
        "user validation should pass: {}",
        String::from_utf8_lossy(&validate.stderr)
    );

    let payload: Value = serde_json::from_slice(&validate.stdout).expect("validation JSON");
    assert_eq!(payload["scope"], "project_prerequisites");
    assert!(payload["readiness"].is_null());
    assert_eq!(payload["report"]["status"], "ok");
    assert!(
        payload["report"]["temporary_artifacts_cleaned"]
            .as_u64()
            .unwrap_or_default()
            >= 1,
        "successful validation should report cleanup of its user-store temp dirs: {payload}"
    );

    assert!(
        unowned.exists(),
        "validation must not remove an unowned temp directory"
    );
    fs::remove_dir_all(unowned).expect("remove test sentinel");
}

#[test]
fn validate_terminates_with_typed_error_under_db_contention() {
    let (_tmp, dir, password) = setup_repo();
    let task_id = format!("test_validation_cleanup_{}", std::process::id());
    let temp_before = validation_temp_dirs();
    let db_path = dir.join(".decapod").join("data").join("decapod.db");
    assert!(db_path.exists(), "todo db should exist before lock test");

    let conn = Connection::open(&db_path).expect("open todo db");
    conn.execute_batch("BEGIN EXCLUSIVE;")
        .expect("acquire exclusive lock");

    let start = Instant::now();
    let validate = run_decapod(
        &dir,
        &["govern", "project-check"],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
            ("DECAPOD_VALIDATE_TIMEOUT_SECS", "2"),
            ("DECAPOD_TASK_ID", &task_id),
        ],
    );
    let elapsed = start.elapsed();

    assert!(
        !validate.status.success(),
        "validate should fail under forced lock contention"
    );

    let stderr = String::from_utf8_lossy(&validate.stderr);
    assert!(
        stderr.contains("VALIDATE_TIMEOUT_OR_LOCK"),
        "validate stderr should contain typed bounded-time failure marker; got: {stderr}"
    );

    assert!(
        elapsed.as_secs() < 10,
        "validate must terminate quickly under contention; elapsed={elapsed:?}"
    );

    conn.execute_batch("ROLLBACK;").expect("release lock");

    let temp_after = validation_temp_dirs();
    assert!(
        temp_after
            .iter()
            .filter(|path| !temp_before.contains(path))
            .all(|path| path == &validation_task_dir(&task_id)),
        "failed validation must not create an unscoped temporary directory"
    );

    // After the public timeout, rerun only the bounded cleanup prerequisite.
    let green = run_decapod(
        &dir,
        &["govern", "project-check"],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
            ("DECAPOD_TASK_ID", &task_id),
        ],
    );
    assert!(
        green.status.success(),
        "green validation should remove prior task-scoped artifacts: {}",
        String::from_utf8_lossy(&green.stderr)
    );
    assert!(
        !validation_task_dir(&task_id).exists(),
        "green validation should remove the entire todo-scoped directory"
    );
}

#[test]
fn validate_terminates_with_typed_error_under_immediate_lock_contention() {
    let (_tmp, dir, password) = setup_repo();
    let db_path = dir.join(".decapod").join("data").join("decapod.db");
    assert!(db_path.exists(), "todo db should exist before lock test");

    let conn = Connection::open(&db_path).expect("open todo db");
    conn.execute_batch("BEGIN IMMEDIATE;")
        .expect("acquire immediate lock");

    let start = Instant::now();
    let validate = run_decapod(
        &dir,
        &["govern", "project-check"],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
            ("DECAPOD_VALIDATE_TIMEOUT_SECS", "2"),
        ],
    );
    let elapsed = start.elapsed();

    assert!(
        !validate.status.success(),
        "validate should fail under immediate lock contention"
    );
    let stderr = String::from_utf8_lossy(&validate.stderr);
    assert!(
        stderr.contains("VALIDATE_TIMEOUT_OR_LOCK"),
        "validate stderr should contain typed bounded-time failure marker; got: {stderr}"
    );
    assert!(
        elapsed.as_secs() < 10,
        "validate must terminate quickly under contention; elapsed={elapsed:?}"
    );

    conn.execute_batch("ROLLBACK;").expect("release lock");
}

#[test]
fn validate_timeout_does_not_strand_db_for_followup_commands() {
    let (_tmp, dir, password) = setup_repo();
    let db_path = dir.join(".decapod").join("data").join("decapod.db");
    assert!(db_path.exists(), "todo db should exist before lock test");

    let conn = Connection::open(&db_path).expect("open todo db");
    conn.execute_batch("BEGIN EXCLUSIVE;")
        .expect("acquire exclusive lock");

    let validate = run_decapod(
        &dir,
        &["govern", "project-check"],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
            ("DECAPOD_VALIDATE_TIMEOUT_SECONDS", "2"),
        ],
    );
    assert!(
        !validate.status.success(),
        "validate should fail under forced lock contention"
    );

    let stderr = String::from_utf8_lossy(&validate.stderr);
    assert!(
        stderr.contains("VALIDATE_TIMEOUT_OR_LOCK"),
        "validate stderr should contain typed bounded-time failure marker; got: {stderr}"
    );

    conn.execute_batch("ROLLBACK;").expect("release lock");

    let followup = run_decapod(
        &dir,
        &["todo", "list"],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        followup.status.success(),
        "follow-up command should succeed after lock release; stderr:\n{}",
        String::from_utf8_lossy(&followup.stderr)
    );
}

#[test]
fn validate_json_reports_self_heal_and_structured_summary() {
    // Test self-healing and methodology-receipt binding; retain public stale-proof rejection.
    // This prerequisite result is not full publication-readiness proof.

    let (_tmp, dir, password) = setup_repo();
    // Receipt reuse requires a resolved HEAD; an unborn fixture intentionally
    // produces UNRESOLVED receipts and cannot exercise byte-stable reuse.
    let initial_commit = Command::new("git")
        .current_dir(&dir)
        .args([
            "-c",
            "user.name=Validation Fixture",
            "-c",
            "user.email=validation@example.invalid",
            "commit",
            "--allow-empty",
            "-m",
            "initialize validation fixture",
        ])
        .output()
        .expect("initialize fixture HEAD");
    assert!(
        initial_commit.status.success(),
        "fixture commit failed: {}",
        String::from_utf8_lossy(&initial_commit.stderr)
    );
    let dockerfile_path = dir.join(".decapod/managed/Dockerfile.decapod");
    fs::write(&dockerfile_path, "FROM rust:1.91.1-alpine\n").expect("write stale Dockerfile");

    let validate = run_decapod(
        &dir,
        &["govern", "project-check", "--format", "json"],
        &[
            ("DECAPOD_CONTAINER", "1"),
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        validate.status.success(),
        "validate --format json should succeed in a container-marked workspace; stderr:\n{}",
        String::from_utf8_lossy(&validate.stderr)
    );

    let payload: Value =
        serde_json::from_slice(&validate.stdout).expect("validate json payload should parse");
    assert_eq!(payload["status"], "ok");
    assert_eq!(payload["scope"], "project_prerequisites");
    assert!(payload["readiness"].is_null());
    assert_eq!(payload["report"]["status"], "ok");
    assert!(payload["report"]["fail_count"].as_u64().unwrap_or(1) == 0);
    assert!(payload["report"]["gate_timings"].is_array());
    assert!(payload["report"]["parallelism"].as_u64().unwrap_or(0) >= 1);
    assert!(matches!(
        payload["report"]["ci_prediction"]["result"].as_str(),
        Some("pass" | "review")
    ));
    assert!(payload["report"]["ci_prediction"]["reasons"].is_array());
    assert!(payload["report"]["ci_prediction"]["recommendations"].is_array());
    let epoch = &payload["report"]["validation_epoch"];
    assert_eq!(epoch["schema_version"], "1.0.0");
    let epoch_id = epoch["epoch_id"].as_str().expect("epoch_id");
    assert!(epoch_id.starts_with("ve_"));
    assert_eq!(epoch["validation_profile"], "default");
    assert_eq!(
        epoch["evaluator_identity"],
        format!("decapod-validate@{}", env!("CARGO_PKG_VERSION"))
    );

    assert!(
        dir.join(decapod::core::governance_document::GOVERNANCE_PATH)
            .is_file()
    );
    let receipt = decapod::core::governance_document::read_section(&dir, "validation")
        .expect("load canonical validation receipt")
        .expect("successful validation must provide a receipt section");
    assert_eq!(receipt["kind"], "validation_receipt");
    assert_eq!(receipt["decapod_release"], env!("CARGO_PKG_VERSION"));
    assert_eq!(receipt["status"], "ok");
    assert!(receipt["warnings"].is_array());
    assert!(receipt["failures"].is_array());
    assert!(receipt["gate_timings"].is_array());
    assert!(receipt["parallelism"].as_u64().unwrap_or(0) >= 1);
    assert_eq!(
        receipt["ci_prediction"]["result"],
        payload["report"]["ci_prediction"]["result"]
    );
    assert!(
        receipt["receipt_hash"]
            .as_str()
            .unwrap_or("")
            .starts_with("sha256:")
    );

    let trajectory = decapod::core::governance_document::read_section(&dir, "trajectory")
        .expect("load canonical trajectory")
        .expect("successful validation must provide a trajectory section");
    assert_eq!(
        receipt["trajectory_run_id"], trajectory["run_id"],
        "validation receipt must identify the current trajectory"
    );
    assert_eq!(
        receipt["trajectory_artifact_hash"], trajectory["artifact_hash"],
        "validation receipt must bind to the current trajectory hash"
    );
    assert!(
        trajectory["checks"]
            .as_array()
            .unwrap_or(&Vec::new())
            .iter()
            .any(|check| check["name"] == "decapod govern project-check"
                && check["status"] == "passed"),
        "trajectory must record the actual prerequisite check"
    );

    let receipt_path = dir.join(".decapod/managed/validation-epoch.json");
    assert!(
        !receipt_path.exists(),
        "validate must not write a mutable validation epoch receipt into tracked generated artifacts"
    );
    assert!(payload["self_heal"].is_array());
    assert!(
        !payload["self_heal"]
            .as_array()
            .unwrap()
            .iter()
            .any(|action| action["action"] == "heal_container_runtime_override"),
        "validate should not write container-runtime override markers automatically"
    );
    assert!(
        payload["self_heal"]
            .as_array()
            .unwrap()
            .iter()
            .any(|action| {
                action["action"] == "heal_generated_dockerfile" && action["outcome"] == "refreshed"
            }),
        "validate should refresh stale generated Dockerfile"
    );
    let dockerfile_content = fs::read_to_string(&dockerfile_path).expect("read Dockerfile");
    assert!(dockerfile_content.contains("FROM $DECAPOD_IMAGE"));
    assert!(
        dockerfile_content.contains("COPY .decapod/managed/decapod /usr/local/bin/decapod.local")
    );

    let mutated = dockerfile_content
        .replace(
            &format!(
                "ARG DECAPOD_IMAGE=ghcr.io/decapodlabs/decapod:v{}-debian",
                env!("CARGO_PKG_VERSION")
            ),
            "ARG DECAPOD_IMAGE=ghcr.io/decapodlabs/decapod:v0.0.0",
        )
        .replace(
            &format!("ARG DECAPOD_VERSION={}", env!("CARGO_PKG_VERSION")),
            "ARG DECAPOD_VERSION=0.0.0",
        )
        + "RUN echo project workspace mutation\n";
    fs::write(&dockerfile_path, mutated).expect("write mutated Dockerfile");

    // The managed Dockerfile is validation-epoch material. Repairing the old
    // release pin must preserve the authored RUN line, so this is genuinely a
    // new epoch, not permission to relabel an earlier successful proof.
    let governance_path = dir.join(decapod::core::governance_document::GOVERNANCE_PATH);
    let prior_governance = fs::read(&governance_path).expect("prior governance bytes");
    let stale_validate = run_decapod(
        &dir,
        &["validate", "--format", "json"],
        &[
            ("DECAPOD_CONTAINER", "1"),
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        !stale_validate.status.success(),
        "changed Dockerfile material cannot reuse the previous validation epoch"
    );
    // Full readiness rejects the diagnostic override before it can inspect or
    // rewrite an old prerequisite receipt. Staleness is exercised below through
    // the explicit prerequisite interface; neither result grants publication.
    let public_refusal = String::from_utf8_lossy(&stale_validate.stderr);
    assert!(
        public_refusal.contains("READINESS_GATE_OVERRIDE_UNSUPPORTED"),
        "expected early full-readiness override refusal, got: {public_refusal}"
    );
    assert_eq!(
        fs::read(&governance_path).expect("preserved governance"),
        prior_governance,
        "public refusal must preserve the entire document, including the prior receipt and trajectory"
    );

    // The explicit methodology stage still refuses to relabel an old epoch as
    // new proof. Exercise that separate receipt contract before real recovery.
    let stale_prerequisites = run_decapod(
        &dir,
        &["govern", "project-check", "--format", "json"],
        &[
            ("DECAPOD_CONTAINER", "1"),
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(!stale_prerequisites.status.success());
    assert!(
        String::from_utf8_lossy(&stale_prerequisites.stderr).contains("STALE_VALIDATION_EVIDENCE"),
        "expected stale-proof recovery, got stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&stale_prerequisites.stdout),
        String::from_utf8_lossy(&stale_prerequisites.stderr)
    );
    assert_eq!(
        fs::read(&governance_path).expect("preserved stale methodology proof"),
        prior_governance,
        "stale project-check must preserve the prior receipt and trajectory byte-for-byte"
    );
    commit_validation_journal(&dir);
    let recovery = run_decapod(
        &dir,
        &[
            "govern",
            "trajectory",
            "init",
            "--run-id",
            "validation_dockerfile_change_recovery",
            "--original-intent",
            "validate the authored workspace Dockerfile mutation",
            "--derived-intent",
            "bind repaired Dockerfile content to a fresh proof run",
            "--boundary",
            "validation test fixture",
            "--scope",
            "managed Dockerfile and validation epoch",
        ],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        recovery.status.success(),
        "supported trajectory recovery failed: {}",
        String::from_utf8_lossy(&recovery.stderr)
    );

    let second_validate = run_decapod(
        &dir,
        &["govern", "project-check", "--format", "json"],
        &[
            ("DECAPOD_CONTAINER", "1"),
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        second_validate.status.success(),
        "second validate should preserve project Dockerfile mutations; stderr:\n{}",
        String::from_utf8_lossy(&second_validate.stderr)
    );
    let maintained = fs::read_to_string(&dockerfile_path).expect("read maintained Dockerfile");
    assert!(maintained.contains(&format!(
        "ARG DECAPOD_IMAGE=ghcr.io/decapodlabs/decapod:v{}-debian",
        env!("CARGO_PKG_VERSION")
    )));
    assert!(maintained.contains(&format!(
        "ARG DECAPOD_VERSION={}",
        env!("CARGO_PKG_VERSION")
    )));
    assert!(maintained.contains("RUN echo project workspace mutation"));

    let second_payload: Value =
        serde_json::from_slice(&second_validate.stdout).expect("recovered validation JSON");
    let second_governance_bytes = fs::read(&governance_path).expect("recovered governance bytes");
    let second_receipt = decapod::core::governance_document::read_section(&dir, "validation")
        .unwrap()
        .expect("recovered validation receipt");
    let second_trajectory = decapod::core::governance_document::read_section(&dir, "trajectory")
        .unwrap()
        .expect("recovered trajectory");
    assert_ne!(
        second_receipt["validation_epoch"]["epoch_id"],
        epoch["epoch_id"]
    );
    assert_eq!(
        second_receipt["validation_epoch"],
        second_payload["report"]["validation_epoch"]
    );
    assert_eq!(
        second_receipt["trajectory_artifact_hash"],
        second_trajectory["artifact_hash"]
    );
    assert_eq!(
        second_trajectory["run_id"],
        "validation_dockerfile_change_recovery"
    );

    // Once recovery has recorded real proof for the repaired bytes, an
    // unchanged rerun is stable: no receipt/trajectory rewrite chase.
    let unchanged_validate = run_decapod(
        &dir,
        &["govern", "project-check", "--format", "json"],
        &[
            ("DECAPOD_CONTAINER", "1"),
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        unchanged_validate.status.success(),
        "unchanged validation failed: {}",
        String::from_utf8_lossy(&unchanged_validate.stderr)
    );
    assert_eq!(
        fs::read(&governance_path).unwrap(),
        second_governance_bytes,
        "unchanged validation should preserve the entire document and reuse its bound proof"
    );
}

#[test]
fn validation_profile_changes_validation_epoch() {
    // Compare methodology validation epochs without a publication-proof fixture.
    // This prerequisite result is not full publication-readiness proof.

    let (_tmp, dir, password) = setup_repo();

    let default_validate = run_decapod(
        &dir,
        &["govern", "project-check", "--format", "json"],
        &[
            ("DECAPOD_CONTAINER", "1"),
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        default_validate.status.success(),
        "default validate failed: {}",
        String::from_utf8_lossy(&default_validate.stderr)
    );

    // A changed validation profile creates a new proof epoch. Start a fresh
    // trajectory before validating it so the test follows the same recovery
    // path required for a real governed run.
    commit_validation_journal(&dir);
    let recovery = run_decapod(
        &dir,
        &[
            "govern",
            "trajectory",
            "init",
            "--run-id",
            "validation_profile_change_recovery",
            "--original-intent",
            "exercise validation profile changes",
            "--derived-intent",
            "bind the alternate profile to a fresh proof run",
            "--boundary",
            "validation test fixture",
            "--scope",
            "validation epoch behavior",
        ],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        recovery.status.success(),
        "trajectory recovery failed: {}",
        String::from_utf8_lossy(&recovery.stderr)
    );

    let alternate_validate = run_decapod(
        &dir,
        &["govern", "project-check", "--format", "json"],
        &[
            ("DECAPOD_CONTAINER", "1"),
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
            ("DECAPOD_VALIDATION_PROFILE", "alternate-proof-profile"),
        ],
    );
    assert!(
        alternate_validate.status.success(),
        "alternate-profile validate failed: {}",
        String::from_utf8_lossy(&alternate_validate.stderr)
    );

    let default_payload: Value =
        serde_json::from_slice(&default_validate.stdout).expect("default validate json");
    let alternate_payload: Value =
        serde_json::from_slice(&alternate_validate.stdout).expect("alternate validate json");
    assert_ne!(
        default_payload["report"]["validation_epoch"]["epoch_id"],
        alternate_payload["report"]["validation_epoch"]["epoch_id"],
        "changing validation profile must create a distinct validation epoch"
    );
    assert_eq!(
        alternate_payload["report"]["validation_epoch"]["validation_profile"],
        "alternate-proof-profile"
    );
}

#[test]
fn validate_clears_stale_container_override_when_runtime_is_available() {
    // Exercise stale runtime-override healing at the project prerequisite boundary.
    // This prerequisite result is not full publication-readiness proof.

    let (_tmp, dir, password) = setup_repo();
    let override_path = dir.join(".decapod").join("OVERRIDE.md");
    fs::write(
        &override_path,
        concat!(
            "### plugins/CONTAINER\n",
            "## Runtime Guard Override (auto-generated)\n",
            "DECAPOD_CONTAINER_RUNTIME_DISABLED=true\n",
            "reason: stale test marker\n",
            "remediation: remove when runtime is healthy\n",
            "warning: disabling isolated containers increases risk of concurrent agents stepping on each other.\n",
        ),
    )
    .expect("write override");

    let fake_bin = dir.join("fake-bin");
    fs::create_dir_all(&fake_bin).expect("mkdir fake-bin");
    let fake_docker = fake_bin.join("docker");
    fs::write(
        &fake_docker,
        "#!/bin/sh\nif [ \"$1\" = \"info\" ]; then exit 0; fi\nexit 0\n",
    )
    .expect("write fake docker");
    let chmod = Command::new("chmod")
        .args(["+x", fake_docker.to_str().expect("fake docker path")])
        .status()
        .expect("chmod fake docker");
    assert!(chmod.success(), "chmod should succeed");

    let fake_podman = fake_bin.join("podman");
    fs::write(
        &fake_podman,
        "#!/bin/sh\nif [ \"$1\" = \"info\" ]; then exit 0; fi\nexit 0\n",
    )
    .expect("write fake podman");
    let chmod = Command::new("chmod")
        .args(["+x", fake_podman.to_str().expect("fake podman path")])
        .status()
        .expect("chmod fake podman");
    assert!(chmod.success(), "chmod should succeed");

    let path = std::env::var("PATH").unwrap_or_default();
    let runtime_path = format!("{}:{}", fake_bin.display(), path);
    let validate = run_decapod(
        &dir,
        &["govern", "project-check", "--format", "json"],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
            ("PATH", &runtime_path),
        ],
    );
    assert!(
        validate.status.success(),
        "validate should clear stale runtime override; stderr:\n{}",
        String::from_utf8_lossy(&validate.stderr)
    );

    let payload: Value =
        serde_json::from_slice(&validate.stdout).expect("validate json payload should parse");
    let heals = payload["self_heal"].as_array().expect("self_heal array");
    assert!(
        heals.iter().any(|action| {
            action["action"] == "heal_container_runtime_override" && action["outcome"] == "cleared"
        }),
        "expected stale container override to be cleared; payload: {payload}"
    );

    let override_content = fs::read_to_string(&override_path).expect("read override");
    assert!(
        !override_content.contains("DECAPOD_CONTAINER_RUNTIME_DISABLED=true"),
        "container disable marker should be removed"
    );
}

#[test]
fn validate_parallel_contention_emits_typed_reasoned_diagnostics() {
    let (_tmp, dir, password) = setup_repo();
    let db_path = dir.join(".decapod").join("data").join("decapod.db");
    assert!(db_path.exists(), "todo db should exist before lock test");

    let conn = Connection::open(&db_path).expect("open todo db");
    conn.execute_batch("BEGIN EXCLUSIVE;")
        .expect("acquire exclusive lock");

    let mut outputs = Vec::new();
    for _ in 0..4 {
        outputs.push(run_decapod(
            &dir,
            &["govern", "project-check"],
            &[
                ("DECAPOD_AGENT_ID", "unknown"),
                ("DECAPOD_SESSION_PASSWORD", &password),
                ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
                ("DECAPOD_VALIDATE_TIMEOUT_SECS", "2"),
                ("DECAPOD_DIAGNOSTICS", "1"),
            ],
        ));
    }

    conn.execute_batch("ROLLBACK;").expect("release lock");

    for output in &outputs {
        assert!(
            !output.status.success(),
            "validate should fail under forced lock contention"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("VALIDATE_TIMEOUT_OR_LOCK"),
            "expected typed failure marker; got: {stderr}"
        );
        assert!(
            stderr.contains(".decapod/managed/artifacts/diagnostics/validate/"),
            "expected diagnostics artifact path in stderr; got: {stderr}"
        );
    }

    let diagnostics_dir = dir
        .join(".decapod")
        .join("managed")
        .join("artifacts")
        .join("diagnostics")
        .join("validate");
    assert!(
        diagnostics_dir.exists(),
        "diagnostics directory should be created under .decapod/managed/artifacts/diagnostics/validate"
    );

    let mut diagnostic_count = 0usize;
    for entry in fs::read_dir(&diagnostics_dir).expect("read diagnostics dir") {
        let entry = entry.expect("diagnostics dir entry");
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        diagnostic_count += 1;
        let raw = fs::read_to_string(&path).expect("read diagnostics artifact");
        let payload: Value = serde_json::from_str(&raw).expect("parse diagnostics artifact");
        assert_eq!(payload["kind"], "validate_diagnostic");
        assert_eq!(payload["op"], "validate");
        assert_eq!(payload["reason_code"], "timeout_acquiring_lock");
        assert!(payload["elapsed_ms"].as_u64().is_some());
        assert!(payload["timeout_secs"].as_u64().unwrap_or(0) > 0);
        assert!(payload["artifact_hash"].as_str().unwrap_or("").len() >= 64);
        assert!(
            !raw.contains(&dir.to_string_lossy().to_string()),
            "diagnostics should not leak absolute worktree path"
        );
        assert!(
            !raw.to_ascii_lowercase().contains("hostname"),
            "diagnostics should not leak hostname"
        );
    }

    assert!(
        diagnostic_count >= 4,
        "expected at least one diagnostics artifact per failed validate run"
    );
}

#[test]
fn validate_diagnostics_disabled_does_not_write_artifacts() {
    let (_tmp, dir, password) = setup_repo();
    let db_path = dir.join(".decapod").join("data").join("decapod.db");
    assert!(db_path.exists(), "todo db should exist before lock test");

    let conn = Connection::open(&db_path).expect("open todo db");
    conn.execute_batch("BEGIN EXCLUSIVE;")
        .expect("acquire exclusive lock");

    let output = run_decapod(
        &dir,
        &["govern", "project-check"],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
            ("DECAPOD_VALIDATE_TIMEOUT_SECS", "2"),
        ],
    );
    conn.execute_batch("ROLLBACK;").expect("release lock");

    assert!(
        !output.status.success(),
        "validate should fail under forced lock contention"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("VALIDATE_TIMEOUT_OR_LOCK"),
        "expected typed failure marker; got: {stderr}"
    );
    assert!(
        !stderr.contains("Diagnostics:"),
        "diagnostics path should not be emitted when DECAPOD_DIAGNOSTICS is disabled"
    );
    let diagnostics_validate_dir = dir
        .join(".decapod")
        .join("managed")
        .join("artifacts")
        .join("diagnostics")
        .join("validate");
    let has_diagnostics_files = diagnostics_validate_dir.exists()
        && fs::read_dir(&diagnostics_validate_dir)
            .expect("read diagnostics dir")
            .any(|entry| {
                entry
                    .ok()
                    .and_then(|e| {
                        e.path()
                            .extension()
                            .and_then(|ext| ext.to_str())
                            .map(|ext| ext == "json")
                    })
                    .unwrap_or(false)
            });
    assert!(
        !has_diagnostics_files,
        "diagnostics artifacts must not be written unless explicitly enabled"
    );
}

#[test]
fn validate_diagnostics_payload_is_sanitized() {
    let (_tmp, dir, password) = setup_repo();
    let db_path = dir.join(".decapod").join("data").join("decapod.db");
    assert!(db_path.exists(), "todo db should exist before lock test");

    let conn = Connection::open(&db_path).expect("open todo db");
    conn.execute_batch("BEGIN EXCLUSIVE;")
        .expect("acquire exclusive lock");

    let output = run_decapod(
        &dir,
        &["govern", "project-check"],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
            ("DECAPOD_VALIDATE_TIMEOUT_SECS", "2"),
            ("DECAPOD_DIAGNOSTICS", "1"),
        ],
    );
    conn.execute_batch("ROLLBACK;").expect("release lock");
    assert!(
        !output.status.success(),
        "validate should fail under forced lock contention"
    );

    let diagnostics_dir = dir
        .join(".decapod")
        .join("managed")
        .join("artifacts")
        .join("diagnostics")
        .join("validate");
    let artifact_path = fs::read_dir(&diagnostics_dir)
        .expect("read diagnostics dir")
        .find_map(|entry| {
            let path = entry.ok()?.path();
            (path.extension().and_then(|s| s.to_str()) == Some("json")).then_some(path)
        })
        .expect("at least one diagnostics artifact");

    let raw = fs::read_to_string(&artifact_path).expect("read diagnostics artifact");
    let payload: Value = serde_json::from_str(&raw).expect("parse diagnostics artifact");
    assert_eq!(payload["kind"], "validate_diagnostic");
    assert_eq!(payload["op"], "validate");
    assert_eq!(payload["reason_code"], "timeout_acquiring_lock");

    let object = payload.as_object().expect("diagnostics payload object");
    let forbidden_keys = [
        "hostname", "username", "env", "cwd", "path", "pid", "command",
    ];
    for key in forbidden_keys {
        assert!(
            !object.contains_key(key),
            "diagnostics payload must not contain forbidden key '{key}'"
        );
    }

    let forbidden_patterns = [
        "/home/",
        "C:/",
        "USER=",
        "HOSTNAME=",
        "PATH=",
        "DECAPOD_SESSION_PASSWORD",
    ];
    for pat in forbidden_patterns {
        assert!(
            !raw.contains(pat),
            "diagnostics payload must not contain forbidden pattern '{pat}'"
        );
    }

    let run_id = payload["run_id"].as_str().expect("run_id string");
    assert_eq!(run_id.len(), 32, "run_id must be 128-bit hex");
    assert!(
        run_id.chars().all(|c| c.is_ascii_hexdigit()),
        "run_id must be lower/upper hex only"
    );
    assert!(
        !run_id.contains('-'),
        "run_id must be non-ULID/non-hyphenated to avoid inferential timestamp encoding"
    );
}

#[test]
fn validate_smoke_runtime_is_bounded_without_contention() {
    // Time the bounded project prerequisite stage; full CI has its own execution budget.
    // This prerequisite result is not full publication-readiness proof.

    let (_tmp, dir, _) = setup_repo();
    // Unknown agents are deliberately re-enrolled on every command. Measure
    // repeat validation with an established identity, rather than charging the
    // enrollment funnel to every iteration of this steady-state runtime bound.
    let agent = "validation-runtime-smoke";
    let acquire = run_decapod(
        &dir,
        &["session", "acquire"],
        &[("DECAPOD_AGENT_ID", agent)],
    );
    assert!(acquire.status.success(), "establish smoke session");
    let password = String::from_utf8_lossy(&acquire.stdout)
        .lines()
        .find_map(|line| line.strip_prefix("Password: ").map(str::trim))
        .expect("smoke session password")
        .to_owned();
    let mut durations_ms = Vec::new();

    for iteration in 1..=3 {
        let start = Instant::now();
        let output = run_decapod(
            &dir,
            &["govern", "project-check", "--format", "json"],
            &[
                ("DECAPOD_AGENT_ID", agent),
                ("DECAPOD_SESSION_PASSWORD", &password),
                ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
                ("DECAPOD_VALIDATE_TIMEOUT_SECS", "10"),
            ],
        );
        let elapsed = start.elapsed().as_millis() as u64;
        durations_ms.push(elapsed);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !stderr.contains("session: auto-acquired"),
            "steady-state probe must reuse its established session: {stderr}"
        );
        if let Ok(payload) = serde_json::from_slice::<Value>(&output.stdout) {
            let report = &payload["report"];
            eprintln!(
                "validate iteration {iteration}: wall={elapsed}ms report={}ms gate_timings={}",
                report["elapsed_ms"], report["gate_timings"]
            );
        }
        assert!(
            output.status.success(),
            "validate should pass without forced contention; stdout:\n{stdout}\nstderr:\n{stderr}"
        );
        assert!(
            elapsed < 10_000,
            "validate iteration {iteration} exceeded bounded smoke threshold: {elapsed}ms; stdout:\n{stdout}\nstderr:\n{stderr}"
        );
    }

    let total: u64 = durations_ms.iter().sum();
    assert!(
        total < 20_000,
        "three sequential validates should stay within bounded aggregate runtime; got {total}ms, per-run {durations_ms:?}"
    );
}

#[test]
fn stale_accepted_base_reconciliation_cli_roundtrip() {
    use decapod::core::init_reconciliation::discover_source_inventory;
    use decapod::core::proof::ProofDef;
    use decapod::core::repository_profile::{
        RepositoryContract, RepositoryExecution, command_contract_digest,
    };
    use std::collections::BTreeMap;

    let tmp = TempDir::new().expect("tmpdir");
    // Build a minimal PATH excluding container runtimes (`podman`, `docker`) so
    // `todo claim`/`workspace ensure` never initialize rootless overlay storage under
    // disposable `$HOME` in CI sandboxes (where subordinate UIDs break `build_lifecycle` cleanup).
    let safe_bin = tmp.path().join("safe-bin");
    fs::create_dir_all(&safe_bin).unwrap();
    #[cfg(unix)]
    if let Some(orig_path) = std::env::var_os("PATH") {
        let search_dirs: Vec<_> = std::env::split_paths(&orig_path).collect();
        for tool in [
            "git", "bash", "sh", "python3", "date", "dirname", "basename", "mktemp", "rm", "cp",
            "mv", "cat", "tr", "sed", "awk", "grep", "printf", "true", "env", "pwd", "mkdir",
            "chmod", "head", "tail", "wc", "sort", "uname", "touch", "ln", "ls", "sleep", "cut",
            "find",
        ] {
            for dir in &search_dirs {
                let candidate = dir.join(tool);
                if candidate.is_file() {
                    let link_path = safe_bin.join(tool);
                    if !link_path.exists() {
                        let _ = std::os::unix::fs::symlink(&candidate, &link_path);
                    }
                    break;
                }
            }
        }
    }
    let safe_path = if cfg!(unix) {
        safe_bin.to_string_lossy().into_owned()
    } else {
        std::env::var("PATH").unwrap_or_default()
    };
    let run_safe = |cwd: &Path, args: &[&str], extra_envs: &[(&str, &str)]| {
        let mut envs = Vec::with_capacity(extra_envs.len() + 1);
        envs.extend_from_slice(extra_envs);
        envs.push(("PATH", safe_path.as_str()));
        run_decapod(cwd, args, &envs)
    };

    let upstream = tmp.path().join("upstream.git");
    let dir = tmp.path().join("repo");
    fs::create_dir_all(&upstream).unwrap();
    fs::create_dir_all(&dir).unwrap();

    let git = |cwd: &Path, args: &[&str]| {
        let out = Command::new("git")
            .current_dir(cwd)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env_remove("GIT_COMMON_DIR")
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

    git(&upstream, &["init", "--bare"]);
    git(&dir, &["init", "-b", "master"]);
    git(&dir, &["config", "user.name", "Validation Fixture"]);
    git(
        &dir,
        &["config", "user.email", "validation@example.invalid"],
    );

    let init_out = run_safe(
        &dir,
        &[
            "init",
            "--force",
            "--backend",
            "sqlite",
            "--product-summary",
            "Stale base reconciliation CLI regression fixture.",
        ],
        &[],
    );
    assert!(
        init_out.status.success(),
        "decapod init failed: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );

    fs::create_dir_all(dir.join("scripts")).unwrap();
    fs::write(dir.join("scripts/check.sh"), "#!/bin/sh\necho ok\n").unwrap();

    let commands = vec![ProofDef {
        name: "shell-check".into(),
        command: "/bin/sh".into(),
        args: vec!["scripts/check.sh".into()],
        description: "Run shell check".into(),
        required: true,
    }];
    let mut toolchain_files = BTreeMap::new();
    toolchain_files.insert("sh".into(), "/bin/sh".into());
    let mut executions = BTreeMap::new();
    executions.insert(
        "shell-check".into(),
        RepositoryExecution {
            program: "/bin/sh".into(),
            toolchain_files,
            platforms: BTreeMap::new(),
            environment: BTreeMap::new(),
            directory: ".".into(),
            timeout_seconds: 60,
        },
    );
    let discovered_workflows: Vec<decapod::core::repository_profile::SourceCoverage> =
        discover_source_inventory(&dir)
            .expect("discover initial inventory")
            .files
            .into_keys()
            .filter(|path| {
                path.starts_with(".github/workflows/")
                    && (path.ends_with(".yml") || path.ends_with(".yaml"))
            })
            .map(|source| decapod::core::repository_profile::SourceCoverage {
                source,
                commands: vec!["shell-check".into()],
                ci_only: false,
                reason: None,
            })
            .collect();
    let mut contract = RepositoryContract {
        canonical_local_target: false,
        reviewed_commands_digest: String::new(),
        source_coverage: discovered_workflows,
        executions,
        targets: BTreeMap::new(),
        non_verification_paths: Vec::new(),
    };
    contract.reviewed_commands_digest =
        command_contract_digest(&commands, &contract).expect("command contract digest");

    let write_config = |repo_root: &Path, digest: &str| {
        let mut root_table: toml::map::Map<String, toml::Value> =
            toml::from_str(&fs::read_to_string(repo_root.join(".decapod/config.toml")).unwrap())
                .unwrap();
        let repo_table = root_table
            .entry("repo")
            .or_insert_with(|| toml::Value::Table(Default::default()))
            .as_table_mut()
            .unwrap();
        repo_table.insert("base_branch".into(), toml::Value::String("master".into()));
        let custody_table = root_table
            .entry("custody")
            .or_insert_with(|| toml::Value::Table(Default::default()))
            .as_table_mut()
            .unwrap();
        custody_table.insert("isolation".into(), toml::Value::String("worktree".into()));
        let proof_table = root_table
            .entry("proof")
            .or_insert_with(|| toml::Value::Table(Default::default()))
            .as_table_mut()
            .unwrap();
        proof_table.insert(
            "commands".into(),
            toml::Value::try_from(&commands).expect("serialize proof commands"),
        );
        proof_table.insert(
            "repository_contract".into(),
            toml::Value::try_from(&contract).expect("serialize repository contract"),
        );
        let profile = decapod::core::readiness_profile::ProfileDeclaration {
            id: "repo.pr-readiness.v1".into(),
            reviewed_sources_digest: digest.to_owned(),
        };
        proof_table.insert(
            "required_profile".into(),
            toml::Value::try_from(&profile).expect("serialize required profile"),
        );
        fs::write(
            repo_root.join(".decapod/config.toml"),
            toml::to_string_pretty(&root_table).unwrap(),
        )
        .unwrap();
    };

    // Seed origin/master with a stale reviewed_sources_digest while scripts/check.sh already exists.
    let stale_digest = format!("sha256:{}", "0".repeat(64));
    write_config(&dir, &stale_digest);
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-m", "base with stale digest"]);
    git(
        &dir,
        &["remote", "add", "origin", upstream.to_str().unwrap()],
    );
    git(&dir, &["push", "-u", "origin", "master"]);

    let agent = "test-agent";
    let acquire = run_safe(
        &dir,
        &["session", "acquire"],
        &[
            ("DECAPOD_AGENT_ID", agent),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(acquire.status.success(), "session acquire failed");
    let password = String::from_utf8_lossy(&acquire.stdout)
        .lines()
        .find_map(|line| line.strip_prefix("Password: ").map(str::trim))
        .expect("session password")
        .to_owned();

    let add_out = run_safe(
        &dir,
        &["todo", "add", "--format", "json", "Reconcile stale base"],
        &[
            ("DECAPOD_AGENT_ID", agent),
            ("DECAPOD_SESSION_PASSWORD", &password),
        ],
    );
    assert!(
        add_out.status.success(),
        "todo add failed: {}",
        String::from_utf8_lossy(&add_out.stderr)
    );
    let task_id = serde_json::from_slice::<Value>(&add_out.stdout).expect("todo add json")["id"]
        .as_str()
        .expect("task id")
        .to_owned();

    let claim_out = run_safe(
        &dir,
        &["todo", "claim", "--id", &task_id],
        &[
            ("DECAPOD_AGENT_ID", agent),
            ("DECAPOD_SESSION_PASSWORD", &password),
        ],
    );
    assert!(
        claim_out.status.success(),
        "todo claim failed: {}",
        String::from_utf8_lossy(&claim_out.stderr)
    );

    let ensure_out = run_safe(
        &dir,
        &[
            "workspace",
            "ensure",
            "--branch",
            &format!("agent/{agent}/{task_id}-reconcile"),
        ],
        &[
            ("DECAPOD_AGENT_ID", agent),
            ("DECAPOD_SESSION_PASSWORD", &password),
        ],
    );
    assert!(
        ensure_out.status.success(),
        "workspace ensure failed: {}\n{}",
        String::from_utf8_lossy(&ensure_out.stdout),
        String::from_utf8_lossy(&ensure_out.stderr)
    );
    let ensure_json: Value = serde_json::from_slice(&ensure_out.stdout).expect("ensure json");
    let wt = PathBuf::from(
        ensure_json["worktree_path"]
            .as_str()
            .or_else(|| ensure_json["git"]["worktree_path"].as_str())
            .expect("worktree_path in workspace ensure output"),
    );

    // Candidate reconciles reviewed_sources_digest without changing any inventoried files.
    let actual_digest = discover_source_inventory(&wt)
        .expect("discover inventory")
        .digest()
        .expect("inventory digest");
    assert_ne!(actual_digest, stale_digest);
    write_config(&wt, &actual_digest);
    let intent_path = wt.join(".decapod/managed/specs/INTENT.md");
    let mut intent = fs::read_to_string(&intent_path).unwrap();
    intent.push_str("\n## Reconcile stale digest\n\nReconciled reviewed_sources_digest.\n");
    fs::write(&intent_path, intent).unwrap();
    let refresh_out = run_safe(
        &wt,
        &["rpc", "--op", "specs.refresh"],
        &[
            ("DECAPOD_AGENT_ID", agent),
            ("DECAPOD_SESSION_PASSWORD", &password),
        ],
    );
    assert!(refresh_out.status.success(), "specs.refresh failed");
    git(&wt, &["add", "-A"]);
    git(
        &wt,
        &["commit", "-m", "reconcile stale reviewed_sources_digest"],
    );

    let ok_out = run_safe(
        &wt,
        &["govern", "project-check", "--format", "json"],
        &[
            ("DECAPOD_AGENT_ID", agent),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    let ok_stdout = String::from_utf8_lossy(&ok_out.stdout);
    let ok_stderr = String::from_utf8_lossy(&ok_out.stderr);
    assert!(
        ok_out.status.success(),
        "expected stale accepted-base reconciliation project-check to pass; stdout:\n{ok_stdout}\nstderr:\n{ok_stderr}"
    );
    assert!(
        !ok_stderr.contains("Validation Rules Gate: not in a governed agent workspace"),
        "expected Validation Rules Gate to execute in worktree; stderr:\n{ok_stderr}"
    );

    // Modifying a proof script while keeping all accepted obligations intact passes
    // Layer A project-check (Layer B dual-root local verification runs both base and
    // candidate verifiers during `decapod validate`), while weakening an accepted
    // command (`required = false` or altering args) fails closed unconditionally (#2294, #1949).
    fs::write(
        wt.join("scripts/check.sh"),
        "#!/bin/sh\necho strengthened\n",
    )
    .unwrap();
    let mutated_digest = discover_source_inventory(&wt)
        .expect("discover mutated inventory")
        .digest()
        .expect("mutated digest");
    write_config(&wt, &mutated_digest);
    git(&wt, &["add", "-A"]);
    git(&wt, &["commit", "-m", "candidate strengthens proof script"]);
    let init_traj_2 = run_safe(
        &wt,
        &[
            "govern",
            "trajectory",
            "init",
            "--run-id",
            "reconcile-dual-root",
            "--task-id",
            &task_id,
            "--original-intent",
            "Reconcile stale base and strengthen proof script",
            "--derived-intent",
            "Verify Layer A accepts non-weakening proof script update",
        ],
        &[
            ("DECAPOD_AGENT_ID", agent),
            ("DECAPOD_SESSION_PASSWORD", &password),
        ],
    );
    assert!(
        init_traj_2.status.success(),
        "trajectory init 2 failed: {}",
        String::from_utf8_lossy(&init_traj_2.stderr)
    );
    git(&wt, &["add", ".decapod/governance.json"]);
    git(&wt, &["commit", "-m", "bind dual-root trajectory"]);

    let dual_root_ok = run_safe(
        &wt,
        &["govern", "project-check", "--format", "json"],
        &[
            ("DECAPOD_AGENT_ID", agent),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        dual_root_ok.status.success(),
        "non-weakening verifier update must pass Layer A project-check for Layer B dual-root verification; stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&dual_root_ok.stdout),
        String::from_utf8_lossy(&dual_root_ok.stderr),
    );

    // Weakening the accepted command (`required = false`), even with a recomputed
    // reviewed_commands_digest, must fail closed at Layer A with ACCEPTED_REPOSITORY_CONTRACT_CHANGED!
    let mut weakened_commands = commands.clone();
    weakened_commands[0].required = false;
    let mut weakened_contract = contract.clone();
    weakened_contract.reviewed_commands_digest =
        command_contract_digest(&weakened_commands, &weakened_contract)
            .expect("weakened command contract digest");
    let cfg_path = wt.join(".decapod/config.toml");
    let mut weakened_root: toml::map::Map<String, toml::Value> =
        toml::from_str(&fs::read_to_string(&cfg_path).unwrap()).unwrap();
    let proof_table = weakened_root
        .get_mut("proof")
        .and_then(|v| v.as_table_mut())
        .unwrap();
    proof_table.insert(
        "commands".into(),
        toml::Value::try_from(&weakened_commands).unwrap(),
    );
    proof_table.insert(
        "repository_contract".into(),
        toml::Value::try_from(&weakened_contract).unwrap(),
    );
    fs::write(&cfg_path, toml::to_string_pretty(&weakened_root).unwrap()).unwrap();
    git(&wt, &["add", "-A"]);
    git(&wt, &["commit", "-m", "candidate weakens required command"]);
    let init_traj_3 = run_safe(
        &wt,
        &[
            "govern",
            "trajectory",
            "init",
            "--run-id",
            "reconcile-weaken-reject",
            "--task-id",
            &task_id,
            "--original-intent",
            "Attempt weakening required command",
            "--derived-intent",
            "Verify Layer A rejects required=false weakening fail-closed",
        ],
        &[
            ("DECAPOD_AGENT_ID", agent),
            ("DECAPOD_SESSION_PASSWORD", &password),
        ],
    );
    assert!(
        init_traj_3.status.success(),
        "trajectory init 3 failed: {}",
        String::from_utf8_lossy(&init_traj_3.stderr)
    );
    git(&wt, &["add", ".decapod/governance.json"]);
    git(&wt, &["commit", "-m", "bind weaken-reject trajectory"]);

    let fail_out = run_safe(
        &wt,
        &["govern", "project-check", "--format", "json"],
        &[
            ("DECAPOD_AGENT_ID", agent),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        !fail_out.status.success(),
        "weakening required command must fail closed"
    );
    let fail_stdout = String::from_utf8_lossy(&fail_out.stdout);
    let fail_stderr = String::from_utf8_lossy(&fail_out.stderr);
    let combined = format!("{fail_stdout}\n{fail_stderr}");
    assert!(
        combined.contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
        "expected ACCEPTED_REPOSITORY_CONTRACT_CHANGED for weakened required command; got:\n{combined}"
    );
}

#[test]
fn single_file_trailer_is_accepted_by_checkpoint_cli() {
    use decapod::core::governance_document::{GOVERNANCE_PATH, checkpoint};

    let (_tmp, root, _) = setup_repo();
    let config_path = root.join(".decapod/config.toml");
    let mut config: toml::Table =
        toml::from_str(&fs::read_to_string(&config_path).unwrap()).unwrap();
    for (section, key, value) in [
        ("repo", "base_branch", "master"),
        ("custody", "isolation", "worktree"),
    ] {
        config
            .entry(section)
            .or_insert_with(|| toml::Value::Table(toml::Table::new()))
            .as_table_mut()
            .unwrap()
            .insert(key.into(), toml::Value::String(value.into()));
    }
    fs::write(&config_path, toml::to_string_pretty(&config).unwrap()).unwrap();
    let git = |cwd: &Path, args: &[&str]| {
        let output = Command::new("git")
            .current_dir(cwd)
            .args([
                "-c",
                "user.name=Validation Fixture",
                "-c",
                "user.email=validation@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-m", "Seed accepted fixture"]);
    let base = git(&root, &["rev-parse", "HEAD"]);
    let agent = "checkpoint-test";
    let session = run_decapod(
        &root,
        &["session", "acquire"],
        &[("DECAPOD_AGENT_ID", agent)],
    );
    assert!(
        session.status.success(),
        "{}",
        String::from_utf8_lossy(&session.stderr)
    );
    let session = String::from_utf8(session.stdout).unwrap();
    let password = session
        .lines()
        .find_map(|line| line.strip_prefix("Password: ").map(str::trim))
        .expect("session password");
    let auth = [
        ("DECAPOD_AGENT_ID", agent),
        ("DECAPOD_SESSION_PASSWORD", password),
        ("DECAPOD_CLAIM_AUTORUN", "0"),
    ];
    let workspace_json = |cwd: &Path, args: &[&str]| {
        let output = run_decapod(cwd, args, &auth);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let task = workspace_json(
        &root,
        &["todo", "add", "--format", "json", "Prove one-file commits"],
    );
    let task = task["id"].as_str().unwrap();
    let claim = workspace_json(&root, &["todo", "claim", "--id", task, "--format", "json"]);
    assert_eq!(claim["status"], "ok");
    let branch = format!("agent/{agent}/{task}-checkpoint-trailer");
    let workspace = workspace_json(&root, &["workspace", "ensure", "--branch", &branch]);
    let worktree = PathBuf::from(workspace["worktree_path"].as_str().unwrap());

    git(&worktree, &["add", "-A"]);
    checkpoint(&worktree, "seed", "Commit the workstream journal", vec![]).unwrap();
    git(&worktree, &["add", GOVERNANCE_PATH]);
    git(
        &worktree,
        &["commit", "-m", "Commit the workstream journal"],
    );
    let parent = git(&worktree, &["rev-parse", "HEAD"]);

    fs::write(worktree.join("implementation.txt"), "one authored file\n").unwrap();
    git(&worktree, &["add", "implementation.txt"]);
    let subject = "Add the implementation file";
    let trailer = run_decapod(
        &worktree,
        &[
            "govern",
            "artifacts",
            "checkpoint",
            "--id",
            "implementation",
            "--summary",
            subject,
            "--trailer",
        ],
        &auth,
    );
    assert!(
        trailer.status.success(),
        "{}",
        String::from_utf8_lossy(&trailer.stderr)
    );
    let trailer = String::from_utf8(trailer.stdout).unwrap();
    assert!(trailer.starts_with("Decapod-Checkpoint: "));
    git(
        &worktree,
        &["commit", "-m", subject, "--trailer", trailer.trim()],
    );
    assert_eq!(
        git(&worktree, &["diff", "--name-only", &parent, "HEAD"]),
        "implementation.txt"
    );
    let verified = run_decapod(
        &worktree,
        &[
            "govern",
            "artifacts",
            "verify-checkpoints",
            "--base-branch",
            &base,
            "--target-base",
            "master",
            "--format",
            "json",
        ],
        &auth,
    );
    assert!(
        verified.status.success(),
        "{}",
        String::from_utf8_lossy(&verified.stderr)
    );
    let report: Value = serde_json::from_slice(&verified.stdout).unwrap();
    assert_eq!(report["history_proven"], true);
    assert_eq!(report["verified_commits"].as_array().unwrap().len(), 2);
}

#[test]
fn project_check_json_timeout_preserves_self_heal_and_typed_blocker() {
    let (_tmp, dir, password) = setup_repo();

    // Mutate OVERRIDE.md so pre-worker self-heal records a real refresh action
    // before the supervised worker hits VALIDATE_TIMEOUT_OR_LOCK under contention.
    let override_path = dir.join(".decapod").join("OVERRIDE.md");
    let mut override_body = fs::read_to_string(&override_path).expect("read OVERRIDE.md");
    override_body.push_str("\n<!-- drift-for-2116-timeout-json-test -->\n");
    fs::write(&override_path, override_body).expect("write drifted OVERRIDE.md");

    let db_path = dir.join(".decapod").join("data").join("decapod.db");
    assert!(db_path.exists(), "todo db should exist before lock test");
    let conn = Connection::open(&db_path).expect("open todo db");
    conn.execute_batch("BEGIN EXCLUSIVE;")
        .expect("acquire exclusive lock");

    let out = run_decapod(
        &dir,
        &[
            "govern",
            "project-check",
            "--refresh-specs",
            "--format",
            "json",
        ],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
            ("DECAPOD_VALIDATE_TIMEOUT_SECS", "2"),
        ],
    );

    conn.execute_batch("ROLLBACK;").expect("release lock");

    assert!(
        !out.status.success(),
        "project-check --format json must still exit nonzero on VALIDATE_TIMEOUT_OR_LOCK"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("VALIDATE_TIMEOUT_OR_LOCK"),
        "stderr must retain typed VALIDATE_TIMEOUT_OR_LOCK marker; got: {stderr}"
    );

    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        !stdout.trim().is_empty(),
        "project-check --format json must emit structured JSON on timeout instead of empty stdout"
    );
    let payload: Value =
        serde_json::from_str(&stdout).expect("stdout must be valid JSON on timeout");
    assert_eq!(payload["status"], "fail");
    assert_eq!(payload["scope"], "project_prerequisites");
    assert_eq!(payload["publication_ready"], false);
    assert_eq!(payload["error_code"], "VALIDATE_TIMEOUT_OR_LOCK");
    assert_eq!(payload["timeout_secs"], 2);
    assert!(
        matches!(
            payload["reason_code"].as_str(),
            Some("timeout_acquiring_lock" | "timeout_running_validations")
        ),
        "unexpected reason_code in timeout JSON: {payload}"
    );
    assert!(
        payload["error"]
            .as_str()
            .is_some_and(|msg| msg.contains("VALIDATE_TIMEOUT_OR_LOCK")),
        "error field should preserve VALIDATE_TIMEOUT_OR_LOCK message: {payload}"
    );
    assert!(
        payload["report"].is_null(),
        "timeout JSON must not fabricate a passing report: {payload}"
    );
    let self_heal = payload["self_heal"]
        .as_array()
        .expect("self_heal must be a JSON array");
    assert!(
        self_heal
            .iter()
            .any(|item| item["action"] == "heal_override_checksum"),
        "completed pre-worker refresh actions must be preserved on timeout; got: {payload}"
    );
}
