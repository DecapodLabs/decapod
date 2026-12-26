//! Integration qualification for issue #2236:
//! - Request-scoped native actor isolation in `workspace.status`, `agent.init`,
//!   `agent.registry.query`, `todo.claim`, `store.upsert`, and `validate.run`
//! - No process-global `DECAPOD_AGENT_ID` / `DECAPOD_SESSION_PASSWORD` / cwd bleed
//!   even when the embedding host process has a conflicting ambient actor/credential
//! - Concurrent multi-actor competing claims on the same repo and isolated multi-repo calls
//! - Denial on wrong credential, unauthenticated discovery, wrong actor, and stale custody
//! - CLI / CLI-RPC / native library parity for `workspace.status`
//! - Supervised validation worker identity isolation, cancellation, and unsupported-profile boundary

use decapod::{LibraryRpcRequest, execute_library_rpc};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Barrier};
use tempfile::TempDir;

const AMBIENT_CONFLICT_ENV_GUARD: &str = "DECAPOD_TEST_2236_CHILD_ACTIVE";
const CONFLICTING_AMBIENT_ACTOR: &str = "ambient-attacker-actor";
const CONFLICTING_AMBIENT_PASSWORD: &str = "ambient-wrong-secret-0123456789abcdef";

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
    "DECAPOD_AGENT_ID",
    "DECAPOD_SESSION_PASSWORD",
    "DECAPOD_AGENT_PROVIDER",
    "DECAPOD_SESSION_ID",
    "DECAPOD_TASK_ID",
];

fn decapod_bin() -> PathBuf {
    let cargo_bin = env!("CARGO_BIN_EXE_decapod");
    if let Ok(path) = Path::new(cargo_bin).canonicalize() {
        return path;
    }
    PathBuf::from(cargo_bin)
}

fn clean_decapod_cmd(dir: &Path, args: &[&str], envs: &[(&str, &str)]) -> Command {
    let mut cmd = Command::new(decapod_bin());
    for name in PARENT_CI_CONTEXT {
        cmd.env_remove(name);
    }
    cmd.current_dir(dir)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd
}

fn init_scratch_repo(name: &str) -> (TempDir, PathBuf) {
    let tmp = TempDir::new().expect("tempdir");
    let dir = tmp.path().canonicalize().expect("canonicalize tempdir");

    for git_args in [
        vec!["init", "-b", "master"],
        vec!["config", "user.name", "Decapod Test"],
        vec!["config", "user.email", "decapod-test@example.com"],
    ] {
        let out = Command::new("git")
            .current_dir(&dir)
            .args(&git_args)
            .output()
            .expect("git config/init");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            git_args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    let init = clean_decapod_cmd(
        &dir,
        &[
            "init",
            "--force",
            "--backend",
            "sqlite",
            "--dir",
            dir.to_str().unwrap(),
            "--no-container-workspaces",
            "--isolation-mode",
            "worktree",
            "--no-ci",
            "--product-name",
            name,
            "--product-summary",
            "Isolated test repository for native actor and worker qualification.",
        ],
        &[],
    )
    .output()
    .expect("decapod init");
    assert!(
        init.status.success(),
        "decapod init failed: stdout={} stderr={}",
        String::from_utf8_lossy(&init.stdout),
        String::from_utf8_lossy(&init.stderr)
    );

    // Create an initial commit so linked worktrees can branch cleanly from HEAD.
    let add = Command::new("git")
        .current_dir(&dir)
        .args(["add", "-A"])
        .output()
        .expect("git add");
    assert!(add.status.success(), "git add failed");
    let commit = Command::new("git")
        .current_dir(&dir)
        .args(["commit", "-m", "chore: initial decapod scaffold"])
        .output()
        .expect("git commit");
    assert!(
        commit.status.success(),
        "git commit failed: {}",
        String::from_utf8_lossy(&commit.stderr)
    );

    (tmp, dir)
}

fn lib_rpc(
    cwd: &Path,
    agent_id: &str,
    session_password: Option<&str>,
    op: &str,
    params: Value,
) -> Result<decapod::core::rpc::RpcResponse, decapod::core::error::DecapodError> {
    execute_library_rpc(
        LibraryRpcRequest {
            cwd: cwd.to_path_buf(),
            agent_id: agent_id.to_string(),
            session_password: session_password.map(str::to_string),
            op: op.to_string(),
            params,
            request_id: None,
        },
        None,
    )
}

fn acquire_native_session(repo: &Path, agent_id: &str, password: &str) {
    let resp = lib_rpc(
        repo,
        agent_id,
        None,
        "session.acquire",
        json!({ "password": password }),
    )
    .expect("session.acquire should succeed");
    assert!(resp.success, "session.acquire failed: {resp:?}");
    let result = resp.result.expect("session.acquire result");
    assert_eq!(result["agent_id"], json!(agent_id));
}

fn create_task_native(repo: &Path, agent_id: &str, _password: &str, title: &str) -> String {
    let args = decapod::core::todo::TodoCommand::Add {
        title: title.to_string(),
        description: "Created via native library API".to_string(),
        priority: "high".to_string(),
        tags: String::new(),
        owner: String::new(),
        due: None,
        r#ref: String::new(),
        scope: String::new(),
        dir: Some(repo.to_string_lossy().to_string()),
        depends_on: String::new(),
        blocks: String::new(),
        parent: None,
        one_shot: 0,
    };
    let store_root = repo.join(".decapod/data");
    decapod::core::todo::initialize_todo_db(&store_root).expect("initialize_todo_db");
    let res = decapod::core::todo::add_task_for_actor(&store_root, &args, Some(agent_id))
        .expect("add_task_for_actor should succeed");
    res.get("id")
        .and_then(Value::as_str)
        .expect("task id")
        .to_string()
}

fn claim_task_native(
    repo: &Path,
    agent_id: &str,
    password: &str,
    task_id: &str,
) -> decapod::core::rpc::RpcResponse {
    lib_rpc(
        repo,
        agent_id,
        Some(password),
        "todo.claim",
        json!({ "id": task_id }),
    )
    .expect("todo.claim RPC should return envelope")
}

fn ensure_worktree_native(repo: &Path, agent_id: &str, password: &str, branch: &str) -> PathBuf {
    let resp = lib_rpc(
        repo,
        agent_id,
        Some(password),
        "workspace.ensure",
        json!({ "branch": branch }),
    )
    .expect("workspace.ensure should succeed");
    assert!(resp.success, "workspace.ensure failed: {resp:?}");
    let wt = resp
        .result
        .expect("workspace.ensure result")
        .get("worktree_path")
        .and_then(Value::as_str)
        .expect("worktree_path")
        .to_string();
    PathBuf::from(wt)
}

fn spawn_with_conflicting_ambient_env(exact_test_name: &str) {
    let exe = std::env::current_exe().expect("current_exe");
    let mut cmd = Command::new(exe);
    for name in PARENT_CI_CONTEXT {
        cmd.env_remove(name);
    }
    let output = cmd
        .args(["--exact", exact_test_name, "--nocapture"])
        .env(AMBIENT_CONFLICT_ENV_GUARD, "1")
        .env("DECAPOD_AGENT_ID", CONFLICTING_AMBIENT_ACTOR)
        .env("DECAPOD_SESSION_PASSWORD", CONFLICTING_AMBIENT_PASSWORD)
        .env("DECAPOD_AGENT_PROVIDER", "ambient-rogue-provider")
        .env("DECAPOD_SESSION_ID", "ambient-rogue-session")
        .env("DECAPOD_TASK_ID", "ambient_rogue_task")
        .output()
        .expect("spawn isolated child test binary");

    assert!(
        output.status.success(),
        "child test '{exact_test_name}' failed under conflicting ambient env:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn separate_process_conflicting_ambient_actor_isolation_and_custody() {
    if std::env::var(AMBIENT_CONFLICT_ENV_GUARD).as_deref() != Ok("1") {
        spawn_with_conflicting_ambient_env(
            "separate_process_conflicting_ambient_actor_isolation_and_custody",
        );
        return;
    }

    // Confirm the test process truly carries conflicting ambient identity & credentials.
    assert_eq!(
        std::env::var("DECAPOD_AGENT_ID").as_deref(),
        Ok(CONFLICTING_AMBIENT_ACTOR)
    );
    assert_eq!(
        std::env::var("DECAPOD_SESSION_PASSWORD").as_deref(),
        Ok(CONFLICTING_AMBIENT_PASSWORD)
    );

    let (_tmp, repo) = init_scratch_repo("ActorIsolationRepo");
    let pw_alpha = "alpha-session-secret-0123456789abcdef";
    let pw_beta = "beta-session-secret-fedcba9876543210";

    acquire_native_session(&repo, "actor-alpha", pw_alpha);
    acquire_native_session(&repo, "actor-beta", pw_beta);

    let task_id = create_task_native(&repo, "actor-alpha", pw_alpha, "Isolated workspace task");
    let claim = claim_task_native(&repo, "actor-alpha", pw_alpha, &task_id);
    assert!(claim.success, "alpha claim should succeed: {claim:?}");

    let branch = format!("agent/actor-alpha/{task_id}-isolated");
    let wt_alpha = ensure_worktree_native(&repo, "actor-alpha", pw_alpha, &branch);
    assert!(wt_alpha.is_dir(), "worktree should exist at {wt_alpha:?}");

    // 1. Authenticated owner receives bound authoring scope (`can_work == true`).
    let owner_status = lib_rpc(
        &wt_alpha,
        "actor-alpha",
        Some(pw_alpha),
        "workspace.status",
        json!({}),
    )
    .expect("owner workspace.status");
    assert!(owner_status.success);
    let owner_res = owner_status.result.expect("owner result");
    assert_eq!(
        owner_res["can_work"],
        json!(true),
        "owner must be able to work"
    );
    assert_eq!(owner_res["git_branch"], json!(branch));
    assert!(
        owner_status.blocked_by.is_empty(),
        "owner should have no blockers: {:?}",
        owner_status.blocked_by
    );

    // 2. Other authenticated actor has zero authoring scope on alpha's worktree.
    let beta_status = lib_rpc(
        &wt_alpha,
        "actor-beta",
        Some(pw_beta),
        "workspace.status",
        json!({}),
    )
    .expect("beta workspace.status");
    assert!(beta_status.success);
    let beta_res = beta_status.result.expect("beta result");
    assert_eq!(
        beta_res["can_work"],
        json!(false),
        "non-owner actor must not get authoring scope"
    );
    assert!(
        !beta_status.blocked_by.is_empty(),
        "non-owner actor must receive custody blocker"
    );

    // 3. Unauthenticated discovery request naming the owner gets NO authoring scope:
    // actor strings alone never establish authority.
    let discovery_status = lib_rpc(
        &wt_alpha,
        "actor-alpha",
        None,
        "workspace.status",
        json!({}),
    )
    .expect("discovery workspace.status");
    assert!(discovery_status.success);
    let discovery_res = discovery_status.result.expect("discovery result");
    assert_eq!(
        discovery_res["can_work"],
        json!(false),
        "unauthenticated discovery naming owner must not receive authoring scope"
    );
    assert!(!discovery_status.blocked_by.is_empty());

    // 4. Wrong credential for owner is strictly refused.
    let wrong_pw_err = lib_rpc(
        &wt_alpha,
        "actor-alpha",
        Some("wrong-password-for-alpha-0123456789"),
        "workspace.status",
        json!({}),
    )
    .unwrap_err();
    assert!(
        wrong_pw_err.to_string().contains("INVALID_SESSION"),
        "wrong credential must be refused with INVALID_SESSION, got: {wrong_pw_err}"
    );

    // 5. Using beta's password while claiming actor-alpha is strictly refused.
    let cross_pw_err = lib_rpc(
        &wt_alpha,
        "actor-alpha",
        Some(pw_beta),
        "workspace.status",
        json!({}),
    )
    .unwrap_err();
    assert!(
        cross_pw_err.to_string().contains("INVALID_SESSION"),
        "cross-actor password must be refused with INVALID_SESSION, got: {cross_pw_err}"
    );

    // 6. `agent.init` respects the exact same request-scoped auth contract.
    let init_owner = lib_rpc(
        &wt_alpha,
        "actor-alpha",
        Some(pw_alpha),
        "agent.init",
        json!({}),
    )
    .expect("owner agent.init");
    assert!(init_owner.success);
    assert!(
        init_owner.context_capsule.is_some(),
        "authenticated owner should receive context capsule"
    );

    let init_discovery = lib_rpc(&wt_alpha, "actor-alpha", None, "agent.init", json!({}))
        .expect("discovery agent.init");
    assert!(init_discovery.success);
    assert!(
        init_discovery.context_capsule.is_none(),
        "unauthenticated discovery agent.init must not grant authoring capsule"
    );

    let init_wrong_pw = lib_rpc(
        &wt_alpha,
        "actor-alpha",
        Some("wrong-password-for-alpha-0123456789"),
        "agent.init",
        json!({}),
    )
    .unwrap_err();
    assert!(init_wrong_pw.to_string().contains("INVALID_SESSION"));

    // 7. `agent.registry.query` never bleeds ambient DECAPOD_AGENT_ID / PROVIDER / TASK_ID.
    let reg_owner = lib_rpc(
        &wt_alpha,
        "actor-alpha",
        Some(pw_alpha),
        "agent.registry.query",
        json!({ "active_only": true }),
    )
    .expect("owner agent.registry.query");
    assert!(reg_owner.success);
    let agents = reg_owner.result.expect("reg result")["agents"]
        .as_array()
        .expect("agents array")
        .clone();
    assert_eq!(agents.len(), 1);
    assert_eq!(agents[0]["agent_id"], json!("actor-alpha"));
    assert_eq!(agents[0]["provider"], json!("native-library"));
    assert!(agents[0]["active_task_id"].is_null());

    let reg_unauth = lib_rpc(
        &wt_alpha,
        "actor-alpha",
        None,
        "agent.registry.query",
        json!({ "active_only": true }),
    )
    .unwrap_err();
    assert!(
        reg_unauth.to_string().contains("INVALID_SESSION"),
        "unauthenticated agent.registry.query must be refused, got: {reg_unauth}"
    );

    // 8. Linked worktree `session.acquire` must NOT shadow an active main-repo session.
    let shadow_attempt = lib_rpc(
        &wt_alpha,
        "actor-alpha",
        None,
        "session.acquire",
        json!({ "password": "attacker-shadow-password-0123456789" }),
    )
    .expect("session.acquire in worktree");
    assert!(shadow_attempt.success);
    assert_eq!(
        shadow_attempt.result.expect("shadow result")["status"],
        json!("already_active"),
        "worktree session.acquire must preserve existing governance-root session"
    );
    // Confirm original password still works and attacker shadow password is still refused.
    assert!(
        lib_rpc(
            &wt_alpha,
            "actor-alpha",
            Some(pw_alpha),
            "workspace.status",
            json!({}),
        )
        .is_ok()
    );
    assert!(
        lib_rpc(
            &wt_alpha,
            "actor-alpha",
            Some("attacker-shadow-password-0123456789"),
            "workspace.status",
            json!({}),
        )
        .is_err()
    );

    // 9. Broker audit log must attribute `todo.claim` to `actor-alpha`, never the conflicting ambient actor.
    let db_path = repo.join(".decapod/data/decapod.db");
    let conn = decapod::core::db::db_connect(&db_path.to_string_lossy()).expect("open db");
    let leaked_count: i64 = conn
        .query_row(
            "SELECT count(*) FROM events WHERE stream='broker' AND json_extract(payload, '$.op')='todo.claim' AND json_extract(payload, '$.caller_agent_id')=?1",
            [CONFLICTING_AMBIENT_ACTOR],
            |r| r.get(0),
        )
        .expect("query leaked broker events");
    assert_eq!(
        leaked_count, 0,
        "broker audit events must never attribute native todo.claim to conflicting ambient DECAPOD_AGENT_ID"
    );
    let alpha_count: i64 = conn
        .query_row(
            "SELECT count(*) FROM events WHERE stream='broker' AND json_extract(payload, '$.op')='todo.claim' AND json_extract(payload, '$.caller_agent_id')=?1",
            ["actor-alpha"],
            |r| r.get(0),
        )
        .expect("query alpha broker events");
    assert!(
        alpha_count >= 1,
        "broker audit events must record explicit caller_agent_id='actor-alpha'"
    );
}

#[test]
fn concurrent_multi_actor_competing_claims_and_separate_repos_under_conflicting_ambient_env() {
    if std::env::var(AMBIENT_CONFLICT_ENV_GUARD).as_deref() != Ok("1") {
        spawn_with_conflicting_ambient_env(
            "concurrent_multi_actor_competing_claims_and_separate_repos_under_conflicting_ambient_env",
        );
        return;
    }

    assert_eq!(
        std::env::var("DECAPOD_AGENT_ID").as_deref(),
        Ok(CONFLICTING_AMBIENT_ACTOR)
    );
    let cwd_before = std::env::current_dir().expect("cwd before");

    let (_tmp1, repo1) = init_scratch_repo("ConcurrentRepoOne");
    let (_tmp2, repo2) = init_scratch_repo("ConcurrentRepoTwo");

    let pw_one = "repo1-actor-one-secret-0123456789abcd";
    let pw_two = "repo1-actor-two-secret-abcdef01234567";
    let pw_three = "repo2-actor-three-secret-9876543210fe";

    acquire_native_session(&repo1, "actor-one", pw_one);
    acquire_native_session(&repo1, "actor-two", pw_two);
    acquire_native_session(&repo2, "actor-three", pw_three);

    // Same-repo competing claim race on a single shared task.
    let shared_task = create_task_native(&repo1, "actor-one", pw_one, "Shared contested task");
    let race_barrier = Arc::new(Barrier::new(2));

    let t1 = std::thread::spawn({
        let repo = repo1.clone();
        let task = shared_task.clone();
        let barrier = Arc::clone(&race_barrier);
        move || {
            barrier.wait();
            claim_task_native(&repo, "actor-one", pw_one, &task)
        }
    });
    let t2 = std::thread::spawn({
        let repo = repo1.clone();
        let task = shared_task.clone();
        let barrier = Arc::clone(&race_barrier);
        move || {
            barrier.wait();
            claim_task_native(&repo, "actor-two", pw_two, &task)
        }
    });

    let r1 = t1.join().expect("join t1");
    let r2 = t2.join().expect("join t2");
    assert_ne!(
        r1.success, r2.success,
        "exactly one competing actor must win exclusive claim: r1={r1:?}, r2={r2:?}"
    );
    let (winner_id, winner_pw, loser_id, loser_pw, loser_resp) = if r1.success {
        ("actor-one", pw_one, "actor-two", pw_two, r2)
    } else {
        ("actor-two", pw_two, "actor-one", pw_one, r1)
    };
    assert_eq!(
        loser_resp.error.as_ref().map(|e| e.code.as_str()),
        Some("TASK_CLAIM_CONFLICT"),
        "competing loser must receive typed TASK_CLAIM_CONFLICT: {loser_resp:?}"
    );

    // Provision worktree for repo1 winner and repo2 actor-three.
    let branch1 = format!("agent/{winner_id}/{shared_task}-r1");
    let wt1 = ensure_worktree_native(&repo1, winner_id, winner_pw, &branch1);

    let task2 = create_task_native(&repo2, "actor-three", pw_three, "Repo2 independent task");
    let claim2 = claim_task_native(&repo2, "actor-three", pw_three, &task2);
    assert!(claim2.success, "repo2 claim should succeed: {claim2:?}");
    let branch2 = format!("agent/actor-three/{task2}-r2");
    let wt2 = ensure_worktree_native(&repo2, "actor-three", pw_three, &branch2);

    // Concurrent multi-actor, multi-repo `workspace.status` barrage.
    let status_barrier = Arc::new(Barrier::new(5));
    let h_winner = std::thread::spawn({
        let wt = wt1.clone();
        let b = Arc::clone(&status_barrier);
        let br = branch1.clone();
        move || {
            b.wait();
            let resp = lib_rpc(
                &wt,
                winner_id,
                Some(winner_pw),
                "workspace.status",
                json!({}),
            )
            .expect("winner status");
            let res = resp.result.expect("winner result");
            assert_eq!(res["can_work"], json!(true));
            assert_eq!(res["git_branch"], json!(br));
        }
    });
    let h_loser = std::thread::spawn({
        let wt = wt1.clone();
        let b = Arc::clone(&status_barrier);
        move || {
            b.wait();
            let resp = lib_rpc(&wt, loser_id, Some(loser_pw), "workspace.status", json!({}))
                .expect("loser status");
            let res = resp.result.expect("loser result");
            assert_eq!(res["can_work"], json!(false));
            assert!(!resp.blocked_by.is_empty());
        }
    });
    let h_discovery = std::thread::spawn({
        let wt = wt1.clone();
        let b = Arc::clone(&status_barrier);
        move || {
            b.wait();
            let resp =
                lib_rpc(&wt, winner_id, None, "workspace.status", json!({})).expect("disc status");
            let res = resp.result.expect("disc result");
            assert_eq!(res["can_work"], json!(false));
        }
    });
    let h_repo2 = std::thread::spawn({
        let wt = wt2.clone();
        let b = Arc::clone(&status_barrier);
        let br = branch2.clone();
        move || {
            b.wait();
            let resp = lib_rpc(
                &wt,
                "actor-three",
                Some(pw_three),
                "workspace.status",
                json!({}),
            )
            .expect("repo2 status");
            let res = resp.result.expect("repo2 result");
            assert_eq!(res["can_work"], json!(true));
            assert_eq!(res["git_branch"], json!(br));
        }
    });
    let h_cross_repo = std::thread::spawn({
        let wt = wt2.clone();
        let b = Arc::clone(&status_barrier);
        move || {
            b.wait();
            // actor-one has NO session in repo2; credential must be refused.
            let err = lib_rpc(
                &wt,
                winner_id,
                Some(winner_pw),
                "workspace.status",
                json!({}),
            )
            .unwrap_err();
            assert!(
                err.to_string().contains("INVALID_SESSION"),
                "cross-repo credential must be refused, got: {err}"
            );
        }
    });

    h_winner.join().expect("join winner");
    h_loser.join().expect("join loser");
    h_discovery.join().expect("join discovery");
    h_repo2.join().expect("join repo2");
    h_cross_repo.join().expect("join cross_repo");

    let cwd_after = std::env::current_dir().expect("cwd after");
    assert_eq!(
        cwd_before, cwd_after,
        "concurrent native calls must never mutate process-wide cwd"
    );
}

#[test]
fn stale_custody_denial_and_cli_rpc_native_parity() {
    let (_tmp, repo) = init_scratch_repo("ParityAndStaleCustodyRepo");
    let pw_owner = "owner-parity-secret-0123456789abcdef";
    let pw_other = "other-parity-secret-fedcba9876543210";

    acquire_native_session(&repo, "actor-owner", pw_owner);
    acquire_native_session(&repo, "actor-other", pw_other);

    let task_id = create_task_native(&repo, "actor-owner", pw_owner, "Parity workspace task");
    let claim = claim_task_native(&repo, "actor-owner", pw_owner, &task_id);
    assert!(claim.success);
    let branch = format!("agent/actor-owner/{task_id}-parity");
    let wt = ensure_worktree_native(&repo, "actor-owner", pw_owner, &branch);

    // 3-way parity check for owner: native library vs CLI RPC vs CLI `workspace status`.
    let native_owner = lib_rpc(
        &wt,
        "actor-owner",
        Some(pw_owner),
        "workspace.status",
        json!({}),
    )
    .expect("native owner status");
    let native_owner_res = native_owner.result.expect("native owner result");

    let cli_rpc_owner_out = clean_decapod_cmd(
        &wt,
        &["rpc", "--op", "workspace.status", "--params", "{}"],
        &[
            ("DECAPOD_AGENT_ID", "actor-owner"),
            ("DECAPOD_SESSION_PASSWORD", pw_owner),
        ],
    )
    .output()
    .expect("cli rpc owner status");
    assert!(
        cli_rpc_owner_out.status.success(),
        "cli rpc workspace.status failed: {}",
        String::from_utf8_lossy(&cli_rpc_owner_out.stderr)
    );
    let cli_rpc_owner: Value =
        serde_json::from_slice(&cli_rpc_owner_out.stdout).expect("parse cli rpc owner json");

    let cli_ws_owner_out = clean_decapod_cmd(
        &wt,
        &["workspace", "status"],
        &[
            ("DECAPOD_AGENT_ID", "actor-owner"),
            ("DECAPOD_SESSION_PASSWORD", pw_owner),
        ],
    )
    .output()
    .expect("cli workspace status owner");
    assert!(
        cli_ws_owner_out.status.success(),
        "cli workspace status failed: {}",
        String::from_utf8_lossy(&cli_ws_owner_out.stderr)
    );
    let cli_ws_owner: Value =
        serde_json::from_slice(&cli_ws_owner_out.stdout).expect("parse cli ws owner json");

    assert_eq!(native_owner_res["can_work"], json!(true));
    assert_eq!(cli_rpc_owner["result"]["can_work"], json!(true));
    assert_eq!(cli_ws_owner["workspace"]["can_work"], json!(true));
    assert_eq!(native_owner_res["git_branch"], json!(branch));
    assert_eq!(cli_rpc_owner["result"]["git_branch"], json!(branch));
    assert_eq!(
        cli_ws_owner["workspace"]["git"]["current_branch"],
        json!(branch)
    );

    // 3-way parity check for non-owner: all three surfaces deny `can_work`.
    let native_other = lib_rpc(
        &wt,
        "actor-other",
        Some(pw_other),
        "workspace.status",
        json!({}),
    )
    .expect("native other status");
    let cli_rpc_other_out = clean_decapod_cmd(
        &wt,
        &["rpc", "--op", "workspace.status", "--params", "{}"],
        &[
            ("DECAPOD_AGENT_ID", "actor-other"),
            ("DECAPOD_SESSION_PASSWORD", pw_other),
        ],
    )
    .output()
    .expect("cli rpc other status");
    let cli_rpc_other: Value =
        serde_json::from_slice(&cli_rpc_other_out.stdout).expect("parse cli rpc other json");
    let cli_ws_other_out = clean_decapod_cmd(
        &wt,
        &["workspace", "status"],
        &[
            ("DECAPOD_AGENT_ID", "actor-other"),
            ("DECAPOD_SESSION_PASSWORD", pw_other),
        ],
    )
    .output()
    .expect("cli workspace status other");
    let cli_ws_other: Value =
        serde_json::from_slice(&cli_ws_other_out.stdout).expect("parse cli ws other json");

    assert_eq!(
        native_other.result.expect("native other")["can_work"],
        json!(false)
    );
    assert_eq!(cli_rpc_other["result"]["can_work"], json!(false));
    assert_eq!(cli_ws_other["workspace"]["can_work"], json!(false));

    // Release / yield task custody -> stale custody must immediately revoke `can_work`.
    let yield_out = clean_decapod_cmd(
        &wt,
        &["todo", "yield", "--id", &task_id, "--reason", "handing off"],
        &[
            ("DECAPOD_AGENT_ID", "actor-owner"),
            ("DECAPOD_SESSION_PASSWORD", pw_owner),
        ],
    )
    .output()
    .expect("todo yield");
    assert!(
        yield_out.status.success(),
        "todo yield failed: {}",
        String::from_utf8_lossy(&yield_out.stderr)
    );

    let stale_status = lib_rpc(
        &wt,
        "actor-owner",
        Some(pw_owner),
        "workspace.status",
        json!({}),
    )
    .expect("stale status");
    assert_eq!(
        stale_status.result.expect("stale res")["can_work"],
        json!(false),
        "stale custody after lease yield must revoke authoring scope"
    );
    assert!(!stale_status.blocked_by.is_empty());

    // Stale custody must also deny native `validate.run` before any worker dispatch.
    let stale_validate = lib_rpc(
        &wt,
        "actor-owner",
        Some(pw_owner),
        "validate.run",
        json!({}),
    )
    .expect("stale validate.run returns error response");
    assert!(!stale_validate.success);
    assert_eq!(
        stale_validate.error.as_ref().map(|e| e.code.as_str()),
        Some("workspace_protection"),
        "stale custody validate.run must fail with workspace_protection: {stale_validate:?}"
    );
}

#[test]
fn worker_dispatch_isolation_cancellation_and_unsupported_profile_boundary() {
    let (_tmp, repo) = init_scratch_repo("WorkerBoundaryRepo");
    let pw_owner = "worker-owner-secret-0123456789abcdef";
    let pw_other = "worker-other-secret-fedcba9876543210";

    acquire_native_session(&repo, "actor-owner", pw_owner);
    acquire_native_session(&repo, "actor-other", pw_other);

    let task_id = create_task_native(&repo, "actor-owner", pw_owner, "Worker boundary task");
    let claim = claim_task_native(&repo, "actor-owner", pw_owner, &task_id);
    assert!(claim.success);
    let branch = format!("agent/actor-owner/{task_id}-worker");
    let wt = ensure_worktree_native(&repo, "actor-owner", pw_owner, &branch);

    // 1. Pre-cancelled native `validate.run` returns typed CANCELLED without side effects.
    let cancelled = AtomicBool::new(true);
    let cancel_err = execute_library_rpc(
        LibraryRpcRequest {
            cwd: wt.clone(),
            agent_id: "actor-owner".to_string(),
            session_password: Some(pw_owner.to_string()),
            op: "validate.run".to_string(),
            params: json!({}),
            request_id: Some("req-cancel-validate".to_string()),
        },
        Some(&cancelled),
    )
    .unwrap_err();
    assert!(
        cancel_err.to_string().contains("CANCELLED"),
        "expected CANCELLED, got: {cancel_err}"
    );

    // 2. Non-owner authenticated caller on owner's worktree is denied with `workspace_protection`.
    let other_validate = lib_rpc(
        &wt,
        "actor-other",
        Some(pw_other),
        "validate.run",
        json!({}),
    )
    .expect("non-owner validate.run envelope");
    assert!(!other_validate.success);
    assert_eq!(
        other_validate.error.as_ref().map(|e| e.code.as_str()),
        Some("workspace_protection"),
        "non-owner validate.run must be denied before worker dispatch: {other_validate:?}"
    );

    // 3. Authenticated owner in embedded native host executes in-process with explicit
    // `actor-owner` (never spawning `current_exe() __project-check-worker` and never
    // falling back to the conflicting ambient `DECAPOD_AGENT_ID`).
    let owner_validate = lib_rpc(
        &wt,
        "actor-owner",
        Some(pw_owner),
        "validate.run",
        json!({}),
    )
    .expect("owner native validate.run envelope");
    if let Some(owner_err) = &owner_validate.error {
        assert_ne!(
            owner_err.code, "workspace_protection",
            "authenticated owner validate.run must not inherit conflicting ambient DECAPOD_AGENT_ID: {owner_err:?}"
        );
        assert!(
            !owner_err.message.contains("VALIDATE_WORKER_FAILED")
                && !owner_err.message.contains("__project-check-worker"),
            "embedded host validate.run must execute in-process without spawning current_exe(): {owner_err:?}"
        );
    }

    // 4. Direct `__project-check-worker` supervision boundary checks on the CLI binary.
    let store_root = repo.join(".decapod/data");
    let no_supervisor = clean_decapod_cmd(
        &wt,
        &[
            "__project-check-worker",
            "--store",
            "repo",
            "--format",
            "json",
        ],
        &[
            ("DECAPOD_VALIDATE_STORE_ROOT", store_root.to_str().unwrap()),
            ("DECAPOD_VALIDATE_MAIN_ROOT", repo.to_str().unwrap()),
            ("DECAPOD_VALIDATE_WORKING_ROOT", wt.to_str().unwrap()),
            ("DECAPOD_VALIDATE_ACTOR", "actor-owner"),
        ],
    )
    .output()
    .expect("worker without supervisor flag");
    assert!(!no_supervisor.status.success());
    assert!(
        String::from_utf8_lossy(&no_supervisor.stderr).contains("requires its bounded supervisor"),
        "expected supervisor refusal, stderr={}",
        String::from_utf8_lossy(&no_supervisor.stderr)
    );

    let missing_actor = clean_decapod_cmd(
        &wt,
        &[
            "__project-check-worker",
            "--store",
            "repo",
            "--format",
            "json",
        ],
        &[
            ("DECAPOD_VALIDATE_WORKER", "1"),
            ("DECAPOD_VALIDATE_STORE_ROOT", store_root.to_str().unwrap()),
            ("DECAPOD_VALIDATE_MAIN_ROOT", repo.to_str().unwrap()),
            ("DECAPOD_VALIDATE_WORKING_ROOT", wt.to_str().unwrap()),
        ],
    )
    .output()
    .expect("worker without DECAPOD_VALIDATE_ACTOR");
    assert!(!missing_actor.status.success());
    assert!(
        String::from_utf8_lossy(&missing_actor.stderr).contains("missing DECAPOD_VALIDATE_ACTOR"),
        "worker without DECAPOD_VALIDATE_ACTOR must fail closed, stderr={}",
        String::from_utf8_lossy(&missing_actor.stderr)
    );

    let mismatched_actor = clean_decapod_cmd(
        &wt,
        &[
            "__project-check-worker",
            "--store",
            "repo",
            "--format",
            "json",
        ],
        &[
            ("DECAPOD_VALIDATE_WORKER", "1"),
            ("DECAPOD_VALIDATE_STORE_ROOT", store_root.to_str().unwrap()),
            ("DECAPOD_VALIDATE_MAIN_ROOT", repo.to_str().unwrap()),
            ("DECAPOD_VALIDATE_WORKING_ROOT", wt.to_str().unwrap()),
            ("DECAPOD_VALIDATE_ACTOR", "actor-owner"),
            ("DECAPOD_AGENT_ID", CONFLICTING_AMBIENT_ACTOR),
        ],
    )
    .output()
    .expect("worker with conflicting DECAPOD_AGENT_ID");
    assert!(!mismatched_actor.status.success());
    assert!(
        String::from_utf8_lossy(&mismatched_actor.stderr)
            .contains("VALIDATE_WORKER_ACTOR_MISMATCH"),
        "worker with mismatched actor env must fail closed, stderr={}",
        String::from_utf8_lossy(&mismatched_actor.stderr)
    );

    // 5. CLI supervised worker (`decapod govern project-check --format json`) runs end-to-end
    // for the bound owner even when extraneous ambient provider/task env vars are present.
    let cli_check = clean_decapod_cmd(
        &wt,
        &["govern", "project-check", "--format", "json"],
        &[
            ("DECAPOD_AGENT_ID", "actor-owner"),
            ("DECAPOD_SESSION_PASSWORD", pw_owner),
            ("DECAPOD_AGENT_PROVIDER", "ambient-rogue-provider"),
            ("DECAPOD_TASK_ID", "ambient_rogue_task"),
        ],
    )
    .output()
    .expect("cli govern project-check");
    let stdout = String::from_utf8_lossy(&cli_check.stdout);
    let parsed: Value = serde_json::from_str(&stdout).unwrap_or_else(|err| {
        panic!(
            "govern project-check should emit JSON report: err={err}\nstdout={stdout}\nstderr={}",
            String::from_utf8_lossy(&cli_check.stderr)
        )
    });
    assert_eq!(parsed["scope"], json!("project_prerequisites"));
    assert_eq!(parsed["publication_ready"], json!(false));
}
