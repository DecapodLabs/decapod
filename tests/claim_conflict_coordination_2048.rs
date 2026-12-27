//! Negative-first integration tests for task-claim conflict coordination (#2048).
//!
//! Verifies that denied task claims preserve first-come-first-served ownership,
//! grant zero mutation authority, surface minimum authorized conflict context
//! and bounded complementary-work remediation across CLI (JSON + text stderr),
//! RPC structured errors, and Cloud conflict parity, and cleanly distinguish
//! advisory overlaps from blocking exclusive/shared-resource conflicts.

use anyhow::Result;
use async_trait::async_trait;
use decapod::core::storage::{Task as StorageTask, TodoStore};
use decapod::core::todo::{self, ClaimMode, TodoCommand, run_cloud_todo_command_with_store};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Arc, Barrier, Mutex};
use tempfile::TempDir;

fn resolve_decapod_bin() -> PathBuf {
    if let Ok(runfiles_dir) = std::env::var("RUNFILES_DIR") {
        let path = Path::new(&runfiles_dir).join("_main").join("decapod");
        if path.is_file() {
            return path;
        }
    }
    if let Some(parent) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        let path = parent.join("decapod");
        if path.is_file() {
            return path;
        }
    }
    let cargo_bin = env!("CARGO_BIN_EXE_decapod");
    Path::new(cargo_bin)
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(cargo_bin))
}

struct CmdOut {
    output: Output,
    stdout: String,
    stderr: String,
}

impl CmdOut {
    fn success(&self) -> bool {
        self.output.status.success()
    }

    fn json(&self) -> Value {
        serde_json::from_str(self.stdout.trim()).unwrap_or_else(|err| {
            panic!(
                "expected JSON on stdout ({err}):\nstdout:\n{}\nstderr:\n{}",
                self.stdout, self.stderr
            )
        })
    }
}

struct CoordinationFixture {
    _tmp: TempDir,
    repo: PathBuf,
    home: PathBuf,
    xdg: [PathBuf; 4],
}

impl CoordinationFixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
        let home = tmp.path().join("home");
        let cfg = tmp.path().join("xdg_config");
        let data = tmp.path().join("xdg_data");
        let state = tmp.path().join("xdg_state");
        let cache = tmp.path().join("xdg_cache");
        for dir in [&home, &cfg, &data, &state, &cache] {
            fs::create_dir_all(dir).unwrap();
        }
        let repo = tmp.path().join("repo");
        fs::create_dir_all(repo.join("src/auth")).unwrap();
        fs::create_dir_all(repo.join("tests")).unwrap();
        fs::write(repo.join(".gitignore"), "/.decapod/data/\n").unwrap();
        fs::write(repo.join("README.md"), "# coordination fixture\n").unwrap();
        fs::write(repo.join("src/auth/login.rs"), "pub fn login() {}\n").unwrap();
        fs::write(repo.join("tests/auth_contract.rs"), "// contract tests\n").unwrap();

        for args in [
            &["init", "--quiet", "--initial-branch=master"][..],
            &["add", "."][..],
            &["commit", "--quiet", "-m", "init fixture"][..],
        ] {
            let mut cmd = Command::new("git");
            scrub_env(&mut cmd, None, None);
            let out = cmd
                .current_dir(&repo)
                .args([
                    "-c",
                    "user.name=Coord Test",
                    "-c",
                    "user.email=coord@example.invalid",
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=/dev/null",
                ])
                .args(args)
                .output()
                .expect("git init");
            assert!(
                out.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }

        let fx = Self {
            _tmp: tmp,
            repo,
            home,
            xdg: [cfg, data, state, cache],
        };
        let init = fx.run_cli(
            "bootstrap",
            None,
            &fx.repo,
            &["init", "--force", "--no-container-workspaces", "--no-ci"],
        );
        assert!(
            init.success(),
            "init failed:\n{}\n{}",
            init.stdout,
            init.stderr
        );

        let mut git_add = Command::new("git");
        scrub_env(&mut git_add, None, None);
        let add_out = git_add
            .current_dir(&fx.repo)
            .args(["add", "-A"])
            .output()
            .unwrap();
        assert!(add_out.status.success());

        let mut git_commit = Command::new("git");
        scrub_env(&mut git_commit, None, None);
        let commit_out = git_commit
            .current_dir(&fx.repo)
            .args([
                "-c",
                "user.name=Coord Test",
                "-c",
                "user.email=coord@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
                "commit",
                "--quiet",
                "-m",
                "chore: init decapod",
            ])
            .output()
            .unwrap();
        assert!(commit_out.status.success());

        fx
    }

    fn xdg_refs(&self) -> [&Path; 4] {
        [
            self.xdg[0].as_path(),
            self.xdg[1].as_path(),
            self.xdg[2].as_path(),
            self.xdg[3].as_path(),
        ]
    }

    fn run_cli(&self, agent: &str, pw: Option<&str>, dir: &Path, args: &[&str]) -> CmdOut {
        let mut cmd = Command::new(resolve_decapod_bin());
        scrub_env(&mut cmd, Some(&self.home), Some(self.xdg_refs()));
        cmd.current_dir(dir)
            .args(args)
            .env("DECAPOD_AGENT_ID", agent)
            .env("DECAPOD_CLAIM_AUTORUN", "0");
        if let Some(password) = pw {
            cmd.env("DECAPOD_SESSION_PASSWORD", password);
        }
        let output = cmd.output().expect("spawn decapod");
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        CmdOut {
            output,
            stdout,
            stderr,
        }
    }

    fn acquire_session(&self, agent: &str) -> String {
        let pw_file = self.home.join(format!("pw-{agent}.secret"));
        let out = self.run_cli(
            agent,
            None,
            &self.repo,
            &[
                "session",
                "acquire",
                "--password-file",
                pw_file.to_str().unwrap(),
                "--format",
                "json",
            ],
        );
        assert!(
            out.success(),
            "session acquire failed for {agent}:\n{}\n{}",
            out.stdout,
            out.stderr
        );
        fs::read_to_string(&pw_file)
            .expect("read session password file")
            .trim()
            .to_string()
    }
}

fn scrub_env(cmd: &mut Command, home: Option<&Path>, xdg: Option<[&Path; 4]>) {
    let keys: Vec<String> = std::env::vars()
        .map(|(k, _)| k)
        .filter(|k| {
            k.starts_with("DECAPOD_")
                || k.starts_with("GIT_")
                || k.starts_with("GITHUB_")
                || k.starts_with("BUILDKITE")
                || k.starts_with("XDG_")
        })
        .collect();
    for key in keys {
        cmd.env_remove(key);
    }
    cmd.env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0");
    if let Some(h) = home {
        cmd.env("HOME", h);
    }
    if let Some([cfg, data, state, cache]) = xdg {
        cmd.env("XDG_CONFIG_HOME", cfg)
            .env("XDG_DATA_HOME", data)
            .env("XDG_STATE_HOME", state)
            .env("XDG_CACHE_HOME", cache);
    }
}

#[test]
fn conflict_returns_minimum_authorized_context_and_remediation_across_cli_and_rpc() {
    let fx = CoordinationFixture::new();
    let pw_a = fx.acquire_session("agent-alpha");
    let pw_b = fx.acquire_session("agent-beta");

    let parent_add = fx.run_cli(
        "agent-alpha",
        Some(&pw_a),
        &fx.repo,
        &[
            "todo",
            "add",
            "Auth subsystem parent intent",
            "--format",
            "json",
        ],
    );
    assert!(parent_add.success(), "{}", parent_add.stderr);
    let parent_id = parent_add.json()["id"].as_str().unwrap().to_string();

    let add_a = fx.run_cli(
        "agent-alpha",
        Some(&pw_a),
        &fx.repo,
        &[
            "todo",
            "add",
            "Implement login flow",
            "--parent",
            &parent_id,
            "--ref",
            "issue:#2048",
            "--scope",
            "paths:[\"src/auth/login.rs\"]",
            "--format",
            "json",
        ],
    );
    assert!(add_a.success(), "{}", add_a.stderr);
    let task_a = add_a.json()["id"].as_str().unwrap().to_string();

    let claim_a = fx.run_cli(
        "agent-alpha",
        Some(&pw_a),
        &fx.repo,
        &["todo", "claim", "--id", &task_a, "--format", "json"],
    );
    assert!(claim_a.success(), "{}", claim_a.stderr);
    assert_eq!(claim_a.json()["status"], "ok");

    // 1. CLI JSON conflict for Agent B.
    let conflict_json_out = fx.run_cli(
        "agent-beta",
        Some(&pw_b),
        &fx.repo,
        &["todo", "claim", "--id", &task_a, "--format", "json"],
    );
    let conflict_json = conflict_json_out.json();
    assert_eq!(conflict_json["status"], "conflict");
    let res = &conflict_json["result"];
    assert_eq!(res["conflict_class"], "exclusive_task");
    assert_eq!(res["blocking"], true);
    assert_eq!(res["authority_granted"], false);
    assert_eq!(res["task_id"], task_a);
    assert_eq!(res["task_status"], "open");
    assert_eq!(res["assigned_to"], "agent-alpha");
    assert_eq!(res["scope"], "paths:[\"src/auth/login.rs\"]");
    assert_eq!(
        res["declared_paths"],
        serde_json::json!(["src/auth/login.rs"])
    );
    assert_eq!(res["parent_task_id"], parent_id);
    assert!(
        res["accepted_obligations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v.as_str() == Some("issue:#2048")),
        "accepted_obligations missing task ref: {res}"
    );
    assert_eq!(res["remediation"]["action"], "find_complementary_work");
    assert_eq!(res["remediation"]["fallback_action"], "yield_or_wait");
    assert_eq!(
        res["remediation"]["retry_policy"]["advisory_is_not_reservation"],
        true
    );
    assert_eq!(
        res["remediation"]["retry_policy"]["stop_on_no_progress"],
        true
    );
    assert_eq!(res["remediation"]["retry_policy"]["max_attempts"], 3);
    let guidance = res["remediation"]["message"].as_str().unwrap();
    for needle in [
        "decapod todo get",
        "decapod todo list",
        "decapod todo add",
        "decapod todo claim",
    ] {
        assert!(guidance.contains(needle), "missing {needle} in {guidance}");
    }

    // 2. CLI Text mode preserves JSON stdout compatibility AND prints human-readable guidance on stderr.
    let conflict_text_out = fx.run_cli(
        "agent-beta",
        Some(&pw_b),
        &fx.repo,
        &["todo", "claim", "--id", &task_a],
    );
    assert_eq!(conflict_text_out.json()["status"], "conflict");
    assert!(
        conflict_text_out
            .stderr
            .contains("Claim conflict [exclusive_task]"),
        "expected human-readable conflict banner on stderr, got:\n{}",
        conflict_text_out.stderr
    );
    assert!(
        conflict_text_out.stderr.contains("authority_granted=false"),
        "expected authority_granted=false on stderr:\n{}",
        conflict_text_out.stderr
    );
    assert!(
        conflict_text_out.stderr.contains("Remediation:"),
        "expected remediation guidance on stderr:\n{}",
        conflict_text_out.stderr
    );

    // 3. RPC `todo.claim` returns structured error with lifted conflict_class + remediation.
    let rpc_params = serde_json::json!({ "id": task_a }).to_string();
    let rpc_out = fx.run_cli(
        "agent-beta",
        Some(&pw_b),
        &fx.repo,
        &["rpc", "--op", "todo.claim", "--params", &rpc_params],
    );
    let rpc_json = rpc_out.json();
    assert_eq!(
        rpc_json["success"], false,
        "RPC must refuse conflicting claim"
    );
    assert_eq!(rpc_json["error"]["code"], "TASK_CLAIM_CONFLICT");
    let details = &rpc_json["error"]["details"];
    assert_eq!(details["conflict_class"], "exclusive_task");
    assert_eq!(details["authority_granted"], false);
    assert_eq!(details["blocking"], true);
    assert_eq!(details["remediation"]["action"], "find_complementary_work");
    assert_eq!(details["claim"]["assigned_to"], "agent-alpha");

    // Incumbent A's ownership is completely unchanged.
    let status_after = fx.run_cli(
        "agent-alpha",
        Some(&pw_a),
        &fx.repo,
        &["todo", "claim-status", "--id", &task_a, "--format", "json"],
    );
    assert_eq!(
        status_after.json()["claim_status"]["assigned_to"],
        "agent-alpha"
    );
}

#[test]
fn rejected_claimant_reuses_or_carves_complementary_slice_and_runs_concurrent_workspaces() {
    let fx = CoordinationFixture::new();
    let pw_a = fx.acquire_session("agent-alpha");
    let pw_b = fx.acquire_session("agent-beta");

    let task_a = fx
        .run_cli(
            "agent-alpha",
            Some(&pw_a),
            &fx.repo,
            &[
                "todo",
                "add",
                "Implement auth login module",
                "--scope",
                "paths:[\"src/auth/login.rs\"]",
                "--format",
                "json",
            ],
        )
        .json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        fx.run_cli(
            "agent-alpha",
            Some(&pw_a),
            &fx.repo,
            &["todo", "claim", "--id", &task_a, "--format", "json"],
        )
        .json()["status"],
        "ok"
    );

    // Agent A ensures its own isolated workspace.
    let branch_a = format!("agent/agent-alpha/{task_a}-login-impl");
    let ws_a = fx.run_cli(
        "agent-alpha",
        Some(&pw_a),
        &fx.repo,
        &["workspace", "ensure", "--branch", &branch_a],
    );
    assert!(
        ws_a.success(),
        "ws_a failed:\n{}\n{}",
        ws_a.stdout,
        ws_a.stderr
    );

    // Agent B hits conflict on task_a -> no existing unclaimed tasks yet.
    let conflict_b = fx
        .run_cli(
            "agent-beta",
            Some(&pw_b),
            &fx.repo,
            &["todo", "claim", "--id", &task_a, "--format", "json"],
        )
        .json();
    assert_eq!(conflict_b["status"], "conflict");
    assert_eq!(
        conflict_b["result"]["remediation"]["recommended_next_action"],
        "carve_complementary_slice_or_yield"
    );
    assert_eq!(
        conflict_b["result"]["remediation"]["claimable_unclaimed_count"],
        0
    );

    // Negative control: Agent B has ZERO custody on task_a and cannot bind a workspace without claiming its own task.
    let unauthorized_ws_b = fx.run_cli(
        "agent-beta",
        Some(&pw_b),
        &fx.repo,
        &[
            "workspace",
            "ensure",
            "--branch",
            &format!("agent/agent-beta/{task_a}-steal"),
        ],
    );
    assert!(
        !unauthorized_ws_b.success(),
        "denied claimant must never gain workspace custody for incumbent's task"
    );

    // Agent B follows remediation: carves out a disjoint complementary contract test slice linked to task_a.
    let task_b = fx
        .run_cli(
            "agent-beta",
            Some(&pw_b),
            &fx.repo,
            &[
                "todo",
                "add",
                "Author auth contract verification tests",
                "--parent",
                &task_a,
                "--scope",
                "paths:[\"tests/auth_contract.rs\"]",
                "--format",
                "json",
            ],
        )
        .json()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let claim_b = fx
        .run_cli(
            "agent-beta",
            Some(&pw_b),
            &fx.repo,
            &["todo", "claim", "--id", &task_b, "--format", "json"],
        )
        .json();
    assert_eq!(claim_b["status"], "ok");
    assert_eq!(claim_b["result"]["authority_granted"], true);
    assert_eq!(claim_b["result"]["blocking"], false);
    // Clean disjoint slice still requires validation before publication.
    assert_eq!(
        claim_b["result"]["integration_readiness"],
        "validation_required"
    );

    // Agent B now creates its own governed workspace and works concurrently with Agent A.
    let branch_b = format!("agent/agent-beta/{task_b}-auth-contract-tests");
    let ws_b = fx.run_cli(
        "agent-beta",
        Some(&pw_b),
        &fx.repo,
        &["workspace", "ensure", "--branch", &branch_b],
    );
    assert!(
        ws_b.success(),
        "ws_b failed:\n{}\n{}",
        ws_b.stdout,
        ws_b.stderr
    );
    assert_ne!(
        ws_a.json()["worktree_path"].as_str(),
        ws_b.json()["worktree_path"].as_str()
    );
}

#[test]
fn existing_unclaimed_candidate_reused_blocked_sibling_yields_and_race_admits_one_owner() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    todo::initialize_todo_db(root).unwrap();

    let add_scoped = |title: &str, scope: &str, depends_on: &str, parent: Option<&str>| -> String {
        todo::add_task(
            root,
            &TodoCommand::Add {
                title: title.to_string(),
                description: String::new(),
                priority: "medium".to_string(),
                tags: String::new(),
                owner: "coord".to_string(),
                due: None,
                r#ref: String::new(),
                scope: scope.to_string(),
                dir: Some(root.to_string_lossy().to_string()),
                depends_on: depends_on.to_string(),
                blocks: String::new(),
                parent: parent.map(ToOwned::to_owned),
                one_shot: 0,
            },
        )
        .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    };

    let task_a = add_scoped("Primary component", "paths:[\"src/a.rs\"]", "", None);
    let task_blocked = add_scoped(
        "Dependent follow-up blocked on A",
        "paths:[\"src/d.rs\"]",
        &task_a,
        Some(&task_a),
    );
    assert_eq!(
        todo::claim_task(root, &task_a, "agent-a", ClaimMode::Exclusive).unwrap()["status"],
        "ok"
    );

    // 1. All remaining work is owned or blocked on A -> claimable_unclaimed_count == 0 -> carve_complementary_slice_or_yield + fallback yield_or_wait.
    let conflict_all_blocked =
        todo::claim_task(root, &task_a, "agent-b", ClaimMode::Exclusive).unwrap();
    assert_eq!(conflict_all_blocked["status"], "conflict");
    let rem_blocked = &conflict_all_blocked["result"]["remediation"];
    assert_eq!(rem_blocked["unclaimed_open_count"], 1);
    assert_eq!(rem_blocked["claimable_unclaimed_count"], 0);
    assert_eq!(
        rem_blocked["recommended_next_action"],
        "carve_complementary_slice_or_yield"
    );
    assert_eq!(rem_blocked["fallback_action"], "yield_or_wait");
    assert_eq!(
        rem_blocked["complementary_candidates"][0]["id"],
        task_blocked
    );
    assert_eq!(
        rem_blocked["complementary_candidates"][0]["claimable_now"],
        false
    );

    // 2. Add an independently claimable complementary task -> surfaced with claimable_now=true so B reuses it.
    let task_comp = add_scoped(
        "Independent documentation contract",
        "paths:[\"docs/a.md\"]",
        "",
        Some(&task_a),
    );
    let conflict_with_comp =
        todo::claim_task(root, &task_a, "agent-b", ClaimMode::Exclusive).unwrap();
    let rem_comp = &conflict_with_comp["result"]["remediation"];
    assert_eq!(
        rem_comp["recommended_next_action"],
        "claim_existing_complementary_todo"
    );
    assert_eq!(rem_comp["claimable_unclaimed_count"], 1);
    let found_comp = rem_comp["complementary_candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|cand| cand["id"] == task_comp)
        .expect("existing unclaimed complementary task must be surfaced");
    assert_eq!(found_comp["claimable_now"], true);

    // 3. Concurrent rejected claimants racing on the surfaced complementary task -> CAS admits at most 1 owner.
    let barrier = Arc::new(Barrier::new(2));
    let handles: Vec<_> = ["agent-b", "agent-c"]
        .into_iter()
        .map(|actor| {
            let root_buf = root.to_path_buf();
            let tid = task_comp.clone();
            let b = barrier.clone();
            std::thread::spawn(move || {
                b.wait();
                todo::claim_task(&root_buf, &tid, actor, ClaimMode::Exclusive).unwrap()
            })
        })
        .collect();
    let race: Vec<Value> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    assert_eq!(race.iter().filter(|v| v["status"] == "ok").count(), 1);
    let loser = race.iter().find(|v| v["status"] == "conflict").unwrap();
    assert_eq!(loser["result"]["authority_granted"], false);
    assert_eq!(
        loser["result"]["remediation"]["action"],
        "find_complementary_work"
    );

    // 4. Advisory overlap on same paths is explicitly distinguished from blocking exclusive/shared-resource conflicts.
    let task_overlap = add_scoped("Overlapping path audit", "paths:[\"src/a.rs\"]", "", None);
    let overlap_claim =
        todo::claim_task(root, &task_overlap, "agent-d", ClaimMode::Exclusive).unwrap();
    assert_eq!(overlap_claim["status"], "ok");
    assert_eq!(overlap_claim["result"]["overlap_class"], "advisory_overlap");
    assert_eq!(overlap_claim["result"]["blocking"], false);
    assert_eq!(overlap_claim["result"]["authority_granted"], true);
    assert_eq!(
        overlap_claim["result"]["integration_readiness"],
        "combined_candidate_reconciliation_required"
    );
    assert!(
        !overlap_claim["result"]["advisory_overlaps"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

struct ConflictMockCloudStore {
    tasks: Mutex<Vec<StorageTask>>,
}

#[async_trait]
impl TodoStore for ConflictMockCloudStore {
    async fn add_task(
        &self,
        mut task: StorageTask,
        _actor: String,
        _intent: String,
    ) -> Result<StorageTask> {
        task.id = "cloud-created".to_string();
        self.tasks.lock().unwrap().push(task.clone());
        Ok(task)
    }

    async fn claim_task(&self, id: &str, actor: String) -> Result<StorageTask> {
        let mut tasks = self.tasks.lock().unwrap();
        let task = tasks
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(|| anyhow::anyhow!("task not found: {id}"))?;
        if task
            .assignee
            .as_deref()
            .map(str::trim)
            .is_some_and(|a| !a.is_empty() && a != actor)
        {
            return Err(decapod::core::error::DecapodError::from(
                memoria_core::data_handler::DactylError::Adapter {
                    kind: memoria_core::data_handler::AdapterErrorKind::Conflict,
                    code: None,
                    message: "Dactyl claim changed 0 rows; expected exactly one (state conflict)"
                        .to_string(),
                },
            )
            .into());
        }
        task.assignee = Some(actor);
        task.status = "in_progress".to_string();
        Ok(task.clone())
    }

    async fn release_task(&self, _id: &str, _actor: String) -> Result<StorageTask> {
        unimplemented!()
    }

    async fn complete_task(
        &self,
        _id: &str,
        _actor: String,
        _resolution: String,
    ) -> Result<StorageTask> {
        unimplemented!()
    }

    async fn list_tasks(&self) -> Result<Vec<StorageTask>> {
        Ok(self.tasks.lock().unwrap().clone())
    }

    async fn get_task(&self, id: &str) -> Result<Option<StorageTask>> {
        Ok(self
            .tasks
            .lock()
            .unwrap()
            .iter()
            .find(|t| t.id == id)
            .cloned())
    }
}

#[test]
fn cloud_claim_conflict_returns_canonical_remediation_without_local_sqlite() {
    let tmp = tempfile::tempdir().unwrap();
    let now = time::OffsetDateTime::now_utc();
    let owned = StorageTask {
        id: "cloud-owned-1".to_string(),
        repo_id: "DecapodLabs/decapod".to_string(),
        hash: "h1".to_string(),
        title: "Owned cloud slice".to_string(),
        description: None,
        status: "in_progress".to_string(),
        priority: "high".to_string(),
        category: "code".to_string(),
        scope: "paths:[\"src/cloud/api.rs\"]".to_string(),
        assignee: Some("cloud-agent-a".to_string()),
        tags: vec![],
        r#ref: "issue:#2048".to_string(),
        component: String::new(),
        dir_path: String::new(),
        depends_on: vec![],
        blocks: vec!["cloud-downstream".to_string()],
        intent_anchor: String::new(),
        created_at: now,
        updated_at: now,
        version: 1,
    };
    let open_comp = StorageTask {
        id: "cloud-open-2".to_string(),
        repo_id: "DecapodLabs/decapod".to_string(),
        hash: "h2".to_string(),
        title: "Complementary cloud tests".to_string(),
        description: None,
        status: "open".to_string(),
        priority: "medium".to_string(),
        category: "test".to_string(),
        scope: "paths:[\"tests/cloud_api.rs\"]".to_string(),
        assignee: None,
        tags: vec![],
        r#ref: String::new(),
        component: String::new(),
        dir_path: String::new(),
        depends_on: vec![],
        blocks: vec![],
        intent_anchor: String::new(),
        created_at: now,
        updated_at: now,
        version: 1,
    };
    let store = ConflictMockCloudStore {
        tasks: Mutex::new(vec![owned, open_comp]),
    };

    let out = run_cloud_todo_command_with_store(
        tmp.path(),
        &TodoCommand::Claim {
            id: "cloud-owned-1".to_string(),
            agent: Some("cloud-agent-b".to_string()),
            mode: ClaimMode::Exclusive,
            lease_seconds: None,
            intent_anchor: None,
        },
        &store,
    )
    .expect("cloud claim conflict must return structured conflict payload");

    assert_eq!(out["status"], "conflict");
    assert_eq!(out["backend"], "dactyl");
    let res = &out["result"];
    assert_eq!(res["conflict_class"], "exclusive_task");
    assert_eq!(res["blocking"], true);
    assert_eq!(res["authority_granted"], false);
    assert_eq!(res["assigned_to"], "cloud-agent-a");
    assert_eq!(
        res["declared_paths"],
        serde_json::json!(["src/cloud/api.rs"])
    );
    assert_eq!(res["blocks"], serde_json::json!(["cloud-downstream"]));
    assert_eq!(res["remediation"]["action"], "find_complementary_work");
    assert_eq!(
        res["remediation"]["recommended_next_action"],
        "claim_existing_complementary_todo"
    );
    assert_eq!(
        res["remediation"]["complementary_candidates"][0]["id"],
        "cloud-open-2"
    );
    assert_eq!(
        res["remediation"]["complementary_candidates"][0]["claimable_now"],
        true
    );
    // Zero local SQLite fallback!
    assert!(!tmp.path().join(".decapod/data/decapod.db").exists());
}
