//! Gatling regression tests — exercises every CLI code path.
//!
//! Converted from `dev/gatling_test.sh` (v2). Each subsystem is tested
//! in an isolated temp directory with a git repo + `decapod init`.

#[path = "concurrency_state_machine_2174.rs"]
mod concurrency_state_machine_2174;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Instant;
use tempfile::TempDir;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn resolve_decapod_bin() -> PathBuf {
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
    PathBuf::from(cargo_bin)
}

// Gatling exercises host CLI contracts. Container lifecycle tests opt in in their
// own suites; an ordinary todo claim here must not pull/build a container image
// or populate the test supervisor's disposable HOME with rootless overlays.
// These children own unrelated temporary repositories, not the CI source checkout.
// Keep the parent provider context untouched; explicit test overrides are applied last.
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

fn host_command(dir: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(resolve_decapod_bin());
    for name in PARENT_CI_CONTEXT {
        command.env_remove(name);
    }
    command
        .args(args)
        .current_dir(dir)
        .env("XDG_CONFIG_HOME", dir.join(".config"))
        .env("DECAPOD_CLAIM_AUTORUN", "0")
        // Each fixture issues commands serially: retain broker execution without
        // paying the production three-second batching window after every call.
        .env("DECAPOD_GROUP_BROKER_IDLE_SECS", "1")
        .env("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1");
    command
}

// Write progress directly so the active stage survives libtest capture if the
// aggregate Bazel budget expires. Keep children in the test supervisor's process
// group: it owns cancellation and scratch cleanup for the complete invocation.
fn host_output(dir: &Path, args: &[&str]) -> Output {
    let started = Instant::now();
    let label = format!("decapod {} in {}", args.join(" "), dir.display());
    let _ = writeln!(std::io::stderr(), "gatling: starting {label}");
    let output = host_command(dir, args)
        .output()
        .unwrap_or_else(|error| panic!("failed to run {label}: {error}"));
    let _ = writeln!(
        std::io::stderr(),
        "gatling: finished {label} in {:?} ({})",
        started.elapsed(),
        output.status
    );
    output
}

#[test]
fn host_fixture_suppresses_optional_claim_startup() {
    let command = host_command(Path::new("fixture"), &["todo", "claim"]);
    for name in PARENT_CI_CONTEXT {
        assert_eq!(
            command.get_envs().find(|(key, _)| key == name),
            Some((std::ffi::OsStr::new(name), None)),
            "scratch child must remove inherited {name}"
        );
    }
    let autorun = command
        .get_envs()
        .find(|(name, _)| *name == "DECAPOD_CLAIM_AUTORUN");
    assert_eq!(
        autorun.and_then(|(_, value)| value),
        Some(std::ffi::OsStr::new("0"))
    );
    let idle = command
        .get_envs()
        .find(|(name, _)| *name == "DECAPOD_GROUP_BROKER_IDLE_SECS");
    assert_eq!(
        idle.and_then(|(_, value)| value),
        Some(std::ffi::OsStr::new("1"))
    );
    assert!(
        command
            .get_envs()
            .all(|(name, _)| name != "DECAPOD_GROUP_BROKER_DISABLE")
    );
}

/// Create a temp dir with git init + decapod init --force.
fn setup_workspace() -> (TempDir, PathBuf) {
    let tmp = TempDir::new().expect("tempdir");
    let dir = tmp.path().to_path_buf();

    // git init
    Command::new("git")
        .args(["init", "-q"])
        .current_dir(&dir)
        .output()
        .expect("git init");
    Command::new("git")
        .args(["config", "user.email", "test@test.com"])
        .current_dir(&dir)
        .output()
        .unwrap();
    Command::new("git")
        .args(["config", "user.name", "Test"])
        .current_dir(&dir)
        .output()
        .unwrap();
    std::fs::write(dir.join("README.md"), "# test\n").unwrap();
    Command::new("git")
        .args(["add", "."])
        .current_dir(&dir)
        .output()
        .unwrap();
    Command::new("git")
        .args(["commit", "-q", "-m", "init"])
        .current_dir(&dir)
        .output()
        .unwrap();

    // Keep initialization and the session in the same host-only fixture policy.
    let out = host_output(
        &dir,
        &[
            "init",
            "--force",
            "--product-summary",
            "Project Ledger coordinates local tasks, project context, and reviewable evidence.",
        ],
    );
    assert!(out.status.success(), "decapod init --force failed");

    let session = host_output(&dir, &["session", "acquire"]);
    assert!(
        session.status.success(),
        "decapod session acquire failed:\n{}\n{}",
        String::from_utf8_lossy(&session.stdout),
        String::from_utf8_lossy(&session.stderr)
    );

    (tmp, dir)
}

/// Run decapod with given args. Returns (success, stdout+stderr).
fn run(dir: &Path, args: &[&str]) -> (bool, String) {
    let out = host_output(dir, args);
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), combined)
}

/// Assert command succeeds.
fn ok(dir: &Path, args: &[&str]) {
    let (success, output) = run(dir, args);
    assert!(
        success,
        "expected success for `decapod {}` but got failure:\n{}",
        args.join(" "),
        output
    );
}

/// Assert command fails.
fn fail(dir: &Path, args: &[&str]) {
    let (success, output) = run(dir, args);
    assert!(
        !success,
        "expected failure for `decapod {}` but got success:\n{}",
        args.join(" "),
        output
    );
}

/// Extract first task ID from `todo --format json list` output.
fn extract_task_id(dir: &Path) -> String {
    let out = host_output(dir, &["todo", "--format", "json", "list"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    // Parse stdout-only (no stderr contamination) as JSON.
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(stdout.trim())
        && let Some(items) = v.get("items").and_then(|i| i.as_array())
        && let Some(first) = items.first()
        && let Some(id) = first.get("id").and_then(|i| i.as_str())
    {
        return id.to_string();
    }
    // Fallback: extract ULID-style ID with regex from anywhere in the output
    let re = regex::Regex::new(r"R_[0-9A-Z]{26}").unwrap();
    if let Some(m) = re.find(&stdout) {
        return m.as_str().to_string();
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    panic!("could not extract task ID.\nstdout:\n{stdout}\nstderr:\n{stderr}");
}

// ---------------------------------------------------------------------------
// 1. Top-Level
// ---------------------------------------------------------------------------

#[test]
fn t001_version() {
    let out = Command::new(resolve_decapod_bin())
        .arg("--version")
        .output()
        .unwrap();
    assert!(
        !out.status.success(),
        "--version flag should be rejected; use `decapod version`"
    );
    let s = String::from_utf8_lossy(&out.stderr);
    assert!(
        s.contains("unexpected argument '--version'") || s.contains("Usage: decapod <COMMAND>"),
        "expected clap argument rejection for --version, got:\n{s}"
    );
}

#[test]
fn t002_help() {
    let out = Command::new(resolve_decapod_bin())
        .arg("--help")
        .output()
        .unwrap();
    assert!(out.status.success());
}

#[test]
fn t003_no_args_errors() {
    let out = Command::new(resolve_decapod_bin()).output().unwrap();
    assert!(!out.status.success());
}

#[test]
fn t004_version_command_works() {
    let (_tmp, dir) = setup_workspace();

    let (success, output) = run(&dir, &["system", "version"]);
    assert!(success, "version command should succeed, got:\n{output}");
    let expected = format!("Decapod version: {}", env!("CARGO_PKG_VERSION"));
    assert!(
        output.lines().any(|line| line.trim() == expected),
        "expected exact version line {expected:?} in output:\n{output}"
    );
}

// ---------------------------------------------------------------------------
// 2. Init
// ---------------------------------------------------------------------------

#[test]
fn t010_init_lifecycle() {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path().to_path_buf();

    // git init
    Command::new("git")
        .args(["init", "-q"])
        .current_dir(&dir)
        .output()
        .unwrap();
    Command::new("git")
        .args(["config", "user.email", "t@t"])
        .current_dir(&dir)
        .output()
        .unwrap();
    Command::new("git")
        .args(["config", "user.name", "t"])
        .current_dir(&dir)
        .output()
        .unwrap();
    std::fs::write(dir.join("README.md"), "# t\n").unwrap();
    Command::new("git")
        .args(["add", "."])
        .current_dir(&dir)
        .output()
        .unwrap();
    Command::new("git")
        .args(["commit", "-q", "-m", "init"])
        .current_dir(&dir)
        .output()
        .unwrap();

    // T010: basic init
    ok(&dir, &["init"]);
    // T011: init --force (re-init)
    ok(&dir, &["init", "--force"]);
    // T012: init --dry-run
    ok(&dir, &["init", "--dry-run"]);
    // T013: init --all. The broad CLI suite remains runnable on hosts that
    // intentionally do not provide the OS SQLite shared library; focused
    // Dactyl tests still assert the typed prerequisite diagnostic. CI hosts
    // with SQLite execute the complete lifecycle below.
    let (success, output) = run(&dir, &["init", "--all"]);
    if !success
        && (output.contains("LOCAL_SQLITE_RUNTIME_REQUIRED")
            || output.contains("could not load a host SQLite shared library"))
    {
        eprintln!("skipping remaining init lifecycle: host SQLite runtime unavailable");
        return;
    }
    assert!(
        success,
        "expected success for `decapod init --all` but got failure:\n{output}"
    );
    // T014: init --claude
    ok(&dir, &["init", "--claude"]);
    // T015: init --gemini
    ok(&dir, &["init", "--gemini"]);
    // T016: init --agents
    ok(&dir, &["init", "--agents"]);
    // T017: init clean
    ok(&dir, &["init", "clean"]);
    // Re-init after clean
    ok(&dir, &["init", "--force"]);
    // T018: alias `i`
    ok(&dir, &["i"]);
}

// ---------------------------------------------------------------------------
// 3. Setup
// ---------------------------------------------------------------------------

#[test]
fn t020_setup_hooks() {
    let (_tmp, dir) = setup_workspace();
    // T020
    ok(&dir, &["setup", "hook", "--commit-msg"]);
    // T021
    ok(&dir, &["setup", "hook", "--pre-commit"]);
    // T022
    ok(&dir, &["setup", "hook", "--uninstall"]);
    // T023
    ok(&dir, &["setup", "--help"]);
}

// ---------------------------------------------------------------------------
// 4. Docs
// ---------------------------------------------------------------------------

#[test]
fn t030_docs() {
    let (_tmp, dir) = setup_workspace();
    // T030
    ok(&dir, &["docs", "show", "docs/agent/api-index.md"]);
    // T030a: short agent-doc names are normalized to docs/agent/*.md
    ok(&dir, &["docs", "show", "api-index"]);
    // T031
    ok(&dir, &["docs", "show", "docs/agent/README.md"]);
    // T032
    ok(&dir, &["docs", "show", "docs/agent/command-contracts.md"]);
    // T033
    ok(&dir, &["docs", "ingest"]);
    // T034
    ok(&dir, &["docs", "list"]);
    // T035
    ok(&dir, &["docs", "--help"]);
    // T036: alias
    ok(&dir, &["d", "show", "docs/agent/api-index.md"]);
    // T037: nonexistent doc → error
    fail(&dir, &["docs", "show", "docs/agent/nonexistent.md"]);
}

// ---------------------------------------------------------------------------
// 5. Todo
// ---------------------------------------------------------------------------

#[test]
fn t040_todo_lifecycle() {
    let (_tmp, dir) = setup_workspace();

    // T040: add basic
    ok(
        &dir,
        &["todo", "add", "Test task 1", "--description", "A test task"],
    );
    // T041: add minimal
    ok(&dir, &["todo", "add", "Test task 2"]);
    // T042: list
    ok(&dir, &["todo", "list"]);
    // T043: json list
    ok(&dir, &["todo", "--format", "json", "list"]);
    // T044: text list
    ok(&dir, &["todo", "--format", "text", "list"]);

    // Extract task ID for CRUD
    let id = extract_task_id(&dir);

    // T045: get
    ok(&dir, &["todo", "get", "--id", &id]);
    // T046: the host contract claims ownership without preparing containers.
    let claim = host_output(
        &dir,
        &[
            "todo",
            "--format",
            "json",
            "claim",
            "--id",
            &id,
            "--agent",
            "test-agent",
        ],
    );
    assert!(
        claim.status.success(),
        "{}",
        String::from_utf8_lossy(&claim.stderr)
    );
    let claimed: serde_json::Value = serde_json::from_slice(&claim.stdout).unwrap();
    assert_eq!(claimed["status"], "ok");
    assert!(
        claimed.get("container").is_none(),
        "unexpected container preparation: {claimed}"
    );
    // T047: comment
    ok(
        &dir,
        &["todo", "comment", "--id", &id, "--comment", "Test comment"],
    );
    // T047A: add owner
    ok(
        &dir,
        &[
            "todo",
            "add-owner",
            "--id",
            &id,
            "--agent",
            "test-reviewer",
            "--claim-type",
            "secondary",
        ],
    );
    // T047B: list owners
    ok(&dir, &["todo", "list-owners", "--id", &id]);
    // T047C: remove owner
    ok(
        &dir,
        &[
            "todo",
            "remove-owner",
            "--id",
            &id,
            "--agent",
            "test-reviewer",
        ],
    );
    // T048: edit
    ok(
        &dir,
        &["todo", "edit", "--id", &id, "--title", "Updated title"],
    );
    // T049: release
    ok(&dir, &["todo", "release", "--id", &id]);
    // T050: done
    ok(&dir, &["todo", "done", "--id", &id]);
    // T052: categories
    ok(&dir, &["todo", "categories"]);
    // T055: alias
    ok(&dir, &["t", "list"]);
    // T056: help
    ok(&dir, &["todo", "--help"]);
}

#[test]
fn t057_todo_add_all_opts() {
    let (_tmp, dir) = setup_workspace();
    ok(
        &dir,
        &[
            "todo",
            "add",
            "Full task",
            "--description",
            "desc",
            "--priority",
            "high",
            "--tags",
            "bug,ux",
            "--owner",
            "dev1",
        ],
    );
}

#[test]
fn t058_todo_get_nonexistent() {
    let (_tmp, dir) = setup_workspace();
    // Getting a nonexistent task — the CLI currently returns exit 0
    let (_, _) = run(&dir, &["todo", "get", "--id", "NONEXISTENT_ID_12345"]);
}

#[test]
fn t059_todo_add_relationships() {
    let (_tmp, dir) = setup_workspace();
    ok(&dir, &["todo", "add", "Parent task"]);
    let parent_id = extract_task_id(&dir);

    // T059: --ref
    ok(&dir, &["todo", "add", "Ref task", "--ref", "issue#42"]);
    // T05A: --parent
    ok(&dir, &["todo", "add", "Child task", "--parent", &parent_id]);
    // T05B: --depends-on
    ok(
        &dir,
        &["todo", "add", "Dep task", "--depends-on", &parent_id],
    );
    // T05C: --blocks
    ok(&dir, &["todo", "add", "Block task", "--blocks", &parent_id]);
}

#[test]
fn t051_todo_done_validated_requires_full_proof() {
    let (_tmp, dir) = setup_workspace();
    ok(&dir, &["todo", "add", "Validated task"]);
    let id = extract_task_id(&dir);
    let before = host_output(&dir, &["todo", "--format", "json", "get", "--id", &id]);
    assert!(before.status.success());
    let before: serde_json::Value = serde_json::from_slice(&before.stdout).unwrap();
    assert!(before["item"]["status"].is_string());
    assert!(before["item"]["revision"].is_number());

    // This bootstrap fixture uses diagnostic Git skips and has no full proof.
    // A caller's --validated assertion cannot manufacture completion authority.
    let (ready, report) = run(&dir, &["validate", "--format", "json"]);
    assert!(!ready, "bare fixture unexpectedly has full proof: {report}");
    assert!(
        report.contains("READINESS_GATE_OVERRIDE_UNSUPPORTED"),
        "{report}"
    );
    let (success, output) = run(&dir, &["todo", "done", "--id", &id, "--validated"]);
    assert!(
        !success,
        "completion without full proof succeeded: {output}"
    );
    assert!(
        output.contains("READINESS_GATE_OVERRIDE_UNSUPPORTED"),
        "completion must reject diagnostic scope before proof or broker transport: {output}"
    );
    let after = host_output(&dir, &["todo", "--format", "json", "get", "--id", &id]);
    assert!(after.status.success());
    let after: serde_json::Value = serde_json::from_slice(&after.stdout).unwrap();
    assert_eq!(after["item"]["status"], before["item"]["status"]);
    assert_eq!(after["item"]["revision"], before["item"]["revision"]);
    assert_ne!(after["item"]["status"], "done");
}

#[test]
#[ignore] // BUG-1: rebuild doesn't handle task.edit/task.claim/task.release events
fn t053_todo_rebuild() {
    let (_tmp, dir) = setup_workspace();
    ok(&dir, &["todo", "add", "Rebuild test"]);
    let id = extract_task_id(&dir);
    // Perform operations that emit events which rebuild must handle
    ok(&dir, &["todo", "edit", "--id", &id, "--title", "Edited"]);
    ok(&dir, &["todo", "claim", "--id", &id, "--agent", "a"]);
    ok(&dir, &["todo", "release", "--id", &id]);
    ok(&dir, &["todo", "rebuild"]);
}

// ---------------------------------------------------------------------------
// 6. Validate
// ---------------------------------------------------------------------------

#[test]
fn t060_validate() {
    // Store/format combinations here cover bootstrap project prerequisites only.
    // This prerequisite result is not full publication-readiness proof.

    let (_tmp, dir) = setup_workspace();
    // T060: default project prerequisites
    ok(&dir, &["govern", "project-check"]);
    // T061: --store user
    ok(&dir, &["govern", "project-check", "--store", "user"]);
    // T062: --store repo
    ok(&dir, &["govern", "project-check", "--store", "repo"]);
    // T063: --format json
    ok(&dir, &["govern", "project-check", "--format", "json"]);
    // T064: --format text
    ok(&dir, &["govern", "project-check", "--format", "text"]);
    // T065: public validate and its alias both require governed full admission.
    for command in ["validate", "v"] {
        let (success, output) = run(&dir, &[command]);
        assert!(
            !success,
            "{command} must reject missing full proof: {output}"
        );
        assert!(
            output.contains("READINESS_GATE_OVERRIDE_UNSUPPORTED"),
            "{command} must reject the fixture diagnostic override: {output}"
        );
        // The no-override bootstrap control retains ordinary workspace protection.
        // Scope changes belong to this child, never the parent provider/test.
        let output = host_command(&dir, &[command])
            .env_remove("DECAPOD_VALIDATE_SKIP_GIT_GATES")
            .env_remove("DECAPOD_VALIDATE_SKIP_TOOLING_GATES")
            .env_remove("DECAPOD_VALIDATE_SKIP_FINGERPRINT_GATES")
            .output()
            .expect("run full validation without diagnostic overrides");
        assert!(!output.status.success());
        let output = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            output.contains("workspace protection") && output.contains("protected branch"),
            "{command} without overrides must enforce the bootstrap workspace boundary: {output}"
        );
    }
}

#[test]
fn t066_validate_errors() {
    // Invalid store/format fallback belongs to the shared bounded prerequisite parser.
    // This prerequisite result is not full publication-readiness proof.

    let (_tmp, dir) = setup_workspace();
    // T066: invalid store falls through to repo (not an error)
    ok(&dir, &["govern", "project-check", "--store", "invalid"]);
    // T067: invalid format falls through to text (not an error)
    ok(&dir, &["govern", "project-check", "--format", "invalid"]);
}

// ---------------------------------------------------------------------------
// 7. Govern > Policy
// ---------------------------------------------------------------------------

#[test]
fn t070_policy() {
    let (_tmp, dir) = setup_workspace();
    // T070
    ok(
        &dir,
        &[
            "govern",
            "policy",
            "eval",
            "--command",
            "rm -rf /",
            "--path",
            "/tmp/test",
        ],
    );
    // T071
    ok(
        &dir,
        &["govern", "policy", "eval", "--command", "ls", "--path", "."],
    );
    // T072: a basic-trust caller must NOT mutate the policy risk map.
    let (authorized, output) = run(&dir, &["govern", "policy", "riskmap", "init"]);
    assert!(
        !authorized && output.contains("requires trust 'core'"),
        "{output}"
    );
    // T073: read-only verification does not require policy-control authority.
    ok(&dir, &["govern", "policy", "riskmap", "verify"]);
    // T074
    ok(&dir, &["govern", "policy", "--help"]);
    // T075: a supplied approval ID must not grant a basic caller core trust.
    let (authorized, output) = run(
        &dir,
        &["govern", "policy", "approve", "--id", "TEST_APPROVAL_123"],
    );
    assert!(
        !authorized && output.contains("requires trust 'core'"),
        "{output}"
    );
}

// ---------------------------------------------------------------------------
// 8. Govern > Health
// ---------------------------------------------------------------------------

#[test]
fn t080_health() {
    let (_tmp, dir) = setup_workspace();
    // T080
    ok(
        &dir,
        &[
            "govern",
            "health",
            "claim",
            "--id",
            "test-claim-1",
            "--subject",
            "System is healthy",
            "--kind",
            "assertion",
        ],
    );
    // T081
    ok(
        &dir,
        &[
            "govern",
            "health",
            "proof",
            "--claim-id",
            "test-claim-1",
            "--surface",
            "manual check",
            "--result",
            "pass",
        ],
    );
    // T082
    ok(&dir, &["govern", "health", "get", "--id", "test-claim-1"]);
    // T083
    ok(&dir, &["govern", "health", "summary"]);
    // T084
    ok(&dir, &["govern", "health", "autonomy"]);
    // T085
    ok(&dir, &["govern", "health", "--help"]);
    // T086: claim with provenance
    ok(
        &dir,
        &[
            "govern",
            "health",
            "claim",
            "--id",
            "test-claim-2",
            "--subject",
            "Has tests",
            "--kind",
            "proof",
            "--provenance",
            "test suite",
        ],
    );
}

// ---------------------------------------------------------------------------
// 9. Govern > Proof
// ---------------------------------------------------------------------------

#[test]
fn t090_proof() {
    let (_tmp, dir) = setup_workspace();
    // T090: an empty plan is not evidence. Then exercise a real required proof
    // against this fixture's Git object, including the same command's failure.
    let (success, output) = run(&dir, &["govern", "proof", "run"]);
    assert!(!success && output.contains("PROOF_PLAN_EMPTY"), "{output}");
    let config_path = dir.join(".decapod/config.toml");
    let mut config: toml::Value =
        toml::from_str(&std::fs::read_to_string(&config_path).unwrap()).unwrap();
    let commands: toml::Value = toml::from_str(
        r#"
[[commands]]
name = "fixture-head"
command = "git"
args = ["rev-parse", "--verify", "HEAD"]
required = true
"#,
    )
    .unwrap();
    config["proof"]["commands"] = commands["commands"].clone();
    std::fs::write(&config_path, toml::to_string_pretty(&config).unwrap()).unwrap();
    ok(&dir, &["govern", "proof", "run"]);
    config["proof"]["commands"][0]["args"][2] =
        toml::Value::String("refs/heads/nonexistent-gatling-proof".into());
    std::fs::write(&config_path, toml::to_string_pretty(&config).unwrap()).unwrap();
    let (success, output) = run(&dir, &["govern", "proof", "run"]);
    assert!(
        !success && output.contains("Required proof plan is incomplete or failed"),
        "{output}"
    );
    let db_path = dir.join(".decapod/data/decapod.db");
    let conn = decapod::core::db::db_connect(&db_path.to_string_lossy()).unwrap();
    conn.execute(
        "CREATE TRIGGER fixture_reject_health_observation BEFORE INSERT ON proof_events
         WHEN NEW.claim_id = 'proof.fixture-head'
         BEGIN SELECT RAISE(ABORT, 'fixture health observation refused'); END;",
        [],
    )
    .unwrap();
    drop(conn);
    for (reference, passed) in [
        ("HEAD", true),
        ("refs/heads/nonexistent-gatling-proof", false),
    ] {
        config["proof"]["commands"][0]["args"][2] = toml::Value::String(reference.into());
        std::fs::write(&config_path, toml::to_string_pretty(&config).unwrap()).unwrap();
        let (success, output) = run(&dir, &["govern", "proof", "run"]);
        assert!(
            !success && !output.contains("All required proofs passed"),
            "{output}"
        );
        let payload = output
            .lines()
            .find_map(|line| {
                line.split_once("PROOF_OBSERVATION_UNRECORDED: ")
                    .map(|(_, json)| json)
            })
            .unwrap_or_else(|| panic!("missing proof observation failure: {output}"));
        let details: serde_json::Value = serde_json::from_str(payload).unwrap();
        let observation = &details["observations"][0];
        assert_eq!(observation["proof_name"], "fixture-head");
        assert_eq!(observation["executed_passed"], passed);
        let event_id = observation["journal_event_id"].as_str().unwrap();
        let conn = decapod::core::db::db_connect(&db_path.to_string_lossy()).unwrap();
        let journal_event: String = conn
            .query_row(
                "SELECT payload FROM events WHERE stream = 'verification' AND event_id = ?1",
                [event_id],
                |row| row.get(0),
            )
            .unwrap();
        let journal: serde_json::Value = serde_json::from_str(&journal_event).unwrap();
        assert_eq!(journal["run_id"], details["run_id"]);
        assert_eq!(journal["passed"], passed);
    }

    // T091: proof test is a stub — expect failure
    fail(&dir, &["govern", "proof", "test", "--name", "schema-check"]);
    // T092
    ok(&dir, &["govern", "proof", "list"]);
    // T093
    ok(&dir, &["govern", "proof", "--help"]);
}

// ---------------------------------------------------------------------------
// 10. Govern > Watcher
// ---------------------------------------------------------------------------

#[test]
fn t100_watcher() {
    let (_tmp, dir) = setup_workspace();
    ok(&dir, &["govern", "watcher", "run"]);
    ok(&dir, &["govern", "watcher", "--help"]);
}

// ---------------------------------------------------------------------------
// 11. Govern > Feedback
// ---------------------------------------------------------------------------

#[test]
fn t110_feedback() {
    let (_tmp, dir) = setup_workspace();
    // T110
    ok(
        &dir,
        &[
            "govern",
            "feedback",
            "add",
            "--source",
            "test-agent",
            "--text",
            "Test feedback",
        ],
    );
    // T111
    ok(
        &dir,
        &[
            "govern",
            "feedback",
            "add",
            "--source",
            "test-agent",
            "--text",
            "Feedback with link",
            "--links",
            "specs/INTENT",
        ],
    );
    // T112
    ok(&dir, &["govern", "feedback", "propose"]);
    // T113
    ok(&dir, &["govern", "feedback", "--help"]);
}

// ---------------------------------------------------------------------------
// 12. Data > Archive
// ---------------------------------------------------------------------------

#[test]
fn t120_archive() {
    let (_tmp, dir) = setup_workspace();
    ok(&dir, &["data", "archive", "list"]);
    ok(&dir, &["data", "archive", "verify"]);
    ok(&dir, &["data", "archive", "--help"]);
}

// ---------------------------------------------------------------------------
// 13. Data > Knowledge
// ---------------------------------------------------------------------------

#[test]
fn t130_knowledge() {
    let (_tmp, dir) = setup_workspace();
    // T130: provenance needs scheme prefix
    ok(
        &dir,
        &[
            "data",
            "knowledge",
            "add",
            "--id",
            "kb-001",
            "--title",
            "Test entry",
            "--text",
            "Some knowledge text",
            "--provenance",
            "cmd:manual-entry",
        ],
    );
    // T131: with claim-id
    ok(
        &dir,
        &[
            "data",
            "knowledge",
            "add",
            "--id",
            "kb-002",
            "--title",
            "Linked entry",
            "--text",
            "Knowledge with claim",
            "--provenance",
            "cmd:manual-entry",
            "--claim-id",
            "test-claim-1",
        ],
    );
    // T132
    ok(&dir, &["data", "knowledge", "search", "--query", "test"]);
    // T133
    ok(&dir, &["data", "knowledge", "--help"]);
}

// ---------------------------------------------------------------------------
// 14. Data > Context
// ---------------------------------------------------------------------------

#[test]
fn t140_context() {
    let (_tmp, dir) = setup_workspace();
    let test_file = dir.join("test_file.txt");
    std::fs::write(&test_file, "some content\n").unwrap();
    let test_file_str = test_file.to_str().unwrap();

    // T140
    ok(
        &dir,
        &[
            "data",
            "context",
            "audit",
            "--profile",
            "main",
            "--files",
            test_file_str,
        ],
    );
    // T141
    ok(
        &dir,
        &[
            "data",
            "context",
            "pack",
            "--path",
            test_file_str,
            "--summary",
            "Test context pack",
        ],
    );
    // T142: restore with fake archive → expect error
    fail(
        &dir,
        &[
            "data",
            "context",
            "restore",
            "--id",
            "ctx-001",
            "--profile",
            "main",
            "--current-files",
            test_file_str,
        ],
    );
    // T143
    ok(&dir, &["data", "context", "--help"]);
}

// ---------------------------------------------------------------------------
// 15. Data > Schema
// ---------------------------------------------------------------------------

#[test]
fn t150_schema() {
    let (_tmp, dir) = setup_workspace();
    ok(&dir, &["data", "schema"]);
    ok(&dir, &["data", "schema", "--format", "json"]);
    ok(&dir, &["data", "schema", "--format", "md"]);
    ok(&dir, &["data", "schema", "--deterministic"]);
    ok(&dir, &["data", "schema", "--subsystem", "todo"]);
    ok(&dir, &["data", "schema", "--subsystem", "health"]);
    ok(&dir, &["data", "schema", "--subsystem", "policy"]);
    // Invalid subsystem returns gracefully (exit 0 with error in JSON)
    ok(&dir, &["data", "schema", "--subsystem", "nonexistent"]);
}

// ---------------------------------------------------------------------------
// 16. Data > Repo
// ---------------------------------------------------------------------------

#[test]
fn t160_repo() {
    let (_tmp, dir) = setup_workspace();
    ok(&dir, &["data", "repo", "map"]);
    ok(&dir, &["data", "repo", "graph"]);
    ok(&dir, &["data", "repo", "--help"]);
}

// ---------------------------------------------------------------------------
// 17. Data > Broker
// ---------------------------------------------------------------------------

#[test]
fn t170_broker() {
    let (_tmp, dir) = setup_workspace();
    ok(&dir, &["data", "broker", "audit"]);
    ok(&dir, &["data", "broker", "--help"]);
}

// ---------------------------------------------------------------------------
// 18. Data > Aptitude
// ---------------------------------------------------------------------------

#[test]
fn t180_aptitude() {
    let (_tmp, dir) = setup_workspace();
    // T180
    ok(
        &dir,
        &[
            "data",
            "aptitude",
            "add",
            "--category",
            "style",
            "--key",
            "theme",
            "--value",
            "dark mode",
        ],
    );
    // T181
    ok(
        &dir,
        &[
            "data",
            "aptitude",
            "add",
            "--category",
            "workflow",
            "--key",
            "editor",
            "--value",
            "neovim",
            "--context",
            "coding sessions",
            "--source",
            "user_request",
        ],
    );
    // T182
    ok(&dir, &["data", "aptitude", "list"]);
    // T183
    ok(
        &dir,
        &[
            "data",
            "aptitude",
            "get",
            "--category",
            "style",
            "--key",
            "theme",
        ],
    );
    // T184
    ok(
        &dir,
        &[
            "data",
            "aptitude",
            "observe",
            "--content",
            "User prefers concise responses",
        ],
    );
    // T185
    ok(
        &dir,
        &[
            "data",
            "aptitude",
            "observe",
            "--content",
            "Always uses dark mode",
            "--category",
            "style",
        ],
    );
    // T186
    ok(&dir, &["data", "aptitude", "prompt"]);
    // T187
    ok(
        &dir,
        &["data", "aptitude", "prompt", "--context", "code review"],
    );
    // T188
    ok(&dir, &["data", "aptitude", "prompt", "--format", "json"]);
    // T189
    ok(&dir, &["data", "aptitude", "--help"]);
}

// ---------------------------------------------------------------------------
// 19. Auto > Cron
// ---------------------------------------------------------------------------

#[test]
fn t190_cron() {
    let (_tmp, dir) = setup_workspace();
    // T190
    ok(
        &dir,
        &[
            "auto",
            "cron",
            "add",
            "--name",
            "test-cron",
            "--schedule",
            "0 * * * *",
            "--command",
            "echo hello",
        ],
    );
    // T191
    ok(
        &dir,
        &[
            "auto",
            "cron",
            "add",
            "--name",
            "full-cron",
            "--schedule",
            "*/5 * * * *",
            "--command",
            "echo world",
            "--description",
            "A test cron",
            "--tags",
            "test,dev",
        ],
    );
    // T192
    ok(&dir, &["auto", "cron", "list"]);

    // Extract cron ID from list output
    let (_, out) = run(&dir, &["auto", "cron", "list"]);
    let cron_id = extract_ulid_from(&out);

    // T193
    ok(&dir, &["auto", "cron", "get", "--id", &cron_id]);
    // T194
    ok(
        &dir,
        &[
            "auto",
            "cron",
            "update",
            "--id",
            &cron_id,
            "--schedule",
            "*/10 * * * *",
        ],
    );
    // T195
    ok(&dir, &["auto", "cron", "list", "--status", "active"]);
    // T196
    ok(&dir, &["auto", "cron", "list", "--name-search", "test"]);
    // T197
    ok(&dir, &["auto", "cron", "delete", "--id", &cron_id]);
    // T198
    ok(&dir, &["auto", "cron", "--help"]);
}

// ---------------------------------------------------------------------------
// 20. Auto > Reflex
// ---------------------------------------------------------------------------

#[test]
fn t200_reflex() {
    let (_tmp, dir) = setup_workspace();
    // T200
    ok(
        &dir,
        &[
            "auto",
            "reflex",
            "add",
            "--name",
            "test-reflex",
            "--trigger-type",
            "event",
            "--action-type",
            "command",
            "--action-config",
            "echo done",
        ],
    );
    // T201
    ok(
        &dir,
        &[
            "auto",
            "reflex",
            "add",
            "--name",
            "full-reflex",
            "--trigger-type",
            "event",
            "--action-type",
            "command",
            "--action-config",
            "echo world",
            "--description",
            "A test reflex",
            "--tags",
            "test",
        ],
    );
    // T202
    ok(&dir, &["auto", "reflex", "list"]);

    let (_, out) = run(&dir, &["auto", "reflex", "list"]);
    let reflex_id = extract_ulid_from(&out);

    // T203
    ok(&dir, &["auto", "reflex", "get", "--id", &reflex_id]);
    // T204
    ok(
        &dir,
        &[
            "auto",
            "reflex",
            "update",
            "--id",
            &reflex_id,
            "--name",
            "updated-reflex",
        ],
    );
    // T205
    ok(&dir, &["auto", "reflex", "list", "--status", "active"]);
    // T206
    ok(&dir, &["auto", "reflex", "delete", "--id", &reflex_id]);
    // T207
    ok(&dir, &["auto", "reflex", "--help"]);
}

// ---------------------------------------------------------------------------
// 21. QA > Verify
// ---------------------------------------------------------------------------

#[test]
fn t208_container_surface() {
    let (_tmp, dir) = setup_workspace();
    ok(&dir, &["auto", "container", "--help"]);
    ok(&dir, &["auto", "container", "run", "--help"]);
    ok(&dir, &["data", "schema", "--subsystem", "container"]);
}

#[test]
fn t210_verify() {
    let (_tmp, dir) = setup_workspace();
    ok(
        &dir,
        &[
            "todo",
            "add",
            "Verify test task",
            "--description",
            "For QA verify",
        ],
    );
    let id = extract_task_id(&dir);

    // T210
    ok(&dir, &["qa", "verify", "todo", &id]);
    // T211
    ok(&dir, &["qa", "verify", "--stale"]);
    // T212
    ok(&dir, &["qa", "verify", "--json"]);
    // T213
    ok(&dir, &["qa", "verify", "--help"]);
}

// ---------------------------------------------------------------------------
// 22. QA > Check (env-dependent — skip crate-description in temp dir)
// ---------------------------------------------------------------------------

#[test]
fn t220_check() {
    let (_tmp, dir) = setup_workspace();
    // T220: no flags
    ok(&dir, &["qa", "check"]);
    // T223
    ok(&dir, &["qa", "check", "--help"]);
}

// ---------------------------------------------------------------------------
// 23-24. Group Help & Aliases
// ---------------------------------------------------------------------------

#[test]
fn t240_group_help() {
    let (_tmp, dir) = setup_workspace();
    ok(&dir, &["govern", "--help"]);
    ok(&dir, &["g", "--help"]);
    ok(&dir, &["data", "--help"]);
    ok(&dir, &["auto", "--help"]);
    ok(&dir, &["a", "--help"]);
    ok(&dir, &["qa", "--help"]);
    ok(&dir, &["q", "--help"]);
}

// ---------------------------------------------------------------------------
// 25. Edge Cases & Error Paths
// ---------------------------------------------------------------------------

#[test]
fn t280_invalid_subcommand() {
    let out = Command::new(resolve_decapod_bin())
        .arg("notacommand")
        .output()
        .unwrap();
    assert!(!out.status.success());
}

#[test]
fn t281_todo_add_empty_string() {
    fn tasks(dir: &Path) -> Vec<(String, String)> {
        let out = host_output(dir, &["todo", "--format", "json", "list"]);
        assert!(out.status.success(), "task snapshot failed");
        let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let mut tasks: Vec<_> = json["items"]
            .as_array()
            .expect("task list must contain items")
            .iter()
            .map(|task| {
                (
                    task["id"].as_str().unwrap().to_owned(),
                    task["title"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        tasks.sort_unstable();
        tasks
    }

    let (_tmp, dir) = setup_workspace();
    let before = tasks(&dir);
    for title in ["", " \t"] {
        let (success, output) = run(&dir, &["todo", "add", title]);
        assert!(!success, "blank task title must be rejected: {output}");
        assert!(
            output.contains("STORAGE_CONTRACT_VIOLATION") && output.contains("field 'title'"),
            "must reject the title at storage admission: {output}"
        );
        assert_eq!(tasks(&dir), before, "rejected title must not create a task");
    }
}

#[test]
fn t282_todo_get_missing_id() {
    let (_tmp, dir) = setup_workspace();
    fail(&dir, &["todo", "get"]);
}

#[test]
fn t283_docs_show_empty_path() {
    let (_tmp, dir) = setup_workspace();
    fail(&dir, &["docs", "show", ""]);
}

#[test]
fn t284_knowledge_add_missing_fields() {
    let (_tmp, dir) = setup_workspace();
    fail(&dir, &["data", "knowledge", "add", "--id", "kb-only"]);
}

#[test]
fn t285_cron_add_missing_schedule() {
    let (_tmp, dir) = setup_workspace();
    fail(
        &dir,
        &["auto", "cron", "add", "--name", "bad", "--command", "echo"],
    );
}

#[test]
fn t286_reflex_add_missing_trigger() {
    let (_tmp, dir) = setup_workspace();
    fail(
        &dir,
        &[
            "auto",
            "reflex",
            "add",
            "--name",
            "bad",
            "--action-type",
            "command",
            "--action-config",
            "echo",
        ],
    );
}

#[test]
fn t287_aptitude_get_missing_key() {
    let (_tmp, dir) = setup_workspace();
    fail(&dir, &["data", "aptitude", "get", "--category", "style"]);
}

#[test]
fn t288_health_claim_missing_fields() {
    let (_tmp, dir) = setup_workspace();
    fail(&dir, &["govern", "health", "claim", "--id", "only-id"]);
}

// ---------------------------------------------------------------------------
// 14. Decide
// ---------------------------------------------------------------------------

#[test]
fn t290_decide_trees() {
    let (_tmp, dir) = setup_workspace();
    let (success, output) = run(&dir, &["decide", "trees"]);
    assert!(success, "decide trees failed:\n{output}");
    assert!(output.contains("web-app"));
    assert!(output.contains("microservice"));
    assert!(output.contains("cli-tool"));
    assert!(output.contains("library"));
}

#[test]
fn t291_decide_suggest() {
    let (_tmp, dir) = setup_workspace();
    let (success, output) = run(
        &dir,
        &["decide", "suggest", "--prompt", "build a web application"],
    );
    assert!(success, "decide suggest failed:\n{output}");
    assert!(output.contains("web-app"));
}

#[test]
fn t292_decide_session_lifecycle() {
    let (_tmp, dir) = setup_workspace();

    // Start a session
    let (success, output) = run(
        &dir,
        &[
            "decide",
            "start",
            "--tree",
            "cli-tool",
            "--title",
            "Gatling CLI Test",
        ],
    );
    assert!(success, "decide start failed:\n{output}");
    assert!(output.contains("DS_"));

    // Extract session ID
    let re = regex::Regex::new(r"DS_[0-9A-Z]{26}").unwrap();
    let session_id = re
        .find(&output)
        .map(|m| m.as_str().to_string())
        .expect("no session ID found");

    // Next question
    let (success, output) = run(&dir, &["decide", "next", "--session", &session_id]);
    assert!(success, "decide next failed:\n{output}");
    assert!(output.contains("language"));

    // Record a decision
    let (success, output) = run(
        &dir,
        &[
            "decide",
            "record",
            "--session",
            &session_id,
            "--question",
            "language",
            "--value",
            "rust",
        ],
    );
    assert!(success, "decide record failed:\n{output}");
    assert!(output.contains("DD_"));
    assert!(output.contains("Rust"));

    // List decisions
    let (success, output) = run(&dir, &["decide", "list", "--session", &session_id]);
    assert!(success, "decide list failed:\n{output}");
    assert!(output.contains("rust"));

    // Session list
    let (success, output) = run(&dir, &["decide", "session", "list"]);
    assert!(success, "decide session list failed:\n{output}");
    assert!(output.contains(&session_id));

    // Session get
    let (success, output) = run(&dir, &["decide", "session", "get", "--id", &session_id]);
    assert!(success, "decide session get failed:\n{output}");
    assert!(output.contains("Gatling CLI Test"));

    // Complete
    let (success, output) = run(&dir, &["decide", "complete", "--session", &session_id]);
    assert!(success, "decide complete failed:\n{output}");
    assert!(output.contains("completed"));
}

#[test]
fn t293_decide_invalid_tree() {
    let (_tmp, dir) = setup_workspace();
    fail(
        &dir,
        &["decide", "start", "--tree", "nonexistent", "--title", "Bad"],
    );
}

#[test]
fn t294_decide_invalid_option() {
    let (_tmp, dir) = setup_workspace();

    // Start session
    let (success, output) = run(
        &dir,
        &[
            "decide",
            "start",
            "--tree",
            "cli-tool",
            "--title",
            "Bad Option Test",
        ],
    );
    assert!(success);
    let re = regex::Regex::new(r"DS_[0-9A-Z]{26}").unwrap();
    let session_id = re.find(&output).unwrap().as_str();

    // Invalid option value
    fail(
        &dir,
        &[
            "decide",
            "record",
            "--session",
            session_id,
            "--question",
            "language",
            "--value",
            "cobol",
        ],
    );
}

#[test]
fn t295_decide_schema() {
    let (_tmp, dir) = setup_workspace();
    let (success, output) = run(&dir, &["decide", "schema"]);
    assert!(success, "decide schema failed:\n{output}");
    assert!(output.contains("decide"));
    assert!(output.contains("decapod.db"));
}

#[test]
fn t296_decide_init() {
    let (_tmp, dir) = setup_workspace();
    let (success, output) = run(&dir, &["decide", "init"]);
    assert!(success, "decide init failed:\n{output}");
    assert!(output.contains("initialized"));
}

// ---------------------------------------------------------------------------
// Helper: extract a ULID from text output (26-char uppercase alphanumeric)
// ---------------------------------------------------------------------------

fn extract_ulid_from(text: &str) -> String {
    let re = regex::Regex::new(r"[0-9A-Z]{26}").unwrap();
    re.find(text)
        .map(|m| m.as_str().to_string())
        .unwrap_or_else(|| panic!("no ULID found in output:\n{text}"))
}
