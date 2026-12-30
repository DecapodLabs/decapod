//! Integration tests for entrypoint correctness.
//!
//! These tests ensure that `decapod init` creates correct entrypoint files
//! and that bounded project prerequisites detect tampering. Full validation
//! separately requires an accepted readiness profile and disallows skip flags.

use decapod::core::assets;
use decapod::core::entrypoint_integrity;
use std::fs;
use std::process::Command;
use tempfile::TempDir;

#[path = "support/cli_bin.rs"]
mod cli_bin;
use cli_bin::{
    acquire_session, extract_password, resolve_decapod_bin, resolve_repo_root, run_decapod,
    run_decapod_with_env, run_raw,
};

#[test]
fn generated_entrypoints_stay_within_current_validation_budgets() {
    for (file, limit) in [
        ("AGENTS.md", 120),
        ("CLAUDE.md", 70),
        ("CODEX.md", 70),
        ("GEMINI.md", 70),
    ] {
        let content = entrypoint_integrity::render_entrypoint(file).expect("render entrypoint");
        assert!(
            content.lines().count() <= limit,
            "{file} exceeds its {limit}-line validation budget"
        );
    }
}

#[test]
fn test_init_creates_all_entrypoints() {
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let temp_path = temp_dir.path().to_path_buf();

    // Run decapod init
    let (success, _output) = run_decapod(&temp_path, &["init", "--force"]);
    assert!(success, "decapod init should succeed");

    // Check that all 5 entrypoint files exist
    let expected_files = ["AGENTS.md", "CLAUDE.md", "GEMINI.md", "CODEX.md"];

    for file in expected_files {
        let file_path = temp_path.join(file);
        assert!(
            file_path.exists(),
            "Entrypoint file {file} should exist after init"
        );

        // Check that file is non-empty
        let content =
            fs::read_to_string(&file_path).unwrap_or_else(|_| panic!("Failed to read {file}"));
        assert!(!content.is_empty(), "{file} should not be empty");
    }
}

#[test]
fn generated_entrypoints_distinguish_authored_specs_from_machine_state() {
    for file in ["AGENTS.md", "CLAUDE.md", "GEMINI.md", "CODEX.md"] {
        let content = assets::canonical_template(file).expect("canonical entrypoint template");
        assert!(
            content.contains("Machine-owned `.decapod` state is accessed only via decapod CLI"),
            "{file} must retain the machine-state CLI boundary"
        );
        assert!(
            content.contains(
                "Agents may read and edit authored semantic prose in `.decapod/managed/specs/*.md`"
            ) || content.contains("edit authored prose in `.decapod/managed/specs/*.md`"),
            "{file} must document the authored living-spec exception"
        );
        assert!(
            content.contains("generated attestations, overlays, manifests"),
            "{file} must keep generated projections machine-owned"
        );
    }
}

#[test]
fn generated_entrypoints_preserve_request_context_without_waiving_coordination() {
    for file in ["AGENTS.md", "CLAUDE.md", "GEMINI.md", "CODEX.md"] {
        let content = assets::canonical_template(file).expect("canonical entrypoint template");
        for required in [
            "Agent-held request context",
            "authoritative for request meaning across workspace isolation",
            "todos govern ownership, collision avoidance, lifecycle, and handoff",
            "TODO_PROJECTION_MISSING",
            "without redundant intent clarification",
            "does not establish ownership or waive execution gates",
        ] {
            assert!(
                content.contains(required),
                "{file} missing contract: {required}"
            );
        }
    }
}

#[test]
fn embedded_orientation_separates_request_context_from_projection_recovery() {
    let dir = TempDir::new().unwrap();
    let root = dir.path().to_path_buf();
    let (initialized, message) = run_decapod(&root, &["init", "--force", "--no-git"]);
    assert!(initialized, "fixture initialization failed: {message}");
    let output = run_raw(&root, &["docs", "ingest"], &[]);
    assert!(
        output.status.success(),
        "docs ingest failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8_lossy(&output.stdout);
    for required in [
        "Agent-held request context",
        "Workspace isolation",
        "Todo coordination state",
        "TODO_PROJECTION_MISSING",
        "execution_ready: false",
        "do not ask the human to repeat an",
        "not the sole authority for request meaning",
        "Database read failures remain storage errors",
    ] {
        assert!(
            text.contains(required),
            "embedded orientation missing: {required}"
        );
    }
}

#[test]
fn test_validate_passes_after_init() {
    // Fresh initialization establishes entrypoint prerequisites, not merge readiness.
    // This prerequisite result is not full publication-readiness proof.

    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let temp_path = temp_dir.path().to_path_buf();

    // Run decapod init
    let (success, _) = run_decapod(
        &temp_path,
        &[
            "init",
            "--force",
            "--product-summary",
            "Local Records stores and retrieves structured records for project contributors.",
        ],
    );
    assert!(success, "decapod init should succeed");
    acquire_session(&temp_path);

    // Run decapod validate
    let (success, output) = run_decapod(&temp_path, &["govern", "project-check"]);
    assert!(
        success,
        "decapod validate should pass after init. Output:\n{output}"
    );

    // Check that Four Invariants Gate is mentioned
    assert!(
        output.contains("Four Invariants Gate"),
        "Validation should check Four Invariants Gate"
    );
}

#[test]
fn test_validate_passes_after_init_without_git_repo() {
    // A non-Git initialization can satisfy project prerequisites only.
    // This prerequisite result is not full publication-readiness proof.

    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let temp_path = temp_dir.path().to_path_buf();

    let init = run_raw(
        &temp_path,
        &[
            "init",
            "--force",
            "--product-summary",
            "Local Records stores and retrieves structured records for project contributors.",
            "--no-git",
        ],
        &[],
    );
    assert!(
        init.status.success(),
        "decapod init should succeed. Output:\n{}{}",
        String::from_utf8_lossy(&init.stdout),
        String::from_utf8_lossy(&init.stderr)
    );

    let validate = run_raw(&temp_path, &["govern", "project-check"], &[]);
    let output = format!(
        "{}{}",
        String::from_utf8_lossy(&validate.stdout),
        String::from_utf8_lossy(&validate.stderr)
    );
    assert!(
        validate.status.success(),
        "decapod validate should pass immediately after init in a non-git directory. Output:\n{output}"
    );
    assert!(
        output.contains("validation passed"),
        "validate should emit a clean success marker. Output:\n{output}"
    );
    assert!(
        !output.contains("Error:"),
        "validate should not emit an error while succeeding. Output:\n{output}"
    );
    assert!(
        !output.contains("warn:"),
        "validate should not emit warnings after fresh init. Output:\n{output}"
    );
    assert!(
        !output.contains("repair"),
        "validate should not require self-heal/repair after fresh init. Output:\n{output}"
    );
    assert!(
        !output.contains("self-heal"),
        "validate should not report self-heal after fresh init. Output:\n{output}"
    );
    assert!(
        !output.contains("requires isolated git worktree"),
        "fresh non-git validation should not be rejected by workspace preflight. Output:\n{output}"
    );

    let status = run_raw(&temp_path, &["workspace", "status"], &[]);
    assert!(status.status.success());
    let status: serde_json::Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(status["workspace"]["can_work"], false);

    let prerequisites = run_raw(
        &temp_path,
        &["govern", "project-check", "--format", "json"],
        &[],
    );
    assert!(prerequisites.status.success());
    let report: serde_json::Value = serde_json::from_slice(&prerequisites.stdout).unwrap();
    assert_eq!(report["scope"], "project_prerequisites");
    assert_eq!(report["publication_ready"], false);
    assert!(report["readiness"].is_null());

    let publication = run_raw(&temp_path, &["validate", "--format", "json"], &[]);
    assert!(!publication.status.success());
    let report: serde_json::Value = serde_json::from_slice(&publication.stdout).unwrap();
    assert_eq!(report["gate"], "workspace_protection");
    assert!(
        report["error"]
            .as_str()
            .unwrap()
            .contains("AUTHORING_CHECKOUT_UNVERIFIED")
    );
}

#[test]
fn test_agent_session_requires_password() {
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let temp_path = temp_dir.path().to_path_buf();

    let (success, _) = run_decapod(
        &temp_path,
        &[
            "init",
            "--force",
            "--product-summary",
            "Project Ledger coordinates local tasks, project context, and reviewable evidence.",
        ],
    );
    assert!(success, "decapod init should succeed");

    let (success, acquire_out) = run_decapod_with_env(
        &temp_path,
        &["session", "acquire"],
        &[("DECAPOD_AGENT_ID", "agent-secure")],
    );
    assert!(success, "session acquire should succeed: {acquire_out}");
    let password = extract_password(&acquire_out).expect("acquire output should include password");

    // An explicit wrong password must fail closed (AGENT_IDENTITY_FORGED)
    // and must NOT overwrite or auto-rotate the active session (#2681).
    let (ok_wrong, out_wrong) = run_decapod_with_env(
        &temp_path,
        &["govern", "project-check"],
        &[
            ("DECAPOD_AGENT_ID", "agent-secure"),
            ("DECAPOD_SESSION_PASSWORD", "wrong"),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        !ok_wrong
            && (out_wrong.contains("AGENT_IDENTITY_FORGED")
                || out_wrong.contains("INVALID_SESSION")),
        "explicit wrong password must fail closed with AGENT_IDENTITY_FORGED / INVALID_SESSION: {out_wrong}"
    );

    let (ok_good, out_good) = run_decapod_with_env(
        &temp_path,
        &["govern", "project-check"],
        &[
            ("DECAPOD_AGENT_ID", "agent-secure"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    // Correct authentication still admits the diagnostic entrypoint check
    // after the rejected forged-password attempt. This deliberately skipped
    // Git check can never establish publication readiness.
    assert!(
        ok_good,
        "authenticated prerequisites should pass: {out_good}"
    );
    assert!(
        out_good.contains("PR readiness has not been assessed"),
        "prerequisites must retain their limited assurance scope: {out_good}"
    );

    let (ok_missing, out_missing) = run_decapod_with_env(
        &temp_path,
        &["validate"],
        &[("DECAPOD_AGENT_ID", "agent-secure")],
    );
    // With auto-acquire funnel when no password is supplied, validate may
    // auto-create a session, while the workspace requirement still applies.
    assert!(
        !ok_missing || out_missing.contains("worktree") || out_missing.contains("session"),
        "validate should either fail on workspace or auto-acquire session: {out_missing}"
    );
}

#[test]
fn test_expired_session_releases_assigned_tasks() {
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let temp_path = temp_dir.path().to_path_buf();

    let (success, _) = run_decapod(&temp_path, &["init", "--force", "--backend", "sqlite"]);
    assert!(success, "decapod init should succeed");

    let (success, acquire_out) = run_decapod_with_env(
        &temp_path,
        &["session", "acquire"],
        &[("DECAPOD_AGENT_ID", "agent-expire")],
    );
    assert!(success, "session acquire should succeed: {acquire_out}");
    let password = extract_password(&acquire_out).expect("acquire output should include password");
    let auth_env = [
        ("DECAPOD_AGENT_ID", "agent-expire"),
        ("DECAPOD_SESSION_PASSWORD", password.as_str()),
        ("DECAPOD_GROUP_BROKER_INTERNAL", "1"),
    ];

    let add_out = run_raw(
        &temp_path,
        &["todo", "--format", "json", "add", "session cleanup target"],
        &auth_env,
    );
    assert!(
        add_out.status.success(),
        "todo add should succeed: {}",
        String::from_utf8_lossy(&add_out.stderr)
    );
    let add_json: serde_json::Value =
        serde_json::from_slice(&add_out.stdout).expect("todo add should return json");
    let task_id = add_json["id"]
        .as_str()
        .expect("todo add json should include id")
        .to_string();

    let claim_out = run_raw(
        &temp_path,
        &["todo", "--format", "json", "claim", "--id", &task_id],
        &auth_env,
    );
    assert!(
        claim_out.status.success(),
        "todo claim should succeed: {}",
        String::from_utf8_lossy(&claim_out.stderr)
    );

    let sessions_dir = temp_path.join(".config").join("decapod").join("sessions");
    let mut project_dir = None;
    for entry in fs::read_dir(sessions_dir).expect("read sessions dir") {
        let entry = entry.expect("read entry");
        if entry.file_type().expect("file type").is_dir() {
            project_dir = Some(entry.path());
            break;
        }
    }
    let project_dir = project_dir.expect("project sessions dir not found");
    let session_path = project_dir.join("agent-expire.json");

    let mut session_json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&session_path).expect("session file"))
            .expect("session json");
    assert!(
        session_json["token"]
            .as_str()
            .is_some_and(|token| token.starts_with("local_")),
        "local session token should identify its backend"
    );
    let issued = session_json["issued_at_epoch_secs"]
        .as_u64()
        .expect("issued timestamp");
    let expires = session_json["expires_at_epoch_secs"]
        .as_u64()
        .expect("expiry timestamp");
    assert!(
        expires.saturating_sub(issued) >= 4 * 60 * 60,
        "local sessions should default to a multi-hour lifetime"
    );
    session_json["expires_at_epoch_secs"] = serde_json::json!(0);
    fs::write(
        &session_path,
        serde_json::to_string_pretty(&session_json).expect("serialize"),
    )
    .expect("write expired session");

    let status_out = run_raw(
        &temp_path,
        &["session", "status"],
        &[("DECAPOD_AGENT_ID", "agent-expire")],
    );
    assert!(
        status_out.status.success(),
        "session status should run cleanup: {}",
        String::from_utf8_lossy(&status_out.stderr)
    );

    let (ok_unknown_acquire, out_unknown_acquire) =
        run_decapod(&temp_path, &["session", "acquire"]);
    assert!(
        ok_unknown_acquire,
        "unknown session acquire should succeed: {out_unknown_acquire}"
    );

    let todo_db = temp_path.join(".decapod").join("data").join("decapod.db");
    let conn = decapod::core::db::Connection::open(todo_db).expect("open todo db");
    let assigned_to: String = conn
        .query_row(
            "SELECT assigned_to FROM tasks WHERE id = ?1",
            [task_id.as_str()],
            |row| row.get(0),
        )
        .expect("query task owner");
    assert_eq!(
        assigned_to, "",
        "expired session cleanup should unassign task"
    );
}

#[test]
fn test_expired_linked_session_preserves_other_worktree_custody() {
    use sha2::{Digest, Sha256};

    let fixture = TempDir::new().unwrap();
    let repo = fixture.path().join("repo");
    let config_home = fixture.path().join("config");
    let origin = fixture.path().join("origin.git");
    fs::create_dir(&repo).unwrap();
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .current_dir(&repo)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    let actor = "linked-expiry-fixture";
    let env = [
        ("DECAPOD_AGENT_ID", actor),
        ("DECAPOD_CLAIM_AUTORUN", "0"),
        ("XDG_CONFIG_HOME", config_home.to_str().unwrap()),
    ];
    let invoke = |dir: &std::path::PathBuf, args: &[&str]| {
        let output = run_raw(dir, args, &env);
        assert!(
            output.status.success(),
            "decapod {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    git(&["init", "-b", "master"]);
    git(&["config", "user.name", "Session Fixture"]);
    git(&["config", "user.email", "session@example.invalid"]);
    invoke(
        &repo,
        &[
            "init",
            "--backend",
            "sqlite",
            "--no-git",
            "--product-summary",
            "Linked session fixture",
        ],
    );
    let mut cfg = fs::read_to_string(repo.join(".decapod/config.toml")).unwrap();
    cfg.push_str("\n[workspace]\nmin_free_bytes = 1\n");
    fs::write(repo.join(".decapod/config.toml"), cfg).unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-m", "Session fixture baseline"]);
    git(&["init", "--bare", origin.to_str().unwrap()]);
    git(&["remote", "add", "origin", origin.to_str().unwrap()]);
    git(&["push", "-u", "origin", "master"]);

    let create_checkout = |title| {
        let added: serde_json::Value =
            serde_json::from_slice(&invoke(&repo, &["todo", "add", "--format", "json", title]))
                .unwrap();
        let id = added["id"].as_str().unwrap().to_owned();
        invoke(
            &repo,
            &["todo", "claim", "--id", &id, "--lease-seconds", "3600"],
        );
        let branch = format!("agent/{actor}/{id}");
        let workspace: serde_json::Value = serde_json::from_slice(&invoke(
            &repo,
            &["workspace", "ensure", "--branch", &branch],
        ))
        .unwrap();
        let checkout = std::path::PathBuf::from(workspace["worktree_path"].as_str().unwrap());
        assert!(workspace["can_work"].as_bool().unwrap());
        let session = invoke(&checkout, &["session", "acquire"]);
        let password = extract_password(&String::from_utf8(session).unwrap()).unwrap();
        (id, checkout, password)
    };
    let (expired_id, expired_checkout, password) =
        create_checkout("Task with expired checkout session");
    let (peer_id, peer_checkout, _) = create_checkout("Task with active peer checkout session");
    assert_ne!(expired_checkout, peer_checkout);

    let owner = |id| {
        let selected: serde_json::Value = serde_json::from_slice(&invoke(
            &repo,
            &["todo", "get", "--id", id, "--format", "json"],
        ))
        .unwrap();
        selected["item"]["assigned_to"].as_str().unwrap().to_owned()
    };
    assert_eq!(owner(&expired_id), actor);
    assert_eq!(owner(&peer_id), actor);

    // Change only the expiration of this disposable fixture session.
    let checkout_path = expired_checkout.canonicalize().unwrap();
    let scope = format!(
        "{:x}",
        Sha256::digest(checkout_path.to_string_lossy().as_bytes())
    );
    let expired_session_path = config_home
        .join("decapod/sessions")
        .join(scope)
        .join(format!("{actor}.json"));
    let mut session: serde_json::Value =
        serde_json::from_slice(&fs::read(&expired_session_path).unwrap()).unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let short_deadline = now + 120;
    session["expires_at_epoch_secs"] = serde_json::json!(short_deadline);
    fs::write(&expired_session_path, serde_json::to_vec(&session).unwrap()).unwrap();

    // Exercise a short authenticated session paired with a longer 7,500s heartbeat.
    let mut authenticated = env.to_vec();
    authenticated.push(("DECAPOD_SESSION_PASSWORD", &password));
    let heartbeat = run_raw(
        &expired_checkout,
        &[
            "todo",
            "renew",
            "--id",
            &expired_id,
            "--heartbeat",
            "--lease-seconds",
            "7500",
            "--format",
            "json",
        ],
        &authenticated,
    );
    assert!(
        heartbeat.status.success(),
        "short-session fixture heartbeat failed: {}",
        String::from_utf8_lossy(&heartbeat.stderr)
    );
    let heartbeat_json: serde_json::Value =
        serde_json::from_slice(&heartbeat.stdout).expect("structured heartbeat json");
    let heartbeat_horizon = &heartbeat_json["result"]["usable_horizon"];
    assert_eq!(heartbeat_horizon["expires_at_epoch_secs"], short_deadline);
    assert_eq!(heartbeat_horizon["limiting_deadline"], "session");
    assert_eq!(
        heartbeat_horizon["session_expires_at_epoch_secs"],
        short_deadline
    );
    assert!(
        heartbeat_horizon["task_lease_expires_at_epoch_secs"]
            .as_u64()
            .unwrap()
            > short_deadline
    );

    let diagnostic = |credentials: &[(&str, &str)]| -> serde_json::Value {
        let observed = run_raw(
            &expired_checkout,
            &[
                "workspace",
                "diagnose",
                "--offline",
                "--json",
                "--operation",
                "workspace.authoring",
            ],
            credentials,
        );
        serde_json::from_slice(&observed.stdout).expect("structured workspace diagnosis")
    };
    let observed = diagnostic(&authenticated);
    assert_eq!(observed["active_todo"]["task_id"], expired_id);
    let horizon = &observed["active_todo"]["usable_horizon"];
    assert_eq!(horizon["expires_at_epoch_secs"], short_deadline);
    assert_eq!(horizon["limiting_deadline"], "session");
    let backend_deadline = observed["active_todo"]["lease_expires_at"]
        .as_str()
        .unwrap();
    let backend_deadline_secs =
        decapod::core::fleet_coord::parse_epoch_z(backend_deadline).unwrap();
    assert!(backend_deadline_secs > short_deadline);

    // Negative control: wrong session password must not observe session timing.
    let mut wrong_password = env.to_vec();
    wrong_password.push(("DECAPOD_SESSION_PASSWORD", "not-the-fixture-password"));
    assert!(diagnostic(&wrong_password)["active_todo"]["usable_horizon"].is_null());

    // Controlled session transition: renewing the active checkout session extends
    // the effective usable horizon to the task lease without dropping custody.
    let renewed = run_raw(
        &expired_checkout,
        &["session", "renew", "--format", "json"],
        &authenticated,
    );
    assert!(
        renewed.status.success(),
        "controlled session renew failed: {}",
        String::from_utf8_lossy(&renewed.stderr)
    );
    let restored = diagnostic(&authenticated);
    let restored_horizon = &restored["active_todo"]["usable_horizon"];
    assert_eq!(restored_horizon["limiting_deadline"], "task_lease");
    assert_eq!(
        restored_horizon["expires_at_epoch_secs"],
        backend_deadline_secs
    );
    assert_eq!(owner(&expired_id), actor);
    assert_eq!(owner(&peer_id), actor);

    session["expires_at_epoch_secs"] = serde_json::json!(0);
    let expired_record = serde_json::to_vec(&session).unwrap();
    let legacy_sessions = expired_checkout.join(".decapod/managed/sessions");
    fs::create_dir_all(&legacy_sessions).unwrap();
    let legacy_session_path = legacy_sessions.join(format!("{actor}.json"));
    fs::write(&legacy_session_path, &expired_record).unwrap();
    invoke(&expired_checkout, &["session", "status"]);
    assert!(!legacy_session_path.exists());
    assert_eq!(
        owner(&expired_id),
        actor,
        "the current session is still valid"
    );
    assert_eq!(owner(&peer_id), actor);

    fs::write(expired_session_path, expired_record).unwrap();
    invoke(&expired_checkout, &["session", "status"]);
    assert_eq!(owner(&expired_id), "");
    assert_eq!(
        owner(&peer_id),
        actor,
        "the peer checkout must retain custody"
    );

    let claim = |id| {
        let observed: serde_json::Value = serde_json::from_slice(&invoke(
            &repo,
            &["todo", "work-claim", "--id", id, "--format", "json"],
        ))
        .unwrap();
        observed["item"].clone()
    };
    let db = decapod::core::db::Connection::open(repo.join(".decapod/data/decapod.db")).unwrap();
    let persisted_lease = |id: &str| -> (Option<String>, String, i64) {
        db.query_row(
            "SELECT lease_expires_at, lease_lifecycle, lease_generation FROM tasks WHERE id = ?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap()
    };
    let (deadline, lifecycle, generation) = persisted_lease(&expired_id);
    assert_eq!(deadline, None);
    assert_eq!(lifecycle, "expired");
    let (peer_deadline, peer_lifecycle, peer_generation) = persisted_lease(&peer_id);
    assert!(peer_deadline.is_some());
    assert_eq!(peer_lifecycle, "claimed");

    // Clearing a deadline does not erase the recorded reason custody ended.
    let expired = claim(&expired_id);
    assert!(expired["agent"].is_null());
    assert!(expired["lease_expires_at"].is_null());
    assert_eq!(expired["lease_state"], "expired");
    assert_eq!(expired["lease_lifecycle"], lifecycle);
    assert_eq!(expired["lease_generation"], generation);
    let peer = claim(&peer_id);
    assert_eq!(peer["agent"], actor);
    assert!(!peer["lease_expires_at"].is_null());
    assert_eq!(peer["lease_state"], "active");
    assert_eq!(peer["lease_lifecycle"], peer_lifecycle);
    assert_eq!(peer["lease_generation"], peer_generation);

    invoke(&repo, &["todo", "claim", "--id", &expired_id]);
    assert_eq!(owner(&expired_id), actor);
    invoke(&peer_checkout, &["session", "release"]);
    assert_eq!(owner(&expired_id), "");
    assert_eq!(owner(&peer_id), "");
    for id in [&expired_id, &peer_id] {
        let (deadline, lifecycle, generation) = persisted_lease(id);
        assert_eq!(deadline, None);
        assert_eq!(lifecycle, "released");
        let revoked = claim(id);
        assert!(revoked["agent"].is_null());
        assert!(revoked["lease_expires_at"].is_null());
        assert_eq!(revoked["lease_state"], "released");
        assert_eq!(revoked["lease_lifecycle"], lifecycle);
        assert_eq!(revoked["lease_generation"], generation);
    }
}

#[test]
#[ignore = "Broken by constitution densification PR"]
fn test_entrypoints_are_thin() {
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let temp_path = temp_dir.path().to_path_buf();

    // Run decapod init
    let (success, _) = run_decapod(&temp_path, &["init", "--force"]);
    assert!(success, "decapod init should succeed");

    // Check AGENTS.md line count (should be ≤ 100)
    let agents_content =
        fs::read_to_string(temp_path.join("AGENTS.md")).expect("Failed to read AGENTS.md");
    let agents_lines = agents_content.lines().count();
    assert!(
        agents_lines <= 100,
        "AGENTS.md should be ≤ 100 lines (got {agents_lines})"
    );

    // Check agent-specific files (should be ≤ 70)
    for file in ["CLAUDE.md", "GEMINI.md", "CODEX.md"] {
        let content = fs::read_to_string(temp_path.join(file))
            .unwrap_or_else(|_| panic!("Failed to read {file}"));
        let line_count = content.lines().count();
        assert!(
            line_count <= 70,
            "{file} should be ≤ 70 lines (got {line_count})"
        );
    }
}

#[test]
fn test_entrypoints_contain_canonical_router() {
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let temp_path = temp_dir.path().to_path_buf();

    // Run decapod init
    let (success, _) = run_decapod(&temp_path, &["init", "--force"]);
    assert!(success, "decapod init should succeed");

    // Check that all entrypoints reference core/DECAPOD
    let files = ["AGENTS.md", "CLAUDE.md", "GEMINI.md", "CODEX.md"];

    for file in files {
        let content = fs::read_to_string(temp_path.join(file))
            .unwrap_or_else(|_| panic!("Failed to read {file}"));
        assert!(
            content.contains("core/DECAPOD"),
            "{file} should reference canonical router (core/DECAPOD)"
        );
    }
}

#[test]
fn test_entrypoints_contain_four_invariants() {
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let temp_path = temp_dir.path().to_path_buf();

    // Run decapod init
    let (success, _) = run_decapod(&temp_path, &["init", "--force"]);
    assert!(success, "decapod init should succeed");

    // Check that AGENTS.md contains the 4 invariants
    let agents_content =
        fs::read_to_string(temp_path.join("AGENTS.md")).expect("Failed to read AGENTS.md");

    let invariant_markers = [
        "core/DECAPOD",
        "decapod validate",
        "escalation admission",
        "✅",
    ];

    for marker in invariant_markers {
        assert!(
            agents_content.contains(marker),
            "AGENTS.md should contain invariant marker: {marker}"
        );
    }
}

#[test]
fn test_validate_fails_on_missing_invariant() {
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let temp_path = temp_dir.path().to_path_buf();

    // Run decapod init
    let (success, _) = run_decapod(&temp_path, &["init", "--force"]);
    assert!(success, "decapod init should succeed");
    acquire_session(&temp_path);

    // Tamper with AGENTS.md - remove canonical orientation/router reference
    let agents_path = temp_path.join("AGENTS.md");
    let content = fs::read_to_string(&agents_path).expect("Failed to read AGENTS.md");
    let tampered = content
        .replace("core/KERNEL_ORIENTATION", "MISSING/ORIENTATION")
        .replace("core/DECAPOD", "MISSING/ROUTER");
    fs::write(&agents_path, tampered).expect("Failed to write tampered AGENTS.md");

    // Run decapod validate (should fail)
    let (success, output) =
        run_decapod(&temp_path, &["govern", "project-check", "--format", "json"]);
    assert!(
        !success,
        "decapod validate should fail after tampering. Output:\n{output}"
    );

    // Check that it detected the missing invariant
    assert!(
        output.contains("Invariant missing: Router pointer to"),
        "Validation should detect missing router invariant. Output:\n{output}"
    );
}

#[test]
fn test_validate_fails_on_bloated_entrypoint() {
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let temp_path = temp_dir.path().to_path_buf();

    // Run decapod init
    let (success, _) = run_decapod(&temp_path, &["init", "--force"]);
    assert!(success, "decapod init should succeed");
    acquire_session(&temp_path);

    // Bloat CLAUDE.md beyond 50 lines
    let claude_path = temp_path.join("CLAUDE.md");
    let content = fs::read_to_string(&claude_path).expect("Failed to read CLAUDE.md");
    let bloated = format!("{}\n{}", content, "# Extra\n".repeat(50));
    fs::write(&claude_path, bloated).expect("Failed to write bloated CLAUDE.md");

    // Run decapod validate (should fail)
    let (success, output) =
        run_decapod(&temp_path, &["govern", "project-check", "--format", "json"]);
    assert!(
        !success,
        "decapod validate should fail on bloated entrypoint. Output:\n{output}"
    );

    // Check that it detected the line limit violation
    assert!(
        output.contains("CLAUDE.md exceeds line limit"),
        "Validation should detect bloated entrypoint. Output:\n{output}"
    );
}

#[test]
fn test_agent_specific_files_defer_to_agents() {
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let temp_path = temp_dir.path().to_path_buf();

    // Run decapod init
    let (success, _) = run_decapod(&temp_path, &["init", "--force"]);
    assert!(success, "decapod init should succeed");

    // Check that agent-specific files reference AGENTS.md
    for file in ["CLAUDE.md", "GEMINI.md", "CODEX.md"] {
        let content = fs::read_to_string(temp_path.join(file))
            .unwrap_or_else(|_| panic!("Failed to read {file}"));
        assert!(
            content.contains("AGENTS.md"),
            "{file} should defer to AGENTS.md"
        );
    }
}

#[test]
#[ignore = "Broken by constitution densification PR"]
fn test_agents_entrypoint_scopes_decapod_invocation() {
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let temp_path = temp_dir.path().to_path_buf();

    let (success, _) = run_decapod(&temp_path, &["init", "--force"]);
    assert!(success, "decapod init should succeed");

    let agents_content =
        fs::read_to_string(temp_path.join("AGENTS.md")).expect("Failed to read AGENTS.md");

    for marker in [
        "Agents act. Decapod orients.",
        "Decapod is not your executor",
        "Do not call Decapod for every trivial file read",
        "Completion pressure",
        "readiness to claim completion",
    ] {
        assert!(
            agents_content.contains(marker),
            "AGENTS.md should teach scoped Decapod invocation: {marker}"
        );
    }
}

#[test]
fn test_generated_agents_contract_stays_within_validation_line_budget() {
    let content = assets::get_template("AGENTS.md").expect("generated AGENTS.md");
    assert!(
        content.lines().count() <= 120,
        "the release-bound contract must fit the existing validation line budget"
    );
    assert!(content.contains(
        "Living specs carry your understanding forward: purpose, architecture and implementation."
    ));
    assert!(
        content.contains("Update relevant portions for narrow tasks, preserving project identity.")
    );
}

#[test]
fn test_root_entrypoints_match_scaffold_bodies_and_versioned_fingerprints() {
    let repo_root = resolve_repo_root();
    for file in ["AGENTS.md", "CLAUDE.md", "GEMINI.md", "CODEX.md"] {
        let root_path = repo_root.join(file);
        let root_content =
            fs::read_to_string(&root_path).unwrap_or_else(|_| panic!("Failed to read {file}"));
        // This target also runs from Bazel runfiles without immutable Git
        // history. Check exact canonical payload/fingerprint here; the real
        // project-check and history gates enforce repository version policy.
        let release = root_content
            .lines()
            .next()
            .and_then(|line| line.strip_prefix("<!-- decapod-release: "))
            .and_then(|line| line.strip_suffix(" -->"))
            .expect("root entrypoint has a release header");
        let template_content = entrypoint_integrity::render_entrypoint_for_release(file, release)
            .unwrap_or_else(|| panic!("Missing generated {file}"));

        assert_eq!(
            root_content, template_content,
            "Entrypoint drift detected: {file} differs from Rust scaffold generator output."
        );
    }
}

#[test]
fn test_entrypoints_record_release_fingerprints_and_specs_manifest_attestation() {
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let temp_path = temp_dir.path().to_path_buf();
    let (success, output) = run_decapod(&temp_path, &["init", "--force"]);
    assert!(success, "decapod init should succeed: {output}");

    for surface in entrypoint_integrity::ENTRYPOINT_FILES {
        let content = fs::read_to_string(temp_path.join(surface)).expect("read entrypoint");
        assert!(content.contains(&format!(
            "<!-- decapod-release: {} -->",
            entrypoint_integrity::RELEASE_VERSION
        )));
        assert!(content.contains(&format!(
            "<!-- decapod-fingerprint: {} -->",
            entrypoint_integrity::expected_fingerprint(surface).expect("compiled fingerprint")
        )));
    }

    let manifest_body = fs::read_to_string(temp_path.join(".decapod/managed/.manifest.json"))
        .expect("read specs manifest");
    let manifest: serde_json::Value =
        serde_json::from_str(&manifest_body).expect("parse specs manifest");
    assert_eq!(
        manifest["decapod_release"],
        entrypoint_integrity::RELEASE_VERSION
    );
    assert!(
        !manifest
            .as_object()
            .expect("manifest object")
            .contains_key("binary_hash")
    );
    assert_eq!(manifest["entrypoints"].as_array().unwrap().len(), 4);
    for surface in entrypoint_integrity::ENTRYPOINT_FILES {
        let entry = manifest["entrypoints"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["path"] == surface)
            .expect("entrypoint manifest entry");
        assert_eq!(
            entry["fingerprint"],
            entrypoint_integrity::expected_fingerprint(surface).expect("compiled fingerprint")
        );
    }
}

#[test]
fn test_validate_reports_payload_modified_entrypoint() {
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let temp_path = temp_dir.path().to_path_buf();
    let (success, _) = run_decapod(&temp_path, &["init", "--force"]);
    assert!(success, "decapod init should succeed");
    acquire_session(&temp_path);

    let path = temp_path.join("AGENTS.md");
    let mut content = fs::read_to_string(&path).expect("read AGENTS.md");
    content.push_str("\nuser payload tamper\n");
    fs::write(path, content).expect("tamper AGENTS.md");

    let (success, output) =
        run_decapod(&temp_path, &["govern", "project-check", "--format", "json"]);
    assert!(!success, "tampered entrypoint must fail validation");
    assert!(
        output.contains("Finding: entrypoint_payload_modified"),
        "expected typed payload finding. Output:\n{output}"
    );
}

#[test]
fn test_validate_rejects_changes_to_every_root_markdown_entrypoint() {
    for surface in entrypoint_integrity::ENTRYPOINT_FILES {
        let temp_dir = TempDir::new().expect("Failed to create temp dir");
        let temp_path = temp_dir.path().to_path_buf();
        let (success, output) = run_decapod(&temp_path, &["init", "--force"]);
        assert!(success, "decapod init should succeed: {output}");
        acquire_session(&temp_path);

        let path = temp_path.join(surface);
        let mut content = fs::read_to_string(&path).expect("read entrypoint");
        content.push_str("\nroot entrypoint payload tamper\n");
        fs::write(&path, content).expect("tamper entrypoint");

        let (success, output) =
            run_decapod(&temp_path, &["govern", "project-check", "--format", "json"]);
        assert!(!success, "changed {surface} must fail validation: {output}");
        assert!(
            output.contains("Finding: entrypoint_payload_modified"),
            "changed {surface} must fail because its release/version-bound hash no longer matches: {output}"
        );
    }
}

#[test]
fn test_validate_migrates_valid_legacy_entrypoint_metadata() {
    // Exercise canonical legacy-entrypoint self-healing as a prerequisite check.
    // This prerequisite result is not full publication-readiness proof.

    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let temp_path = temp_dir.path().to_path_buf();
    let (success, _) = run_decapod(
        &temp_path,
        &[
            "init",
            "--force",
            "--product-summary",
            "Local Records stores and retrieves structured records for project contributors.",
        ],
    );
    assert!(success, "decapod init should succeed");
    acquire_session(&temp_path);

    let path = temp_path.join("CLAUDE.md");
    let content = fs::read_to_string(&path).expect("read CLAUDE.md");
    let rewritten = content
        .replace(
            &format!(
                "<!-- decapod-release: {} -->",
                entrypoint_integrity::RELEASE_VERSION
            ),
            "<!-- decapod-release: 0.69.1 -->",
        )
        .replace(
            &format!(
                "<!-- decapod-fingerprint: {} -->",
                entrypoint_integrity::expected_fingerprint("CLAUDE.md")
                    .expect("compiled fingerprint")
            ),
            "<!-- decapod-binary-sha256: legacy-release-contract -->",
        );
    fs::write(&path, rewritten).expect("rewrite binary sha");
    let (success, output) =
        run_decapod(&temp_path, &["govern", "project-check", "--format", "json"]);
    assert!(success, "validate should refresh legacy metadata: {output}");
    assert!(output.contains("heal_release_bound_entrypoints"));

    let content = fs::read_to_string(&path).expect("read rewritten CLAUDE.md");
    assert!(content.contains(&format!(
        "<!-- decapod-release: {} -->",
        entrypoint_integrity::RELEASE_VERSION
    )));
    assert!(content.contains(&format!(
        "<!-- decapod-fingerprint: {} -->",
        entrypoint_integrity::expected_fingerprint("CLAUDE.md").expect("compiled fingerprint")
    )));
}

#[test]
fn test_validate_rejects_tweaked_entrypoint_fingerprint() {
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let temp_path = temp_dir.path().to_path_buf();
    let (success, _) = run_decapod(&temp_path, &["init", "--force"]);
    assert!(success, "decapod init should succeed");
    acquire_session(&temp_path);

    let path = temp_path.join("CLAUDE.md");
    let content = fs::read_to_string(&path).expect("read CLAUDE.md");
    let expected =
        entrypoint_integrity::expected_fingerprint("CLAUDE.md").expect("compiled fingerprint");
    let rewritten = content.replace(
        &format!("<!-- decapod-fingerprint: {expected} -->"),
        "<!-- decapod-fingerprint: 0000000000000000000000000000000000000000000000000000000000000000 -->",
    );
    fs::write(&path, rewritten).expect("rewrite fingerprint");

    let (success, output) =
        run_decapod(&temp_path, &["govern", "project-check", "--format", "json"]);
    assert!(
        !success,
        "validate must reject a tweaked fingerprint: {output}"
    );
    assert!(
        output.contains("Finding: entrypoint_fingerprint_mismatch"),
        "expected typed fingerprint finding. Output:\n{output}"
    );
    let content = fs::read_to_string(path).expect("read tweaked CLAUDE.md");
    assert!(content.contains("decapod-fingerprint: 000000000000"));
}

#[test]
fn test_validate_rejects_missing_entrypoint_metadata() {
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let temp_path = temp_dir.path().to_path_buf();
    let (success, _) = run_decapod(&temp_path, &["init", "--force"]);
    assert!(success, "decapod init should succeed");
    acquire_session(&temp_path);

    let path = temp_path.join("GEMINI.md");
    let content = fs::read_to_string(&path).expect("read GEMINI.md");
    let payload = content.lines().skip(2).collect::<Vec<_>>().join("\n");
    fs::write(path, payload).expect("remove entrypoint metadata");
    let (success, output) =
        run_decapod(&temp_path, &["govern", "project-check", "--format", "json"]);
    assert!(!success, "missing entrypoint metadata must fail validation");
    assert!(
        output.contains("Finding: entrypoint_metadata_missing"),
        "expected typed metadata finding. Output:\n{output}"
    );
}

#[test]
fn test_validate_rejects_malformed_entrypoint_metadata() {
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let temp_path = temp_dir.path().to_path_buf();
    let (success, _) = run_decapod(&temp_path, &["init", "--force"]);
    assert!(success, "decapod init should succeed");
    acquire_session(&temp_path);

    let path = temp_path.join("GEMINI.md");
    let content = fs::read_to_string(&path).expect("read GEMINI.md");
    let malformed = content.replace(
        &format!(
            "<!-- decapod-fingerprint: {} -->",
            entrypoint_integrity::expected_fingerprint("GEMINI.md").expect("compiled fingerprint")
        ),
        "<!-- decapod-fingerprint: -->",
    );
    fs::write(path, malformed).expect("malform entrypoint metadata");
    let (success, output) =
        run_decapod(&temp_path, &["govern", "project-check", "--format", "json"]);
    assert!(
        !success,
        "malformed entrypoint metadata must fail validation"
    );
    assert!(
        output.contains("Finding: entrypoint_metadata_malformed"),
        "expected typed metadata finding. Output:\n{output}"
    );
}

#[test]
fn test_validate_does_not_overwrite_payload_tamper() {
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let temp_path = temp_dir.path().to_path_buf();
    let (success, _) = run_decapod(
        &temp_path,
        &[
            "init",
            "--force",
            "--product-summary",
            "Local Records stores and retrieves structured records for project contributors.",
        ],
    );
    assert!(success, "decapod init should succeed");

    let path = temp_path.join("CODEX.md");
    let mut content = fs::read_to_string(&path).expect("read CODEX.md");
    content.push_str("\nmodified\n");
    fs::write(&path, content).expect("tamper CODEX.md");

    let (success, output) =
        run_decapod(&temp_path, &["govern", "project-check", "--format", "json"]);
    assert!(
        !success,
        "validation must fail without overwriting payload tamper: {output}"
    );
    let (success, output) = run_decapod(&temp_path, &["init", "--force"]);
    assert!(
        success,
        "explicit regeneration should restore entrypoint: {output}"
    );
    acquire_session(&temp_path);
    // Both tamper detection and explicit regeneration exercise prerequisites only.
    let (success, output) = run_decapod(&temp_path, &["govern", "project-check"]);
    assert!(
        success,
        "regenerated entrypoint prerequisite should pass: {output}"
    );
}

#[cfg(unix)]
#[test]
fn test_validate_rejects_entrypoint_symlink() {
    use std::os::unix::fs::symlink;

    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let temp_path = temp_dir.path().to_path_buf();
    let (success, _) = run_decapod(&temp_path, &["init", "--force"]);
    assert!(success, "decapod init should succeed");
    acquire_session(&temp_path);

    let path = temp_path.join("CODEX.md");
    fs::remove_file(&path).expect("remove CODEX.md");
    symlink(temp_path.join("AGENTS.md"), &path).expect("replace CODEX.md with symlink");
    let (success, output) =
        run_decapod(&temp_path, &["govern", "project-check", "--format", "json"]);
    assert!(!success, "entrypoint symlink must fail validation");
    assert!(
        output.contains("Finding: entrypoint_unsupported_file_type"),
        "expected typed file-type finding. Output:\n{output}"
    );
}

#[test]
fn test_agent_entrypoints_are_consistent_except_header() {
    let repo_root = resolve_repo_root();

    let root_claude = fs::read_to_string(repo_root.join("CLAUDE.md")).expect("read CLAUDE.md");
    let root_gemini = fs::read_to_string(repo_root.join("GEMINI.md")).expect("read GEMINI.md");
    let root_codex = fs::read_to_string(repo_root.join("CODEX.md")).expect("read CODEX.md");

    assert!(
        root_claude
            .lines()
            .nth(2)
            .is_some_and(|l| l.contains("CLAUDE.md")),
        "CLAUDE.md header should include CLAUDE.md"
    );
    assert_eq!(
        root_claude.lines().skip(3).collect::<Vec<_>>(),
        root_gemini.lines().skip(3).collect::<Vec<_>>(),
        "Root entrypoints should only differ by file-specific header: CLAUDE.md != GEMINI.md"
    );
    assert_eq!(
        root_claude.lines().skip(3).collect::<Vec<_>>(),
        root_codex.lines().skip(3).collect::<Vec<_>>(),
        "Root entrypoints should only differ by file-specific header: CLAUDE.md != CODEX.md"
    );

    let tpl_claude = assets::get_template("CLAUDE.md").expect("generated CLAUDE");
    let tpl_gemini = assets::get_template("GEMINI.md").expect("generated GEMINI");
    let tpl_codex = assets::get_template("CODEX.md").expect("generated CODEX");

    assert_eq!(
        tpl_claude.lines().skip(3).collect::<Vec<_>>(),
        tpl_gemini.lines().skip(3).collect::<Vec<_>>(),
        "Template entrypoints should only differ by file-specific header: CLAUDE.md != GEMINI.md"
    );
    assert_eq!(
        tpl_claude.lines().skip(3).collect::<Vec<_>>(),
        tpl_codex.lines().skip(3).collect::<Vec<_>>(),
        "Template entrypoints should only differ by file-specific header: CLAUDE.md != CODEX.md"
    );
}

#[test]
fn test_entrypoints_use_embedded_docs_paths_only() {
    let repo_root = resolve_repo_root();
    for file in ["CLAUDE.md", "GEMINI.md", "CODEX.md"] {
        let content =
            fs::read_to_string(repo_root.join(file)).unwrap_or_else(|_| panic!("read {file}"));
        assert!(
            !content.contains("(constitution/"),
            "{file} must not reference direct constitution/* filesystem paths"
        );
        assert!(
            !content.contains("decapod docs show"),
            "{file} must use constitution.get RPC instead of docs show"
        );
        assert!(
            content.contains("docs/PLAYBOOK"),
            "{file} must reference embedded docs path for operator playbook"
        );
        assert!(
            content.contains(".decapod/workspaces"),
            "{file} must mandate canonical Decapod worktree root"
        );
        assert!(
            content.contains("decapod todo add \"<task>\""),
            "{file} must require task creation before claim"
        );
        assert!(
            !content.contains(".claude/worktrees"),
            "{file} must never reference non-canonical .claude/worktrees path"
        );
    }
}

#[test]
fn test_top_level_docs_reference_existing_embedded_constitution_nodes() {
    let repo_root = resolve_repo_root();
    let readme = fs::read_to_string(repo_root.join("README.md")).expect("read README.md");
    let security = fs::read_to_string(repo_root.join("SECURITY.md")).expect("read SECURITY.md");

    assert!(
        readme.contains("assets/constitution.json") && readme.contains("core/DECAPOD"),
        "README.md should point to the embedded constitution asset section"
    );

    assert!(
        !security.contains("(constitution/"),
        "SECURITY.md should not instruct direct constitution file access"
    );
    assert!(
        security.contains("assets/constitution.json"),
        "SECURITY.md should point to the embedded constitution asset"
    );
    let constitution: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(repo_root.join("assets/constitution.json"))
            .expect("read embedded constitution"),
    )
    .expect("parse embedded constitution");
    for (document, node) in [
        (&readme, "core/DECAPOD"),
        (&security, "architecture/SECURITY"),
        (&security, "architecture/SECRETS"),
    ] {
        assert!(document.contains(node), "document must reference {node}");
        assert!(
            constitution["nodes"].get(node).is_some(),
            "documented constitution node {node} must exist"
        );
    }
    assert!(
        !security.contains("constitution.json#core/SECURITY"),
        "SECURITY.md must not restore the nonexistent legacy security node"
    );
}

#[test]
#[ignore = "Broken by constitution densification PR"]
fn test_intent_context_spec_contract_alignment() {
    let repo_root = resolve_repo_root();
    let readme = fs::read_to_string(repo_root.join("README.md")).expect("read README.md");
    let section = decapod::core::assets::active_orientation_id();
    let output = Command::new(resolve_decapod_bin())
        .args([
            "rpc",
            "--op",
            "constitution.get",
            "--params",
            &format!(r#"{{"section":"{section}"}}"#),
        ])
        .output()
        .expect("run decapod constitution.get");
    assert!(output.status.success(), "constitution.get failed");
    let core_decapod = String::from_utf8_lossy(&output.stdout);
    let lib_rs =
        fs::read_to_string(repo_root.join("src/decapod/lib.rs")).expect("read src/decapod/lib.rs");
    let cli_rs =
        fs::read_to_string(repo_root.join("src/decapod/cli.rs")).expect("read src/decapod/cli.rs");

    let contract_phrase =
        "turn intent into context, then context into explicit specifications before inference";

    assert!(
        readme.contains(contract_phrase),
        "README.md must state the intent->context->specifications flow"
    );
    assert!(
        core_decapod.contains(contract_phrase),
        "core/DECAPOD must state the intent->context->specifications flow"
    );
    assert!(
        lib_rs.contains(contract_phrase) || cli_rs.contains(contract_phrase),
        "src/decapod/lib.rs or src/decapod/cli.rs CLI about text must state the intent->context->specifications flow"
    );
}

#[test]
#[ignore = "Broken by constitution densification PR"]
fn test_core_decapod_routes_without_competing_with_agents() {
    let repo_root = resolve_repo_root();
    let asset = fs::read_to_string(repo_root.join("assets/constitution.json"))
        .expect("read assets/constitution.json");
    let graph: serde_json::Value = serde_json::from_str(&asset).expect("parse constitution asset");
    let core_decapod = graph["nodes"]["core/DECAPOD"]["content"].to_string();

    for marker in [
        "core/DECAPOD is a router",
        "Agent operating rules: use AGENTS.md",
        "Provider-specific shims",
        "Do not turn this router into generic documentation noise",
    ] {
        assert!(
            core_decapod.contains(marker),
            "core/DECAPOD should route scoped purposes: {marker}"
        );
    }
}
