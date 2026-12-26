use decapod::core::db::Connection;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::tempdir;

#[path = "support/live_recovery.rs"]
mod live_recovery;

fn run_cmd(repo_root: &Path, args: &[&str], envs: &[(&str, &str)]) -> Output {
    let exe = env!("CARGO_BIN_EXE_decapod");
    let mut cmd = Command::new(exe);
    cmd.current_dir(repo_root).args(args);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.output()
        .unwrap_or_else(|e| panic!("failed to run decapod {args:?}: {e}"))
}

fn init_git_repo(path: &Path) {
    Command::new("git")
        .current_dir(path)
        .args(["init"])
        .output()
        .expect("failed to init git repo");
    Command::new("git")
        .current_dir(path)
        .args(["config", "user.email", "test@test.com"])
        .output()
        .expect("failed to config git email");
    Command::new("git")
        .current_dir(path)
        .args(["config", "user.name", "test"])
        .output()
        .expect("failed to config git name");
    std::fs::write(path.join(".gitkeep"), "").ok();
    Command::new("git")
        .current_dir(path)
        .args(["add", "."])
        .output()
        .expect("failed to git add");
    Command::new("git")
        .current_dir(path)
        .args(["commit", "-m", "initial"])
        .output()
        .expect("failed to git commit");
}

#[test]
fn test_verify_deadlock_prevention() {
    let tmp = tempdir().unwrap();
    let main_repo = tmp.path().join("main_repo");
    std::fs::create_dir_all(&main_repo).unwrap();

    init_git_repo(&main_repo);

    // Initialize decapod in main repo
    let init = run_cmd(
        &main_repo,
        &[
            "init",
            "--backend",
            "sqlite",
            "--dir",
            ".",
            "--product-summary",
            "Work Ledger tracks task outcomes and their supporting verification evidence.",
        ],
        &[],
    );
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    // Disable container workspaces in config.toml for the test to avoid container_workspace_required blockers
    let config_path = main_repo.join(".decapod").join("config.toml");
    let mut config_content = std::fs::read_to_string(&config_path).unwrap();
    config_content = config_content.replace(
        "container_workspaces = true",
        "container_workspaces = false",
    );
    std::fs::write(&config_path, config_content).unwrap();

    // Commit the initialized files (including .decapod, AGENTS.md, etc.) so that they exist in worktrees
    Command::new("git")
        .current_dir(&main_repo)
        .args(["add", "-A"])
        .output()
        .expect("failed to git add all files");
    Command::new("git")
        .current_dir(&main_repo)
        .args(["commit", "-m", "add decapod init and entrypoints metadata"])
        .output()
        .expect("failed to git commit");

    // Create a worktree under .decapod/workspaces/test-wt
    let wt_path = main_repo
        .join(".decapod")
        .join("workspaces")
        .join("test-wt");
    std::fs::create_dir_all(wt_path.parent().unwrap()).unwrap();

    let wt_add = Command::new("git")
        .current_dir(&main_repo)
        .args([
            "worktree",
            "add",
            "-b",
            "agent/test-wt",
            wt_path.to_str().unwrap(),
        ])
        .output()
        .expect("failed to create git worktree");
    assert!(
        wt_add.status.success(),
        "git worktree add failed: {}",
        String::from_utf8_lossy(&wt_add.stderr)
    );

    // Acquire session in worktree repo
    let session = run_cmd(&wt_path, &["session", "acquire"], &[]);
    assert!(
        session.status.success(),
        "session acquire failed: {}",
        String::from_utf8_lossy(&session.stderr)
    );

    // Add task 1
    let add_1 = run_cmd(
        &wt_path,
        &["todo", "add", "Task 1", "--dir", ".", "--format", "json"],
        &[],
    );
    assert!(
        add_1.status.success(),
        "add 1 failed: {}",
        String::from_utf8_lossy(&add_1.stderr)
    );
    let stdout_1 = String::from_utf8_lossy(&add_1.stdout);
    let start_1 = stdout_1.find('{').unwrap();
    let add_1_json: serde_json::Value = serde_json::from_str(&stdout_1[start_1..]).unwrap();
    let todo_id_1 = add_1_json["id"].as_str().unwrap().to_string();

    // Add task 2
    let add_2 = run_cmd(
        &wt_path,
        &["todo", "add", "Task 2", "--dir", ".", "--format", "json"],
        &[],
    );
    assert!(
        add_2.status.success(),
        "add 2 failed: {}",
        String::from_utf8_lossy(&add_2.stderr)
    );
    let stdout_2 = String::from_utf8_lossy(&add_2.stdout);
    let start_2 = stdout_2.find('{').unwrap();
    let add_2_json: serde_json::Value = serde_json::from_str(&stdout_2[start_2..]).unwrap();
    let todo_id_2 = add_2_json["id"].as_str().unwrap().to_string();

    // Mark both tasks as done so their status is 'done'
    let done_1 = run_cmd(&wt_path, &["todo", "done", "--id", &todo_id_1], &[]);
    assert!(
        done_1.status.success(),
        "done 1 failed: {}",
        String::from_utf8_lossy(&done_1.stderr)
    );
    let done_2 = run_cmd(&wt_path, &["todo", "done", "--id", &todo_id_2], &[]);
    assert!(
        done_2.status.success(),
        "done 2 failed: {}",
        String::from_utf8_lossy(&done_2.stderr)
    );

    // Create a dummy plan.json so NEEDS_PLAN_APPROVAL check passes
    let plan = serde_json::json!({
        "schema_version": "1.0.0",
        "title": "Test Plan",
        "intent": "Test Intent",
        "state": "APPROVED",
        "todo_ids": [todo_id_1.clone(), todo_id_2.clone()],
        "proof_hooks": [],
        "unknowns": [],
        "human_questions": [],
        "stop_conditions": [],
        "unresolved_contradictions": [],
        "deferred_questions": [],
        "constraints": {
            "forbidden_paths": []
        },
        "updated_at": "2026-06-20T00:00:00Z"
    });
    decapod::core::governance_document::write_section(&wt_path, "plan", &plan).unwrap();
    decapod::core::governance_document::write_section(&main_repo, "plan", &plan).unwrap();

    // Manually force both tasks to have failed verification status in the SQLite DB
    let db_path = main_repo.join(".decapod/data/decapod.db");
    let conn = Connection::open(&db_path).unwrap();
    conn.execute(
        "INSERT INTO task_verification(todo_id, proof_plan, verification_artifacts, last_verified_at, last_verified_status, last_verified_notes, verification_policy_days, updated_at)
         VALUES(?1, '[\"validate_passes\"]', '{}', '2026-06-20T00:00:00Z', 'fail', 'Stale failure', 90, '2026-06-20T00:00:00Z')
         ON CONFLICT(todo_id) DO UPDATE SET last_verified_status = 'fail'",
        [&todo_id_1]
    ).unwrap();
    conn.execute(
        "INSERT INTO task_verification(todo_id, proof_plan, verification_artifacts, last_verified_at, last_verified_status, last_verified_notes, verification_policy_days, updated_at)
         VALUES(?1, '[\"validate_passes\"]', '{}', '2026-06-20T00:00:00Z', 'fail', 'Stale failure', 90, '2026-06-20T00:00:00Z')
         ON CONFLICT(todo_id) DO UPDATE SET last_verified_status = 'fail'",
        [&todo_id_2]
    ).unwrap();

    // 1. Standard validate should FAIL due to unverified done tasks
    let val_normal = run_cmd(&wt_path, &["validate"], &[]);
    let val_normal_combined = format!(
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&val_normal.stdout),
        String::from_utf8_lossy(&val_normal.stderr)
    );
    assert!(
        !val_normal.status.success(),
        "validate should fail when there are failed task verifications: {}",
        val_normal_combined
    );
    assert!(
        val_normal_combined.contains("PROOF_HOOK_FAILED"),
        "Expected PROOF_HOOK_FAILED error in: {}",
        val_normal_combined
    );

    assert!(val_normal_combined.contains("decapod qa verify recover"));
    assert!(val_normal_combined.contains("--artifact TODO_ID=FILE"));

    // Exercise the real recovery CLI and its child validation, not an injected
    // passing snapshot. Model historical completion whose proof rows are lost.
    conn.execute("DELETE FROM task_verification", []).unwrap();
    let completed_state = |id: &str| {
        conn.query_row(
            "SELECT status, completed_at, revision FROM tasks WHERE id = ?1",
            [id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            },
        )
        .unwrap()
    };
    let before = [completed_state(&todo_id_1), completed_state(&todo_id_2)];
    assert!(before.iter().all(|state| state.0 == "done"));
    std::fs::write(
        wt_path.join("recovery-proof.txt"),
        "current task material\n",
    )
    .unwrap();

    let missing = run_cmd(&wt_path, &["qa", "verify", "recover"], &[]);
    assert!(!missing.status.success());
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("requires fresh evidence"),
        "missing-artifact diagnostic: {missing:?}"
    );

    // An unrelated genuine governance failure must survive the narrowly scoped
    // completed-task exemption. The candidate executable runs actual validation.
    let mut unapproved = plan.clone();
    unapproved["state"] = serde_json::json!("DRAFT");
    decapod::core::governance_document::write_section(&wt_path, "plan", &unapproved).unwrap();
    decapod::core::governance_document::write_section(&main_repo, "plan", &unapproved).unwrap();
    let ids = format!("{todo_id_1},{todo_id_2}");
    let blocked = run_cmd(&wt_path, &["validate"], &[("DECAPOD_VERIFYING_TODO", &ids)]);
    let diagnostic = format!(
        "{}\n{}",
        String::from_utf8_lossy(&blocked.stdout),
        String::from_utf8_lossy(&blocked.stderr)
    );
    assert!(!blocked.status.success(), "{diagnostic}");
    assert!(diagnostic.contains("NEEDS_PLAN_APPROVAL"), "{diagnostic}");

    let first = format!("{todo_id_1}=recovery-proof.txt");
    let second = format!("{todo_id_2}=recovery-proof.txt");
    let recover = run_cmd(
        &wt_path,
        &[
            "qa",
            "verify",
            "recover",
            "--artifact",
            &first,
            "--artifact",
            &second,
        ],
        &[],
    );
    assert!(!recover.status.success(), "{recover:?}");
    assert!(
        String::from_utf8_lossy(&recover.stderr).contains("failing validation snapshot"),
        "recovery must reach real child validation and reject its failure: {recover:?}"
    );
    let recovery_diagnostic = String::from_utf8_lossy(&recover.stderr);
    assert!(recovery_diagnostic.contains("VALIDATION_CHILD_FAILED"));
    assert!(recovery_diagnostic.contains("NEEDS_PLAN_APPROVAL"));
    assert!(recovery_diagnostic.contains("decapod validate --format json"));
    assert!(recovery_diagnostic.contains("decapod qa verify recover"));
    assert!(!recovery_diagnostic.contains("qa verify prune"));
    assert_eq!(completed_state(&todo_id_1), before[0]);
    assert_eq!(completed_state(&todo_id_2), before[1]);
    let proof_rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM task_verification", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(
        proof_rows, 0,
        "failed real validation must not manufacture evidence"
    );
    let unverified: i64 = conn.query_row(
        "SELECT COUNT(*) FROM tasks t LEFT JOIN task_verification v ON v.todo_id = t.id WHERE t.status = 'done' AND v.todo_id IS NULL",
        [], |row| row.get(0),
    ).unwrap();
    assert_eq!(
        unverified, 2,
        "both historical completions remain unverified without pruning"
    );

    // Restore the independent fixture prerequisite for the existing prune
    // regression below. Recovery itself neither approved it nor reopened tasks.
    decapod::core::governance_document::write_section(&wt_path, "plan", &plan).unwrap();
    decapod::core::governance_document::write_section(&main_repo, "plan", &plan).unwrap();

    // 2. Prune verification of task 1 (reverts status to 'open' and deletes verification record)
    let prune_1 = run_cmd(&wt_path, &["qa", "verify", "prune", &todo_id_1], &[]);
    assert!(
        prune_1.status.success(),
        "prune 1 failed: {}",
        String::from_utf8_lossy(&prune_1.stderr)
    );

    // 3. Prune verification of task 2
    let prune_2 = run_cmd(&wt_path, &["qa", "verify", "prune", &todo_id_2], &[]);
    assert!(
        prune_2.status.success(),
        "prune 2 failed: {}",
        String::from_utf8_lossy(&prune_2.stderr)
    );

    // 4. The missing-proof prerequisite clears after both tasks return to open.
    // This does not claim complete publication readiness; the earlier refusal stays public.
    let val_post_prune = run_cmd(&wt_path, &["govern", "project-check"], &[]);
    assert!(
        val_post_prune.status.success(),
        "validate failed post-prune: stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&val_post_prune.stdout),
        String::from_utf8_lossy(&val_post_prune.stderr)
    );

    // 5. Mark task 1 done again
    let done_again_1 = run_cmd(&wt_path, &["todo", "done", "--id", &todo_id_1], &[]);
    assert!(
        done_again_1.status.success(),
        "done again 1 failed: {}",
        String::from_utf8_lossy(&done_again_1.stderr)
    );

    // 6. Regenerate verification baseline for task 1
    let regen_1 = run_cmd(&wt_path, &["qa", "verify", "regen", &todo_id_1], &[]);
    assert!(
        regen_1.status.success(),
        "regen 1 failed: stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&regen_1.stdout),
        String::from_utf8_lossy(&regen_1.stderr)
    );

    // 7. Verify task 1 is indeed in 'pass' verification state now
    let verify_status_1 = run_cmd(&wt_path, &["qa", "verify", "todo", &todo_id_1], &[]);
    assert!(
        verify_status_1.status.success(),
        "verify status 1 check failed: stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&verify_status_1.stdout),
        String::from_utf8_lossy(&verify_status_1.stderr)
    );
}

#[test]
fn test_verify_replay_excludes_target_from_missing_plan_gate() {
    let tmp = tempdir().unwrap();
    let main_repo = tmp.path().join("main_repo");
    std::fs::create_dir_all(&main_repo).unwrap();

    init_git_repo(&main_repo);

    let init = run_cmd(
        &main_repo,
        &["init", "--backend", "sqlite", "--dir", "."],
        &[],
    );
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    let config_path = main_repo.join(".decapod").join("config.toml");
    let mut config_content = std::fs::read_to_string(&config_path).unwrap();
    config_content = config_content.replace(
        "container_workspaces = true",
        "container_workspaces = false",
    );
    std::fs::write(&config_path, config_content).unwrap();

    Command::new("git")
        .current_dir(&main_repo)
        .args(["add", "-A"])
        .output()
        .expect("failed to git add all files");
    Command::new("git")
        .current_dir(&main_repo)
        .args(["commit", "-m", "add decapod init and entrypoints metadata"])
        .output()
        .expect("failed to git commit");

    let wt_path = main_repo
        .join(".decapod")
        .join("workspaces")
        .join("test-wt-missing-plan");
    std::fs::create_dir_all(wt_path.parent().unwrap()).unwrap();

    let wt_add = Command::new("git")
        .current_dir(&main_repo)
        .args([
            "worktree",
            "add",
            "-b",
            "agent/test-wt-missing-plan",
            wt_path.to_str().unwrap(),
        ])
        .output()
        .expect("failed to create git worktree");
    assert!(
        wt_add.status.success(),
        "git worktree add failed: {}",
        String::from_utf8_lossy(&wt_add.stderr)
    );

    let session = run_cmd(&wt_path, &["session", "acquire"], &[]);
    assert!(
        session.status.success(),
        "session acquire failed: {}",
        String::from_utf8_lossy(&session.stderr)
    );

    let add = run_cmd(
        &wt_path,
        &[
            "todo",
            "add",
            "Task without governed plan",
            "--dir",
            ".",
            "--format",
            "json",
        ],
        &[],
    );
    assert!(
        add.status.success(),
        "add failed: {}",
        String::from_utf8_lossy(&add.stderr)
    );
    let stdout = String::from_utf8_lossy(&add.stdout);
    let start = stdout.find('{').unwrap();
    let add_json: serde_json::Value = serde_json::from_str(&stdout[start..]).unwrap();
    let todo_id = add_json["id"].as_str().unwrap().to_string();

    let done = run_cmd(&wt_path, &["todo", "done", "--id", &todo_id], &[]);
    assert!(
        done.status.success(),
        "done failed: {}",
        String::from_utf8_lossy(&done.stderr)
    );

    let regen = run_cmd(&wt_path, &["qa", "verify", "regen", &todo_id], &[]);
    assert!(
        regen.status.success(),
        "regen failed: stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&regen.stdout),
        String::from_utf8_lossy(&regen.stderr)
    );
    let verify = run_cmd(&wt_path, &["qa", "verify", "todo", &todo_id], &[]);
    assert!(
        verify.status.success(),
        "verify should not fail the target TODO on the missing-plan gate: stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&verify.stdout),
        String::from_utf8_lossy(&verify.stderr)
    );

    let validate = run_cmd(&wt_path, &["validate"], &[]);
    let validate_combined = format!(
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&validate.stdout),
        String::from_utf8_lossy(&validate.stderr)
    );
    assert!(
        !validate.status.success(),
        "regular validation should still require a governed plan after completion"
    );
    assert!(
        validate_combined.contains("NEEDS_PLAN_APPROVAL"),
        "expected regular validation to keep the missing-plan gate: {}",
        validate_combined
    );
}

#[test]
fn test_verify_recover_and_regen_json_surface_scoped_blockers_without_leaking() {
    let tmp = tempdir().unwrap();
    let main_repo = tmp.path().join("main_repo");
    std::fs::create_dir_all(&main_repo).unwrap();

    init_git_repo(&main_repo);
    std::fs::write(main_repo.join("README.md"), "# diag test\n").unwrap();
    assert!(
        Command::new("git")
            .current_dir(&main_repo)
            .args(["add", "README.md"])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .current_dir(&main_repo)
            .args(["commit", "-m", "initial commit"])
            .status()
            .unwrap()
            .success()
    );

    let agent_env = [("DECAPOD_AGENT_ID", "diag-agent")];
    let init = run_cmd(
        &main_repo,
        &[
            "init",
            "--backend",
            "sqlite",
            "--dir",
            ".",
            "--proof",
            "--no-container-workspaces",
            "--product-summary",
            "Scoped validation diagnostics test repo",
            "--architecture-direction",
            "Single-crate Rust CLI",
        ],
        &agent_env,
    );
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );
    assert!(
        Command::new("git")
            .current_dir(&main_repo)
            .args(["add", "-A"])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .current_dir(&main_repo)
            .args(["commit", "-m", "init decapod"])
            .status()
            .unwrap()
            .success()
    );

    let session = run_cmd(&main_repo, &["session", "acquire"], &agent_env);
    assert!(
        session.status.success(),
        "session acquire failed: {}",
        String::from_utf8_lossy(&session.stderr)
    );

    let add_active = run_cmd(
        &main_repo,
        &[
            "todo",
            "add",
            "Active workspace task",
            "--dir",
            ".",
            "--format",
            "json",
        ],
        &agent_env,
    );
    assert!(
        add_active.status.success(),
        "active todo add failed: {}",
        String::from_utf8_lossy(&add_active.stderr)
    );
    let active_stdout = String::from_utf8_lossy(&add_active.stdout);
    let active_json: serde_json::Value =
        serde_json::from_str(&active_stdout[active_stdout.find('{').unwrap()..]).unwrap();
    let active_todo_id = active_json["id"].as_str().unwrap().to_string();

    let claim = run_cmd(
        &main_repo,
        &["todo", "claim", "--id", &active_todo_id],
        &agent_env,
    );
    assert!(
        claim.status.success(),
        "todo claim failed: {}",
        String::from_utf8_lossy(&claim.stderr)
    );

    let add = run_cmd(
        &main_repo,
        &[
            "todo",
            "add",
            "Secret task title https://secret.invalid/token?cred=raw",
            "--dir",
            ".",
            "--format",
            "json",
        ],
        &agent_env,
    );
    assert!(
        add.status.success(),
        "todo add failed: {}",
        String::from_utf8_lossy(&add.stderr)
    );
    let add_stdout = String::from_utf8_lossy(&add.stdout);
    let add_json: serde_json::Value =
        serde_json::from_str(&add_stdout[add_stdout.find('{').unwrap()..]).unwrap();
    let todo_id = add_json["id"].as_str().unwrap().to_string();

    let ensure_branch = format!("agent/diag-agent/{active_todo_id}-diag");
    let ensure = run_cmd(
        &main_repo,
        &["workspace", "ensure", "--branch", &ensure_branch],
        &agent_env,
    );
    assert!(
        ensure.status.success(),
        "workspace ensure failed: stdout={} stderr={}",
        String::from_utf8_lossy(&ensure.stdout),
        String::from_utf8_lossy(&ensure.stderr)
    );
    let ensure_stdout = String::from_utf8_lossy(&ensure.stdout);
    let ensure_json: serde_json::Value =
        serde_json::from_str(&ensure_stdout[ensure_stdout.find('{').unwrap()..]).unwrap();
    let wt_path = std::path::PathBuf::from(ensure_json["worktree_path"].as_str().unwrap());

    std::fs::write(
        wt_path.join("recovery-proof.txt"),
        "secret-artifact-payload\n",
    )
    .unwrap();
    let db_path = decapod::core::todo::todo_db_path(&main_repo.join(".decapod/data"));
    let conn = Connection::open(&db_path).unwrap();
    conn.execute("UPDATE tasks SET status = 'done' WHERE id = ?1", [&todo_id])
        .unwrap();
    conn.execute(
        "INSERT INTO task_verification(todo_id, proof_plan, verification_artifacts, last_verified_at, last_verified_status, last_verified_notes, verification_policy_days, updated_at)
         VALUES(?1, '[\"validate_passes\"]', '{}', '2026-06-20T00:00:00Z', 'fail', 'Stale failure', 90, '2026-06-20T00:00:00Z')
         ON CONFLICT(todo_id) DO UPDATE SET last_verified_status = 'fail'",
        [&todo_id],
    )
    .unwrap();
    let (done_status, done_revision): (String, i64) = conn
        .query_row(
            "SELECT status, revision FROM tasks WHERE id = ?1",
            [&todo_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(done_status, "done");

    // 1. With governed plan still in DRAFT, scoped recover --json must emit
    // structured JSON and stderr identifying project_gates / NEEDS_PLAN_APPROVAL
    // with no raw leaks.
    let artifact_arg = format!("{todo_id}=recovery-proof.txt");
    let recover_draft = run_cmd(
        &wt_path,
        &[
            "qa",
            "verify",
            "recover",
            "--artifact",
            &artifact_arg,
            "--json",
        ],
        &agent_env,
    );
    assert!(!recover_draft.status.success(), "{recover_draft:?}");
    let draft_stdout = String::from_utf8_lossy(&recover_draft.stdout);
    let draft_stderr = String::from_utf8_lossy(&recover_draft.stderr);
    let draft_start = draft_stdout.find('{').unwrap_or_else(|| {
        panic!("expected JSON failure output in stdout={draft_stdout:?} stderr={draft_stderr:?}")
    });
    let draft_json: serde_json::Value = serde_json::from_str(&draft_stdout[draft_start..]).unwrap();
    assert_eq!(draft_json["status"], "error");
    assert_eq!(draft_json["error"], "VALIDATION_CHILD_FAILED");
    assert_eq!(draft_json["phase"], "initial");
    assert_eq!(draft_json["stage"], "project_gates");
    assert_eq!(draft_json["scope"], "publication_readiness");
    assert!(
        draft_json["labels"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l == "NEEDS_PLAN_APPROVAL"),
        "expected NEEDS_PLAN_APPROVAL in {draft_json}"
    );
    assert!(draft_stderr.contains("failing validation snapshot"));
    assert!(draft_stderr.contains("VALIDATION_CHILD_FAILED"));
    assert!(draft_stderr.contains("NEEDS_PLAN_APPROVAL"));
    for secret in ["secret.invalid", "cred=raw", "secret-artifact-payload"] {
        assert!(!draft_stdout.contains(secret), "stdout leaked {secret}");
        assert!(!draft_stderr.contains(secret), "stderr leaked {secret}");
    }

    // 2. Re-approve plan; unscoped validate now fails on PROOF_HOOK_FAILED, while
    // scoped recover/regen scopes out the target todo and exposes the deeper blocker.
    let approve = run_cmd(&wt_path, &["govern", "plan", "approve"], &agent_env);
    assert!(
        approve.status.success(),
        "plan approve failed: {}",
        String::from_utf8_lossy(&approve.stderr)
    );

    let unscoped = run_cmd(&wt_path, &["validate", "--format", "json"], &agent_env);
    assert!(!unscoped.status.success());
    assert!(
        String::from_utf8_lossy(&unscoped.stdout).contains("PROOF_HOOK_FAILED"),
        "expected unscoped validate to stop on PROOF_HOOK_FAILED: {}",
        String::from_utf8_lossy(&unscoped.stdout)
    );

    let recover_scoped = run_cmd(
        &wt_path,
        &[
            "qa",
            "verify",
            "recover",
            "--artifact",
            &artifact_arg,
            "--json",
        ],
        &agent_env,
    );
    assert!(!recover_scoped.status.success(), "{recover_scoped:?}");
    let scoped_stdout = String::from_utf8_lossy(&recover_scoped.stdout);
    let scoped_stderr = String::from_utf8_lossy(&recover_scoped.stderr);
    let scoped_start = scoped_stdout.find('{').unwrap_or_else(|| {
        panic!("expected JSON failure output in stdout={scoped_stdout:?} stderr={scoped_stderr:?}")
    });
    let scoped_json: serde_json::Value =
        serde_json::from_str(&scoped_stdout[scoped_start..]).unwrap();
    assert_eq!(scoped_json["status"], "error");
    assert_eq!(scoped_json["error"], "VALIDATION_CHILD_FAILED");
    assert_eq!(scoped_json["phase"], "initial");
    assert!(
        !scoped_json["stage"].is_null(),
        "expected stage in scoped JSON: {scoped_json}"
    );
    let scoped_labels = scoped_json["labels"].as_array().unwrap();
    assert!(
        !scoped_labels.is_empty(),
        "expected specific safe blocker label(s) beyond aggregate proof hook: {scoped_json}"
    );
    assert!(
        scoped_labels.iter().all(|l| l != "NEEDS_PLAN_APPROVAL"),
        "expected NEEDS_PLAN_APPROVAL cleared after plan approve: {scoped_json}"
    );
    assert!(scoped_stderr.contains("failing validation snapshot"));
    assert!(scoped_stderr.contains("stage="));
    for secret in ["secret.invalid", "cred=raw", "secret-artifact-payload"] {
        assert!(!scoped_stdout.contains(secret), "stdout leaked {secret}");
        assert!(!scoped_stderr.contains(secret), "stderr leaked {secret}");
    }

    let (after_recover_status, after_recover_revision): (String, i64) = conn
        .query_row(
            "SELECT status, revision FROM tasks WHERE id = ?1",
            [&todo_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    let after_recover_ver_status: String = conn
        .query_row(
            "SELECT last_verified_status FROM task_verification WHERE todo_id = ?1",
            [&todo_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(after_recover_status, done_status);
    assert_eq!(after_recover_revision, done_revision);
    assert_eq!(after_recover_ver_status, "fail");

    // 3. Delete the stale task_verification row and verify `qa verify regen --json`
    // surfaces the same safe failure JSON without writing task_verification or mutating the task.
    conn.execute(
        "DELETE FROM task_verification WHERE todo_id = ?1",
        [&todo_id],
    )
    .unwrap();
    let regen = run_cmd(
        &wt_path,
        &[
            "qa",
            "verify",
            "regen",
            &todo_id,
            "--artifact",
            "recovery-proof.txt",
            "--json",
        ],
        &agent_env,
    );
    assert!(!regen.status.success(), "{regen:?}");
    let regen_stdout = String::from_utf8_lossy(&regen.stdout);
    let regen_stderr = String::from_utf8_lossy(&regen.stderr);
    let regen_start = regen_stdout.find('{').unwrap_or_else(|| {
        panic!("expected JSON failure output in stdout={regen_stdout:?} stderr={regen_stderr:?}")
    });
    let regen_json: serde_json::Value = serde_json::from_str(&regen_stdout[regen_start..]).unwrap();
    assert_eq!(regen_json["status"], "error");
    assert_eq!(regen_json["error"], "VALIDATION_CHILD_FAILED");
    assert_eq!(regen_json["phase"], "regen");
    assert_eq!(regen_json["todo_id"], todo_id);
    assert!(!regen_json["stage"].is_null());
    assert!(!regen_json["labels"].as_array().unwrap().is_empty());
    for secret in ["secret.invalid", "cred=raw", "secret-artifact-payload"] {
        assert!(!regen_stdout.contains(secret), "stdout leaked {secret}");
        assert!(!regen_stderr.contains(secret), "stderr leaked {secret}");
    }

    let (final_status, final_revision): (String, i64) = conn
        .query_row(
            "SELECT status, revision FROM tasks WHERE id = ?1",
            [&todo_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(final_status, "done");
    assert_eq!(final_revision, done_revision);
    let verifications: i64 = conn
        .query_row("SELECT COUNT(*) FROM task_verification", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(
        verifications, 0,
        "failing regen must never write task_verification rows"
    );
}
