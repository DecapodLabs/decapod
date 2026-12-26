use decapod::core::bounded_process::Cancellation;
use decapod::core::proof::ProofDef;
use decapod::core::readiness_profile::ProfileDeclaration;
use decapod::core::repository_profile::{
    self, RepositoryContract, RepositoryExecution, SourceCoverage,
};
use decapod::core::todo::{
    ClaimMode, OWNERSHIP_KIND_EXTERNALLY_PROVISIONED, admit_external_authoring, check_authoring,
    claim_task, lookup_authoring_binding,
};
use decapod::core::validation_runtime;
use decapod::core::workspace;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

fn bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_decapod"))
}

fn run_git(dir: &Path, args: &[&str]) -> Output {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {} failed in {}: stdout={} stderr={}",
        args.join(" "),
        dir.display(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

fn run_decapod(
    dir: &Path,
    agent_id: &str,
    session_password: Option<&str>,
    args: &[&str],
    extra_envs: &[(&str, &str)],
) -> Output {
    let mut cmd = Command::new(bin());
    cmd.current_dir(dir)
        .env_remove("DECAPOD_VALIDATE_SKIP_GIT_GATES")
        .env_remove("DECAPOD_VALIDATE_SKIP_TOOLING_GATES")
        .env_remove("DECAPOD_VALIDATE_SKIP_FINGERPRINT_GATES")
        .env_remove("GITHUB_ACTIONS")
        .env_remove("BUILDKITE")
        .env_remove("PWD")
        .env("DECAPOD_AGENT_ID", agent_id)
        .env("DECAPOD_CLAIM_AUTORUN", "0")
        .args(args);
    if let Some(pw) = session_password {
        cmd.env("DECAPOD_SESSION_PASSWORD", pw);
    } else {
        cmd.env_remove("DECAPOD_SESSION_PASSWORD");
    }
    for (k, v) in extra_envs {
        cmd.env(k, v);
    }
    cmd.output().expect("run decapod")
}

fn acquire_session(dir: &Path, agent_id: &str) -> String {
    let out = run_decapod(dir, agent_id, None, &["session", "acquire"], &[]);
    assert!(
        out.status.success(),
        "session acquire failed for {agent_id}: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    stdout
        .lines()
        .find_map(|line| line.strip_prefix("Password:").map(|p| p.trim().to_string()))
        .unwrap_or_else(|| panic!("missing Password in session acquire output: {stdout}"))
}

fn setup_governed_repo(dir: &Path, with_proof_cmd: bool) {
    run_git(dir, &["init", "-q", "-b", "master"]);
    run_git(dir, &["config", "user.email", "test@decapod.local"]);
    run_git(dir, &["config", "user.name", "Decapod Test"]);

    fs::write(dir.join("README.md"), "# External Workspace Test Repo\n").expect("write readme");
    fs::write(dir.join("app.txt"), "initial\n").expect("write app.txt");
    run_git(dir, &["add", "-A"]);
    run_git(dir, &["commit", "-m", "initial commit"]);

    let init = run_decapod(
        dir,
        "setup-agent",
        None,
        &[
            "init",
            "--force",
            "--backend",
            "sqlite",
            "--no-ci",
            "--no-container-workspaces",
            "--isolation-mode",
            "worktree",
        ],
        &[],
    );
    assert!(
        init.status.success(),
        "decapod init failed: stdout={} stderr={}",
        String::from_utf8_lossy(&init.stdout),
        String::from_utf8_lossy(&init.stderr)
    );

    if with_proof_cmd {
        fs::create_dir_all(dir.join(".github/workflows")).expect("mkdir workflows");
        fs::write(
            dir.join(".github/workflows/check.yml"),
            "name: check\non: [push]\njobs:\n  app_repaired:\n    runs-on: ubuntu-latest\n    steps:\n      - run: grep -q repaired app.txt\n",
        )
        .expect("write workflow");
    }

    run_git(dir, &["add", "-A"]);
    run_git(dir, &["commit", "-m", "initialize decapod governance"]);

    if with_proof_cmd {
        let grep_bin = Path::new("/usr/bin/grep")
            .canonicalize()
            .unwrap_or_else(|_| PathBuf::from("/usr/bin/grep"));
        let grep_str = grep_bin.to_string_lossy().to_string();
        let config_path = dir.join(".decapod/config.toml");
        let mut config: toml::Value =
            toml::from_str(&fs::read_to_string(&config_path).expect("read config.toml"))
                .expect("parse config.toml");
        let commands = vec![ProofDef {
            name: "app_repaired".to_string(),
            command: grep_str.clone(),
            args: vec![
                "-q".to_string(),
                "repaired".to_string(),
                "app.txt".to_string(),
            ],
            description: "Verify app.txt contains repaired marker".to_string(),
            required: true,
        }];
        let mut executions = BTreeMap::new();
        executions.insert(
            "app_repaired".to_string(),
            RepositoryExecution {
                program: grep_str.clone(),
                toolchain_files: BTreeMap::from([("grep".to_string(), grep_str)]),
                platforms: BTreeMap::new(),
                environment: BTreeMap::new(),
                directory: ".".to_string(),
                timeout_seconds: 30,
            },
        );
        let mut contract = RepositoryContract {
            canonical_local_target: true,
            reviewed_commands_digest: String::new(),
            source_coverage: vec![SourceCoverage {
                source: ".github/workflows/check.yml".to_string(),
                commands: vec!["app_repaired".to_string()],
                ci_only: false,
                reason: None,
            }],
            executions,
            targets: BTreeMap::new(),
            non_verification_paths: Vec::new(),
        };
        contract.reviewed_commands_digest =
            repository_profile::command_contract_digest(&commands, &contract)
                .expect("command contract digest");
        let sources = validation_runtime::discover_source_inventory(
            &validation_runtime::Options {
                root: dir.canonicalize().expect("canonical repo root"),
                git: PathBuf::from("/usr/bin/git")
                    .canonicalize()
                    .unwrap_or_else(|_| PathBuf::from("/usr/bin/git")),
                repository: "decapodlabs/external-ws-2215-fixture".to_string(),
                base_branch: "master".to_string(),
                accepted_base_ref: "refs/heads/master".to_string(),
                evidence_parent: std::env::temp_dir()
                    .canonicalize()
                    .expect("canonical temp dir"),
                timeout: std::time::Duration::from_secs(60),
                max_input_bytes: 8 * 1024 * 1024 * 1024,
                max_files: 200_000,
                max_output_bytes: 16 * 1024 * 1024,
                target: None,
            },
            &Cancellation::default(),
        )
        .expect("discover source inventory");

        let root_tbl = config.as_table_mut().expect("config root table");
        let repo_tbl = root_tbl["repo"].as_table_mut().expect("repo table");
        repo_tbl.insert("canonical_local_target".into(), toml::Value::Boolean(true));
        let proof_tbl = root_tbl
            .entry("proof")
            .or_insert_with(|| toml::Value::Table(Default::default()))
            .as_table_mut()
            .expect("proof table");
        proof_tbl.insert(
            "validation_buildkite_preflights".into(),
            toml::Value::Boolean(false),
        );
        proof_tbl.insert(
            "commands".into(),
            toml::Value::try_from(&commands).expect("serialize commands"),
        );
        proof_tbl.insert(
            "repository_contract".into(),
            toml::Value::try_from(&contract).expect("serialize contract"),
        );
        proof_tbl.insert(
            "required_profile".into(),
            toml::Value::try_from(&ProfileDeclaration {
                id: repository_profile::REQUIRED_PROFILE.to_string(),
                reviewed_sources_digest: sources.digest().expect("sources digest"),
            })
            .expect("serialize required_profile"),
        );
        fs::write(
            &config_path,
            toml::to_string_pretty(&config).expect("format config.toml"),
        )
        .expect("write config.toml");
        run_git(dir, &["add", "-A"]);
        run_git(dir, &["commit", "-m", "configure repo.pr-readiness.v1"]);
    }
}

fn create_and_claim_task(dir: &Path, agent_id: &str, pw: &str, title: &str) -> String {
    create_and_claim_scoped_task(dir, agent_id, pw, title, "")
}

fn create_and_claim_scoped_task(
    dir: &Path,
    agent_id: &str,
    pw: &str,
    title: &str,
    scope: &str,
) -> String {
    let add = run_decapod(
        dir,
        agent_id,
        Some(pw),
        &["todo", "add", title, "--scope", scope],
        &[],
    );
    assert!(
        add.status.success(),
        "todo add failed: stdout={} stderr={}",
        String::from_utf8_lossy(&add.stdout),
        String::from_utf8_lossy(&add.stderr)
    );
    let add_json: Value = serde_json::from_slice(&add.stdout).expect("parse todo add json");
    let task_id = add_json["id"].as_str().expect("todo id string").to_string();

    let claim = run_decapod(
        dir,
        agent_id,
        Some(pw),
        &["todo", "claim", "--id", &task_id],
        &[],
    );
    assert!(
        claim.status.success(),
        "todo claim failed: stdout={} stderr={}",
        String::from_utf8_lossy(&claim.stdout),
        String::from_utf8_lossy(&claim.stderr)
    );
    task_id
}

#[test]
fn external_workspace_before_attach_fails_closed_and_after_attach_supports_failure_repair_validate()
{
    let tmp = TempDir::new().expect("tempdir");
    let main_repo = tmp.path().join("repo");
    fs::create_dir_all(&main_repo).expect("mkdir repo");
    setup_governed_repo(&main_repo, true);

    // Provision an external Git worktree OUTSIDE `.decapod/workspaces/` with a
    // custom branch name that contains NO Decapod task ID.
    let ext_wt = tmp.path().join("ext-wt");
    run_git(
        &main_repo,
        &[
            "worktree",
            "add",
            "-b",
            "custom/feature-x",
            ext_wt.to_str().unwrap(),
        ],
    );

    let pw_a = acquire_session(&main_repo, "agent-alpha");
    let task_id = create_and_claim_task(
        &main_repo,
        "agent-alpha",
        &pw_a,
        "Implement feature-x in externally provisioned worktree",
    );

    // 1. BEFORE ATTACH: fail closed everywhere (even with active claim + external env).
    let status_before = run_decapod(
        &ext_wt,
        "agent-alpha",
        Some(&pw_a),
        &["workspace", "status"],
        &[("BEADS_TASK_ID", "EXT-999")],
    );
    assert!(status_before.status.success());
    let status_before_json: Value =
        serde_json::from_slice(&status_before.stdout).expect("parse workspace status before");
    assert_eq!(status_before_json["workspace"]["can_work"], false);
    assert!(status_before_json["workspace"]["ownership_kind"].is_null());

    let cp_before = run_decapod(
        &ext_wt,
        "agent-alpha",
        Some(&pw_a),
        &[
            "govern",
            "artifacts",
            "checkpoint",
            "--id",
            "cp-unattached",
            "--summary",
            "must fail before attach",
        ],
        &[],
    );
    assert!(
        !cp_before.status.success(),
        "checkpoint MUST fail before attach"
    );
    assert!(
        String::from_utf8_lossy(&cp_before.stderr).contains("SCOPE_VIOLATION"),
        "expected SCOPE_VIOLATION before attach, got: {}",
        String::from_utf8_lossy(&cp_before.stderr)
    );

    let val_before = run_decapod(&ext_wt, "agent-alpha", Some(&pw_a), &["validate"], &[]);
    assert!(
        !val_before.status.success(),
        "validate MUST fail before attach"
    );
    let val_before_combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&val_before.stdout),
        String::from_utf8_lossy(&val_before.stderr)
    );
    assert!(
        val_before_combined.contains("Unattached external Git worktree")
            || val_before_combined.contains("workspace_context_mismatch"),
        "expected unattached external worktree refusal before attach, got: {val_before_combined}"
    );

    // 2. ATTACH: adopt the external worktree into custody for the claimed task.
    let attach = run_decapod(
        &ext_wt,
        "agent-alpha",
        Some(&pw_a),
        &[
            "workspace",
            "attach",
            "--task-id",
            &task_id,
            "--external-ref",
            "scheduler:job-2215",
        ],
        &[],
    );
    assert!(
        attach.status.success(),
        "workspace attach failed: stdout={} stderr={}",
        String::from_utf8_lossy(&attach.stdout),
        String::from_utf8_lossy(&attach.stderr)
    );
    let attach_json: Value = serde_json::from_slice(&attach.stdout).expect("parse attach json");
    assert_eq!(attach_json["status"], "ok");
    assert_eq!(attach_json["can_work"], true);
    assert_eq!(
        attach_json["ownership_kind"],
        OWNERSHIP_KIND_EXTERNALLY_PROVISIONED
    );
    assert_eq!(attach_json["task_id"], task_id);
    assert_eq!(attach_json["external_ref"], "scheduler:job-2215");

    // Verify `workspace status` reports `can_work: true` and `ownership_kind: "externally_provisioned"`.
    let status_after = run_decapod(
        &ext_wt,
        "agent-alpha",
        Some(&pw_a),
        &["workspace", "status"],
        &[],
    );
    assert!(status_after.status.success());
    let status_after_json: Value =
        serde_json::from_slice(&status_after.stdout).expect("parse status after");
    assert_eq!(status_after_json["workspace"]["can_work"], true);
    assert_eq!(
        status_after_json["workspace"]["ownership_kind"],
        OWNERSHIP_KIND_EXTERNALLY_PROVISIONED
    );

    // Also verify `workspace diagnose --operation workspace.authoring --json` admits it.
    let diag = run_decapod(
        &ext_wt,
        "agent-alpha",
        Some(&pw_a),
        &[
            "workspace",
            "diagnose",
            "--operation",
            "workspace.authoring",
            "--json",
        ],
        &[],
    );
    assert!(
        diag.status.success(),
        "workspace diagnose failed: {}",
        String::from_utf8_lossy(&diag.stderr)
    );
    let diag_json: Value = serde_json::from_slice(&diag.stdout).expect("parse diagnose json");
    assert_eq!(
        diag_json["operation"]["ready"], true,
        "diagnose JSON: {diag_json}"
    );
    assert_eq!(
        diag_json["active_todo"]["task_id"], task_id,
        "diagnose JSON: {diag_json}"
    );

    // 3. FAILURE -> REPAIR -> FRESH EXACT-CANDIDATE VALIDATION SEQUENCE.
    // 3a. Introduce a failing candidate (app.txt does not contain "repaired").
    fs::write(ext_wt.join("app.txt"), "broken candidate\n").expect("write broken app.txt");
    run_git(&ext_wt, &["add", "-A"]);
    let _ = Command::new("git")
        .args(["reset", "-q", "HEAD", "--", ".decapod/governance.json"])
        .current_dir(&ext_wt)
        .status();
    let cp_broken = run_decapod(
        &ext_wt,
        "agent-alpha",
        Some(&pw_a),
        &[
            "govern",
            "artifacts",
            "checkpoint",
            "--id",
            "cp-01-broken",
            "--summary",
            "Commit broken candidate to exercise failure path",
        ],
        &[],
    );
    assert!(
        cp_broken.status.success(),
        "checkpoint in attached external worktree failed: stdout={} stderr={}",
        String::from_utf8_lossy(&cp_broken.stdout),
        String::from_utf8_lossy(&cp_broken.stderr)
    );
    run_git(&ext_wt, &["add", ".decapod/governance.json"]);
    run_git(
        &ext_wt,
        &[
            "commit",
            "-m",
            "broken candidate\n\nDecapod-Checkpoint: cp-01-broken",
        ],
    );

    // Validate on the broken candidate: workspace isolation gate PASSES, candidate governance/proof FAILS.
    let val_broken = run_decapod(
        &ext_wt,
        "agent-alpha",
        Some(&pw_a),
        &["validate", "--format", "json"],
        &[],
    );
    assert!(
        !val_broken.status.success(),
        "validate MUST fail on broken candidate"
    );
    let val_broken_stdout = String::from_utf8_lossy(&val_broken.stdout);
    let val_broken_json: Value = serde_json::from_str(&val_broken_stdout).unwrap_or_else(|e| {
        panic!("parse broken validate json failed: {e}; stdout={val_broken_stdout}")
    });
    let broken_report = &val_broken_json["report"];
    assert!(
        broken_report["gate_timings"]
            .as_array()
            .is_some_and(|gates| gates
                .iter()
                .any(|g| g["name"] == "validate_git_workspace_context")),
        "expected validate_git_workspace_context gate in broken validate report: {val_broken_json}"
    );
    assert!(
        broken_report["failures"]
            .as_array()
            .is_some_and(|failures| !failures.is_empty()
                && failures.iter().all(|f| {
                    let s = f.as_str().unwrap_or("");
                    !s.contains("workspace_context_mismatch")
                        && !s.contains("Not running in isolated git worktree")
                })),
        "broken candidate should fail on candidate governance/proof, NOT workspace isolation: {val_broken_json}"
    );

    // 3b. Repair candidate: fix app.txt, approve governed plan, replace placeholder
    // INTENT.md prose with material content, refresh specs via RPC, checkpoint & commit.
    fs::write(ext_wt.join("app.txt"), "repaired candidate\n").expect("write repaired app.txt");
    let approve = run_decapod(
        &ext_wt,
        "agent-alpha",
        Some(&pw_a),
        &["govern", "plan", "approve"],
        &[],
    );
    assert!(
        approve.status.success(),
        "govern plan approve inside attached external worktree failed: stdout={} stderr={}",
        String::from_utf8_lossy(&approve.stdout),
        String::from_utf8_lossy(&approve.stderr)
    );
    let intent_spec = ext_wt.join(".decapod/managed/specs/INTENT.md");
    if intent_spec.exists() {
        let content = fs::read_to_string(&intent_spec).expect("read INTENT.md");
        let updated = content.replace(
            "Define the user-visible outcome in one paragraph.",
            "Qualify externally provisioned Git worktrees into Decapod authoring custody without delegating governance authority, proving real failure-to-repair validation inside attached non-canonical worktrees.",
        );
        let updated = format!(
            "{updated}\n## External Workspace Qualification (#2215)\n\nVerified feature-x repaired candidate inside an externally provisioned Git worktree attached via `decapod workspace attach`.\n"
        );
        fs::write(&intent_spec, updated).expect("write INTENT.md");
    }
    let rpc_refresh = run_decapod(
        &ext_wt,
        "agent-alpha",
        Some(&pw_a),
        &["rpc", "--op", "specs.refresh"],
        &[],
    );
    assert!(
        rpc_refresh.status.success(),
        "rpc specs.refresh inside attached external worktree failed: stdout={} stderr={}",
        String::from_utf8_lossy(&rpc_refresh.stdout),
        String::from_utf8_lossy(&rpc_refresh.stderr)
    );
    run_git(&ext_wt, &["add", "-A"]);
    let _ = Command::new("git")
        .args(["reset", "-q", "HEAD", "--", ".decapod/governance.json"])
        .current_dir(&ext_wt)
        .status();
    let cp_repaired = run_decapod(
        &ext_wt,
        "agent-alpha",
        Some(&pw_a),
        &[
            "govern",
            "artifacts",
            "checkpoint",
            "--id",
            "cp-02-repaired",
            "--summary",
            "Repair app.txt, approve governed plan, and update living specs",
        ],
        &[],
    );
    assert!(
        cp_repaired.status.success(),
        "repaired checkpoint failed: stdout={} stderr={}",
        String::from_utf8_lossy(&cp_repaired.stdout),
        String::from_utf8_lossy(&cp_repaired.stderr)
    );
    run_git(&ext_wt, &["add", ".decapod/governance.json"]);
    run_git(
        &ext_wt,
        &[
            "commit",
            "-m",
            "repaired candidate\n\nDecapod-Checkpoint: cp-02-repaired",
        ],
    );

    // Run `decapod validate --format json` on the exact repaired candidate.
    let val_repaired = run_decapod(
        &ext_wt,
        "agent-alpha",
        Some(&pw_a),
        &["validate", "--format", "json"],
        &[],
    );
    let val_repaired_out = format!(
        "{}\n{}",
        String::from_utf8_lossy(&val_repaired.stdout),
        String::from_utf8_lossy(&val_repaired.stderr)
    );
    assert!(
        val_repaired.status.success(),
        "validate MUST pass on repaired candidate in attached external worktree: {val_repaired_out}"
    );
    let val_repaired_json: Value =
        serde_json::from_slice(&val_repaired.stdout).unwrap_or_else(|e| {
            panic!("parse repaired validate json failed: {e}; out={val_repaired_out}")
        });
    assert_eq!(
        val_repaired_json["report"]["fail_count"], 0,
        "repaired candidate must have zero validation failures: {val_repaired_json}"
    );

    let rpc_validation = run_decapod(
        &ext_wt,
        "agent-alpha",
        Some(&pw_a),
        &["rpc", "--op", "validate.run", "--params", "{}"],
        &[],
    );
    assert!(
        rpc_validation.status.success(),
        "Local RPC validation failed: stdout={} stderr={}",
        String::from_utf8_lossy(&rpc_validation.stdout),
        String::from_utf8_lossy(&rpc_validation.stderr)
    );
    let rpc_json: Value =
        serde_json::from_slice(&rpc_validation.stdout).expect("Local RPC response");
    assert_eq!(
        val_repaired_json["readiness"]["scope"],
        repository_profile::LOCAL_GIT_READINESS_SCOPE
    );
    assert_eq!(
        rpc_json["result"]["scope"],
        val_repaired_json["readiness"]["scope"]
    );
    assert_eq!(rpc_json["result"]["publication_ready"], false);
}

#[test]
fn external_workspace_concurrency_hijack_refusal_lease_transfer_and_cold_continuation() {
    let tmp = TempDir::new().expect("tempdir");
    let main_repo = tmp.path().join("repo");
    fs::create_dir_all(&main_repo).expect("mkdir repo");
    setup_governed_repo(&main_repo, false);

    let ext_wt_1 = tmp.path().join("ext-wt-1");
    let ext_wt_2 = tmp.path().join("ext-wt-2");
    let ext_wt_3 = tmp.path().join("ext-wt-3");
    run_git(
        &main_repo,
        &[
            "worktree",
            "add",
            "-b",
            "team/alpha-work",
            ext_wt_1.to_str().unwrap(),
        ],
    );
    run_git(
        &main_repo,
        &[
            "worktree",
            "add",
            "-b",
            "team/beta-work",
            ext_wt_2.to_str().unwrap(),
        ],
    );
    run_git(
        &main_repo,
        &[
            "worktree",
            "add",
            "-b",
            "team/alpha-dup",
            ext_wt_3.to_str().unwrap(),
        ],
    );

    let pw_a = acquire_session(&main_repo, "agent-alpha");
    let pw_b = acquire_session(&main_repo, "agent-beta");
    let task_1 = create_and_claim_task(&main_repo, "agent-alpha", &pw_a, "Task 1 for alpha");
    let task_2 = create_and_claim_task(&main_repo, "agent-beta", &pw_b, "Task 2 for beta");

    // Alpha attaches ext_wt_1 -> task_1.
    let attach_1 = run_decapod(
        &ext_wt_1,
        "agent-alpha",
        Some(&pw_a),
        &["workspace", "attach", "--task-id", &task_1],
        &[],
    );
    assert!(attach_1.status.success(), "alpha attach failed");

    // Hijack attempt 1: Beta tries to attach task_1 on ext_wt_1 while Alpha holds lease.
    let hijack_1 = run_decapod(
        &ext_wt_1,
        "agent-beta",
        Some(&pw_b),
        &["workspace", "attach", "--task-id", &task_1],
        &[],
    );
    assert!(!hijack_1.status.success(), "beta must not hijack task_1");
    assert!(
        String::from_utf8_lossy(&hijack_1.stderr).contains("AUTHORING_CUSTODY_STALE"),
        "expected AUTHORING_CUSTODY_STALE, got: {}",
        String::from_utf8_lossy(&hijack_1.stderr)
    );

    // Hijack attempt 2: Beta tries to bind task_2 onto Alpha's occupied ext_wt_1.
    let hijack_2 = run_decapod(
        &ext_wt_1,
        "agent-beta",
        Some(&pw_b),
        &["workspace", "attach", "--task-id", &task_2],
        &[],
    );
    assert!(
        !hijack_2.status.success(),
        "beta must not overwrite occupied checkout"
    );
    assert!(
        String::from_utf8_lossy(&hijack_2.stderr).contains("AUTHORING_CHECKOUT_OCCUPIED"),
        "expected AUTHORING_CHECKOUT_OCCUPIED, got: {}",
        String::from_utf8_lossy(&hijack_2.stderr)
    );

    // Hijack attempt 3: Beta tries to detach Alpha's actively bound worktree.
    let hijack_detach = run_decapod(
        &ext_wt_1,
        "agent-beta",
        Some(&pw_b),
        &["workspace", "detach"],
        &[],
    );
    assert!(
        !hijack_detach.status.success(),
        "beta must not detach alpha's active binding"
    );
    assert!(
        String::from_utf8_lossy(&hijack_detach.stderr).contains("AUTHORING_CHECKOUT_OCCUPIED"),
        "expected AUTHORING_CHECKOUT_OCCUPIED on hijack detach, got: {}",
        String::from_utf8_lossy(&hijack_detach.stderr)
    );

    // One-task-one-live-worktree invariant: Alpha tries to attach task_1 to ext_wt_3 too.
    let dup_task_bind = run_decapod(
        &ext_wt_3,
        "agent-alpha",
        Some(&pw_a),
        &["workspace", "attach", "--task-id", &task_1],
        &[],
    );
    assert!(
        !dup_task_bind.status.success(),
        "one task must not bind two live worktrees"
    );
    assert!(
        String::from_utf8_lossy(&dup_task_bind.stderr).contains("AUTHORING_TASK_ALREADY_BOUND"),
        "expected AUTHORING_TASK_ALREADY_BOUND, got: {}",
        String::from_utf8_lossy(&dup_task_bind.stderr)
    );

    // Valid disjoint concurrent work: Beta attaches task_2 to ext_wt_2.
    let attach_2 = run_decapod(
        &ext_wt_2,
        "agent-beta",
        Some(&pw_b),
        &["workspace", "attach", "--task-id", &task_2],
        &[],
    );
    assert!(
        attach_2.status.success(),
        "disjoint external worktree attach failed: {}",
        String::from_utf8_lossy(&attach_2.stderr)
    );

    // Cold continuation & lease transfer:
    // Alpha yields/releases task_1 -> Beta claims task_1 and attaches to ext_wt_1.
    let release_1 = run_decapod(
        &main_repo,
        "agent-alpha",
        Some(&pw_a),
        &["todo", "release", "--id", &task_1],
        &[],
    );
    assert!(
        release_1.status.success(),
        "alpha release failed: {}",
        String::from_utf8_lossy(&release_1.stderr)
    );

    // Alpha's status in ext_wt_1 must now be false.
    let alpha_after_release = run_decapod(
        &ext_wt_1,
        "agent-alpha",
        Some(&pw_a),
        &["workspace", "status"],
        &[],
    );
    let alpha_json: Value =
        serde_json::from_slice(&alpha_after_release.stdout).expect("parse alpha status");
    assert_eq!(alpha_json["workspace"]["can_work"], false);

    // Beta claims task_1 and continues in ext_wt_1.
    let beta_claim_1 = run_decapod(
        &main_repo,
        "agent-beta",
        Some(&pw_b),
        &["todo", "claim", "--id", &task_1],
        &[],
    );
    assert!(
        beta_claim_1.status.success(),
        "beta claim task_1 failed: {}",
        String::from_utf8_lossy(&beta_claim_1.stderr)
    );
    let beta_attach_1 = run_decapod(
        &ext_wt_1,
        "agent-beta",
        Some(&pw_b),
        &["workspace", "attach", "--task-id", &task_1],
        &[],
    );
    assert!(
        beta_attach_1.status.success(),
        "beta cold continuation attach failed: {}",
        String::from_utf8_lossy(&beta_attach_1.stderr)
    );
    let beta_status = run_decapod(
        &ext_wt_1,
        "agent-beta",
        Some(&pw_b),
        &["workspace", "status"],
        &[],
    );
    let beta_json: Value = serde_json::from_slice(&beta_status.stdout).expect("parse beta status");
    assert_eq!(beta_json["workspace"]["can_work"], true);
    assert_eq!(
        beta_json["workspace"]["ownership_kind"],
        OWNERSHIP_KIND_EXTERNALLY_PROVISIONED
    );

    // Beta can execute a governed checkpoint in ext_wt_1 after lease transfer.
    fs::write(ext_wt_1.join("continuation.txt"), "continued by beta\n").expect("write file");
    run_git(&ext_wt_1, &["add", "-A"]);
    let _ = Command::new("git")
        .args(["reset", "-q", "HEAD", "--", ".decapod/governance.json"])
        .current_dir(&ext_wt_1)
        .status();
    let beta_cp = run_decapod(
        &ext_wt_1,
        "agent-beta",
        Some(&pw_b),
        &[
            "govern",
            "artifacts",
            "checkpoint",
            "--id",
            "cp-beta-continue",
            "--summary",
            "Cold continuation commit by second authorized client",
        ],
        &[],
    );
    assert!(
        beta_cp.status.success(),
        "beta continuation checkpoint failed: {}",
        String::from_utf8_lossy(&beta_cp.stderr)
    );
}

#[test]
fn external_workspace_negative_controls_and_interrupted_adoption_recovery() {
    let tmp = TempDir::new().expect("tempdir");
    let main_repo = tmp.path().join("repo");
    fs::create_dir_all(&main_repo).expect("mkdir repo");
    setup_governed_repo(&main_repo, false);

    let store_root = main_repo.join(".decapod/data");
    let pw = acquire_session(&main_repo, "agent-sec");
    let task_id = create_and_claim_task(&main_repo, "agent-sec", &pw, "Security negative controls");

    // 1. Main repo on protected branch `master` -> refused.
    let attach_main = run_decapod(
        &main_repo,
        "agent-sec",
        Some(&pw),
        &["workspace", "attach", "--task-id", &task_id],
        &[],
    );
    assert!(!attach_main.status.success(), "main repo must be refused");
    assert!(
        String::from_utf8_lossy(&attach_main.stderr).contains("AUTHORING_CHECKOUT_UNVERIFIED"),
        "expected AUTHORING_CHECKOUT_UNVERIFIED on main repo, got: {}",
        String::from_utf8_lossy(&attach_main.stderr)
    );

    // 2. External worktree on protected branch `release/v1` -> refused.
    let protected_wt = tmp.path().join("protected-wt");
    run_git(
        &main_repo,
        &[
            "worktree",
            "add",
            "-b",
            "release/v1",
            protected_wt.to_str().unwrap(),
        ],
    );
    let attach_protected = run_decapod(
        &protected_wt,
        "agent-sec",
        Some(&pw),
        &["workspace", "attach", "--task-id", &task_id],
        &[],
    );
    assert!(
        !attach_protected.status.success(),
        "protected branch worktree must be refused"
    );

    // 3. Mismatched repository worktree -> refused.
    let other_repo = tmp.path().join("other-repo");
    fs::create_dir_all(&other_repo).expect("mkdir other");
    run_git(&other_repo, &["init", "-q", "-b", "master"]);
    run_git(&other_repo, &["config", "user.email", "t@t.local"]);
    run_git(&other_repo, &["config", "user.name", "T"]);
    fs::write(other_repo.join("x.txt"), "other\n").unwrap();
    run_git(&other_repo, &["add", "-A"]);
    run_git(&other_repo, &["commit", "-m", "other init"]);
    let other_wt = tmp.path().join("other-wt");
    run_git(
        &other_repo,
        &[
            "worktree",
            "add",
            "-b",
            "custom/other",
            other_wt.to_str().unwrap(),
        ],
    );
    let mismatch = admit_external_authoring(&store_root, &other_wt, "agent-sec", &task_id, None);
    assert!(
        mismatch.is_err(),
        "mismatched repo worktree must be refused"
    );
    assert!(
        mismatch
            .unwrap_err()
            .to_string()
            .contains("AUTHORING_CHECKOUT_UNVERIFIED")
    );

    // 4. Unregistered plain directory -> refused.
    let plain_dir = tmp.path().join("unregistered-dir");
    fs::create_dir_all(&plain_dir).unwrap();
    let unreg = admit_external_authoring(&store_root, &plain_dir, "agent-sec", &task_id, None);
    assert!(unreg.is_err(), "unregistered directory must be refused");

    // 5. Symlink-aliased path -> refused at both Rust API and CLI layers.
    let ext_wt = tmp.path().join("ext-wt");
    run_git(
        &main_repo,
        &[
            "worktree",
            "add",
            "-b",
            "custom/real-branch",
            ext_wt.to_str().unwrap(),
        ],
    );
    #[cfg(unix)]
    {
        let alias_wt = tmp.path().join("alias-wt");
        std::os::unix::fs::symlink(&ext_wt, &alias_wt).expect("create symlink alias");
        let symlink_api =
            admit_external_authoring(&store_root, &alias_wt, "agent-sec", &task_id, None);
        assert!(
            symlink_api.is_err(),
            "symlink-aliased path must be refused in API"
        );
        assert!(
            symlink_api
                .unwrap_err()
                .to_string()
                .contains("AUTHORING_CHECKOUT_UNVERIFIED")
        );

        let symlink_cli = run_decapod(
            &alias_wt,
            "agent-sec",
            Some(&pw),
            &["workspace", "attach", "--task-id", &task_id],
            &[("PWD", alias_wt.to_str().unwrap())],
        );
        assert!(
            !symlink_cli.status.success(),
            "symlink-aliased PWD must be refused in CLI"
        );
    }

    // 6. Unknown actor -> refused.
    let unknown_actor = admit_external_authoring(&store_root, &ext_wt, "unknown", &task_id, None);
    assert!(unknown_actor.is_err());
    assert!(
        unknown_actor
            .unwrap_err()
            .to_string()
            .contains("AUTHORING_ACTOR_REQUIRED")
    );

    // 7. Interrupted adoption recovery (idempotent re-attach without duplicating bindings).
    let first = run_decapod(
        &ext_wt,
        "agent-sec",
        Some(&pw),
        &[
            "workspace",
            "attach",
            "--task-id",
            &task_id,
            "--external-ref",
            "ext:run-1",
        ],
        &[],
    );
    assert!(first.status.success(), "first attach failed");
    let second = run_decapod(
        &ext_wt,
        "agent-sec",
        Some(&pw),
        &[
            "workspace",
            "attach",
            "--task-id",
            &task_id,
            "--external-ref",
            "ext:run-1",
        ],
        &[],
    );
    assert!(
        second.status.success(),
        "idempotent re-attach after interruption must succeed: {}",
        String::from_utf8_lossy(&second.stderr)
    );
    let binding = lookup_authoring_binding(&store_root, &ext_wt)
        .expect("lookup binding")
        .expect("binding exists");
    assert_eq!(binding.task_id, task_id);
    assert_eq!(
        binding.ownership_kind,
        OWNERSHIP_KIND_EXTERNALLY_PROVISIONED
    );

    // 8. Altered worktree identity: switch branch underneath -> fail closed!
    run_git(&ext_wt, &["checkout", "-b", "custom/switched-underneath"]);
    let after_switch = check_authoring(&store_root, &ext_wt, "agent-sec", false);
    assert!(
        after_switch.is_err(),
        "branch switch underneath attached worktree MUST fail closed"
    );
    assert!(
        after_switch
            .unwrap_err()
            .to_string()
            .contains("AUTHORING_BINDING_STALE")
    );
    let status_switched = run_decapod(
        &ext_wt,
        "agent-sec",
        Some(&pw),
        &["workspace", "status"],
        &[],
    );
    let switched_json: Value =
        serde_json::from_slice(&status_switched.stdout).expect("parse switched status");
    assert_eq!(switched_json["workspace"]["can_work"], false);

    // 9. Expired lease -> fail closed!
    run_git(&ext_wt, &["checkout", "custom/real-branch"]);
    assert!(check_authoring(&store_root, &ext_wt, "agent-sec", false).is_ok());
    {
        let conn =
            decapod::core::db::Connection::open(decapod::core::todo::todo_db_path(&store_root))
                .expect("open todo db");
        conn.execute(
            "UPDATE tasks SET lease_expires_at = '1Z' WHERE id = ?1",
            [&task_id],
        )
        .expect("expire lease");
    }
    let after_expire = check_authoring(&store_root, &ext_wt, "agent-sec", false);
    assert!(
        after_expire.is_err(),
        "expired lease MUST fail closed in attached external worktree"
    );
    assert!(
        after_expire
            .unwrap_err()
            .to_string()
            .contains("AUTHORING_CUSTODY_STALE")
    );
}

#[test]
fn refused_external_workspace_admission_leaves_no_binding_or_event() {
    use decapod::core::events::{self, WORKSPACE_LIFECYCLE};

    let tmp = TempDir::new().expect("temp directory");
    let main_repo = tmp.path().join("repo");
    fs::create_dir(&main_repo).expect("create repo");
    setup_governed_repo(&main_repo, false);

    let agent_id = "scoped-workspace-agent";
    let password = acquire_session(&main_repo, agent_id);
    let task_id = create_and_claim_scoped_task(
        &main_repo,
        agent_id,
        &password,
        "Task without workspace attach permission",
        "ops:[todo.claim]",
    );
    let checkout = tmp.path().join("external");
    run_git(
        &main_repo,
        &[
            "worktree",
            "add",
            "-b",
            "external/scoped",
            checkout.to_str().expect("UTF-8 path"),
        ],
    );
    let store_root = main_repo.join(".decapod/data");
    let before = events::query(&store_root, WORKSPACE_LIFECYCLE, 100).expect("read lifecycle");
    let output = run_decapod(
        &checkout,
        agent_id,
        Some(&password),
        &["workspace", "attach", "--task-id", &task_id],
        &[],
    );
    assert!(!output.status.success(), "scoped attach must be refused");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("GRANT_OPERATION_NOT_PERMITTED"), "{stderr}");
    assert_eq!(
        lookup_authoring_binding(&store_root, &checkout).expect("lookup binding"),
        None
    );
    assert_eq!(
        events::query(&store_root, WORKSPACE_LIFECYCLE, 100).expect("read lifecycle after refusal"),
        before
    );
}

#[test]
fn external_workspace_prune_and_detach_preserve_files_branch_and_worktree() {
    let tmp = TempDir::new().expect("tempdir");
    let main_repo = tmp.path().join("repo");
    fs::create_dir_all(&main_repo).expect("mkdir repo");
    setup_governed_repo(&main_repo, false);

    let ext_wt = tmp.path().join("ext-owned-wt");
    run_git(
        &main_repo,
        &[
            "worktree",
            "add",
            "-b",
            "custom/owned-by-scheduler",
            ext_wt.to_str().unwrap(),
        ],
    );

    let pw = acquire_session(&main_repo, "agent-retire");
    let task_id = create_and_claim_task(
        &main_repo,
        "agent-retire",
        &pw,
        "Ownership and retirement safety",
    );

    let attach = run_decapod(
        &ext_wt,
        "agent-retire",
        Some(&pw),
        &["workspace", "attach", "--task-id", &task_id],
        &[],
    );
    assert!(attach.status.success(), "attach failed");

    // Create a unique uncommitted file inside the external worktree.
    let precious = ext_wt.join("precious_uncommitted.txt");
    fs::write(&precious, "never delete externally owned work\n").expect("write precious");

    // Run `workspace prune` AND `workspace prune --force` from main_repo.
    for prune_args in [
        &["workspace", "prune"][..],
        &["workspace", "prune", "--force"][..],
    ] {
        let prune_out = run_decapod(&main_repo, "agent-retire", Some(&pw), prune_args, &[]);
        assert!(
            prune_out.status.success(),
            "prune {:?} failed: {}",
            prune_args,
            String::from_utf8_lossy(&prune_out.stderr)
        );
        let prune_json: Value =
            serde_json::from_slice(&prune_out.stdout).expect("parse prune json");
        let skipped = prune_json["skipped"].as_array().expect("skipped array");
        assert!(
            skipped
                .iter()
                .any(|entry| entry["reason"] == "externally_owned"),
            "prune {:?} must explicitly skip externally owned worktree with reason=externally_owned: {prune_json}",
            prune_args
        );
        assert!(
            ext_wt.is_dir(),
            "prune MUST NEVER delete external worktree dir"
        );
        assert_eq!(
            fs::read_to_string(&precious).expect("precious preserved"),
            "never delete externally owned work\n"
        );
    }

    // Run `workspace detach`: releases custody binding ONLY; preserves dir, branch, files.
    let detach = run_decapod(
        &ext_wt,
        "agent-retire",
        Some(&pw),
        &["workspace", "detach"],
        &[],
    );
    assert!(
        detach.status.success(),
        "detach failed: {}",
        String::from_utf8_lossy(&detach.stderr)
    );
    let detach_json: Value = serde_json::from_slice(&detach.stdout).expect("parse detach json");
    assert_eq!(detach_json["status"], "ok");
    assert_eq!(detach_json["detached"], true);
    assert_eq!(detach_json["worktree_preserved"], true);
    assert_eq!(detach_json["task_id"], task_id);

    // Everything on disk and in Git MUST still exist intact.
    assert!(ext_wt.is_dir(), "detach MUST NOT delete worktree dir");
    assert_eq!(
        fs::read_to_string(&precious).expect("precious intact after detach"),
        "never delete externally owned work\n"
    );
    let branch_check = run_git(&ext_wt, &["branch", "--show-current"]);
    assert_eq!(
        String::from_utf8_lossy(&branch_check.stdout).trim(),
        "custom/owned-by-scheduler"
    );

    // Custody binding is gone -> workspace status is now false and idempotent detach reports detached=false.
    let status_post = run_decapod(
        &ext_wt,
        "agent-retire",
        Some(&pw),
        &["workspace", "status"],
        &[],
    );
    let post_json: Value = serde_json::from_slice(&status_post.stdout).expect("parse post status");
    assert_eq!(post_json["workspace"]["can_work"], false);

    let detach_again = run_decapod(
        &ext_wt,
        "agent-retire",
        Some(&pw),
        &["workspace", "detach"],
        &[],
    );
    assert!(detach_again.status.success());
    let detach_again_json: Value =
        serde_json::from_slice(&detach_again.stdout).expect("parse second detach");
    assert_eq!(detach_again_json["detached"], false);
    assert_eq!(detach_again_json["worktree_preserved"], true);

    // Verify Decapod-managed workspaces still work unchanged and refuse `workspace detach`.
    let ensure_managed = run_decapod(
        &main_repo,
        "agent-retire",
        Some(&pw),
        &["workspace", "ensure"],
        &[],
    );
    assert!(
        ensure_managed.status.success(),
        "managed workspace ensure regression: {}",
        String::from_utf8_lossy(&ensure_managed.stderr)
    );
    let managed_json: Value =
        serde_json::from_slice(&ensure_managed.stdout).expect("parse managed ensure");
    let managed_path = PathBuf::from(
        managed_json["worktree_path"]
            .as_str()
            .expect("managed worktree_path"),
    );
    assert!(workspace::is_canonical_decapod_workspace_path(
        &managed_path
    ));

    let detach_managed = run_decapod(
        &managed_path,
        "agent-retire",
        Some(&pw),
        &["workspace", "detach"],
        &[],
    );
    assert!(
        !detach_managed.status.success(),
        "workspace detach MUST refuse decapod_managed worktrees"
    );
    assert!(
        String::from_utf8_lossy(&detach_managed.stderr)
            .contains("WORKSPACE_DETACH_MANAGED_REFUSED"),
        "expected WORKSPACE_DETACH_MANAGED_REFUSED, got: {}",
        String::from_utf8_lossy(&detach_managed.stderr)
    );

    // Quick API sanity check: claim_task still enforces normal exclusive custody.
    let _ = claim_task(
        &main_repo.join(".decapod/data"),
        &task_id,
        "agent-retire",
        ClaimMode::Exclusive,
    );
}

#[test]
fn external_workspace_rpc_interop_manifest_and_native_boundary_parity_2270() {
    let tmp = TempDir::new().expect("tempdir");
    let main_repo = tmp.path().join("repo");
    fs::create_dir_all(&main_repo).expect("create repo dir");
    setup_governed_repo(&main_repo, false);

    let pw = acquire_session(&main_repo, "agent-rpc-2270");

    // 1. interop.manifest advertises workspace.attach and workspace.detach as implemented,
    //    and interop.drift.check reports zero dispatcher/authorization drift.
    let manifest_out = run_decapod(
        &main_repo,
        "agent-rpc-2270",
        Some(&pw),
        &["rpc", "--op", "interop.manifest", "--params", "{}"],
        &[],
    );
    assert!(
        manifest_out.status.success(),
        "interop.manifest failed: {}",
        String::from_utf8_lossy(&manifest_out.stderr)
    );
    let manifest_json: Value =
        serde_json::from_slice(&manifest_out.stdout).expect("parse interop.manifest");
    assert_eq!(manifest_json["success"], true);
    let capabilities = manifest_json["result"]["manifest"]["capabilities"]
        .as_array()
        .expect("manifest capabilities");
    for op_id in ["rpc:workspace.attach", "rpc:workspace.detach"] {
        let cap = capabilities
            .iter()
            .find(|c| c["id"] == op_id)
            .unwrap_or_else(|| panic!("interop.manifest missing {op_id}"));
        assert_eq!(cap["implementation_status"], "implemented");
        assert_eq!(cap["implementation"]["session_required"], true);
    }

    let drift_out = run_decapod(
        &main_repo,
        "agent-rpc-2270",
        Some(&pw),
        &["rpc", "--op", "interop.drift.check", "--params", "{}"],
        &[],
    );
    assert!(
        drift_out.status.success(),
        "interop.drift.check failed: {}",
        String::from_utf8_lossy(&drift_out.stderr)
    );
    let drift_json: Value =
        serde_json::from_slice(&drift_out.stdout).expect("parse interop.drift.check");
    assert_eq!(drift_json["success"], true);
    assert_eq!(
        drift_json["result"]["clean"], true,
        "interop.drift.check must stay clean: {drift_json}"
    );

    // 2. Create and claim a task, then provision an external worktree outside .decapod/workspaces/.
    let task_id = create_and_claim_task(
        &main_repo,
        "agent-rpc-2270",
        &pw,
        "Attach and detach external worktree via RPC (#2270)",
    );
    let ext_wt = tmp.path().join("external-rpc-2270");
    run_git(
        &main_repo,
        &[
            "worktree",
            "add",
            "-b",
            "orchestrator/rpc-2270",
            ext_wt.to_str().unwrap(),
        ],
    );
    fs::write(ext_wt.join("external_marker.txt"), "keep-me\n").expect("write marker");

    // 3. Attach via RPC `workspace.attach` and verify custody + workspace status.
    let attach_out = run_decapod(
        &ext_wt,
        "agent-rpc-2270",
        Some(&pw),
        &[
            "rpc",
            "--op",
            "workspace.attach",
            "--params",
            &serde_json::json!({
                "task_id": task_id,
                "external_ref": "runner:job-2270"
            })
            .to_string(),
        ],
        &[],
    );
    assert!(
        attach_out.status.success(),
        "workspace.attach RPC failed: stdout={} stderr={}",
        String::from_utf8_lossy(&attach_out.stdout),
        String::from_utf8_lossy(&attach_out.stderr)
    );
    let attach_json: Value =
        serde_json::from_slice(&attach_out.stdout).expect("parse workspace.attach");
    assert_eq!(attach_json["success"], true);
    assert_eq!(
        attach_json["result"]["ownership_kind"],
        OWNERSHIP_KIND_EXTERNALLY_PROVISIONED
    );
    assert_eq!(attach_json["result"]["task_id"], task_id);
    assert_eq!(attach_json["result"]["external_ref"], "runner:job-2270");
    assert_eq!(attach_json["result"]["can_work"], true);

    // 4. Detach via RPC `workspace.detach` and verify custody released while external files stay intact.
    let detach_out = run_decapod(
        &ext_wt,
        "agent-rpc-2270",
        Some(&pw),
        &["rpc", "--op", "workspace.detach", "--params", "{}"],
        &[],
    );
    assert!(
        detach_out.status.success(),
        "workspace.detach RPC failed: stdout={} stderr={}",
        String::from_utf8_lossy(&detach_out.stdout),
        String::from_utf8_lossy(&detach_out.stderr)
    );
    let detach_json: Value =
        serde_json::from_slice(&detach_out.stdout).expect("parse workspace.detach");
    assert_eq!(detach_json["success"], true);
    assert_eq!(detach_json["result"]["detached"], true);
    assert_eq!(detach_json["result"]["worktree_preserved"], true);
    assert_eq!(
        fs::read_to_string(ext_wt.join("external_marker.txt")).expect("marker preserved"),
        "keep-me\n"
    );

    // 5. Verify native_boundary WorkspaceAttach + WorkspaceDetach round-trip via `decapod infer boundary`.
    let attach_req = tmp.path().join("native-attach.json");
    fs::write(
        &attach_req,
        serde_json::json!({
            "schema_version": "decapod.native-boundary.v1",
            "agent_id": "agent-rpc-2270",
            "boundary": {
                "kind": "workspace_attach",
                "task_id": task_id,
                "external_ref": "native:job-2270"
            }
        })
        .to_string(),
    )
    .expect("write attach request");
    let nb_attach = run_decapod(
        &ext_wt,
        "agent-rpc-2270",
        Some(&pw),
        &["infer", "boundary", "--input", attach_req.to_str().unwrap()],
        &[],
    );
    assert!(
        nb_attach.status.success(),
        "native-boundary workspace_attach failed: stdout={} stderr={}",
        String::from_utf8_lossy(&nb_attach.stdout),
        String::from_utf8_lossy(&nb_attach.stderr)
    );
    let nb_attach_json: Value =
        serde_json::from_slice(&nb_attach.stdout).expect("parse native-boundary attach");
    assert_eq!(nb_attach_json["boundary"], "workspace_attach");
    assert_eq!(nb_attach_json["native_exit_success"], true);
    assert_eq!(
        nb_attach_json["native_result"]["result"]["external_ref"],
        "native:job-2270"
    );

    let detach_req = tmp.path().join("native-detach.json");
    fs::write(
        &detach_req,
        serde_json::json!({
            "schema_version": "decapod.native-boundary.v1",
            "agent_id": "agent-rpc-2270",
            "boundary": {
                "kind": "workspace_detach"
            }
        })
        .to_string(),
    )
    .expect("write detach request");
    let nb_detach = run_decapod(
        &ext_wt,
        "agent-rpc-2270",
        Some(&pw),
        &["infer", "boundary", "--input", detach_req.to_str().unwrap()],
        &[],
    );
    assert!(
        nb_detach.status.success(),
        "native-boundary workspace_detach failed: stdout={} stderr={}",
        String::from_utf8_lossy(&nb_detach.stdout),
        String::from_utf8_lossy(&nb_detach.stderr)
    );
    let nb_detach_json: Value =
        serde_json::from_slice(&nb_detach.stdout).expect("parse native-boundary detach");
    assert_eq!(nb_detach_json["boundary"], "workspace_detach");
    assert_eq!(nb_detach_json["native_exit_success"], true);
    assert_eq!(nb_detach_json["native_result"]["result"]["detached"], true);
    assert_eq!(
        nb_detach_json["native_result"]["result"]["worktree_preserved"],
        true
    );

    // 6. Managed Decapod worktrees still refuse workspace.detach over RPC fail-closed.
    let ensure_managed = run_decapod(
        &main_repo,
        "agent-rpc-2270",
        Some(&pw),
        &["workspace", "ensure"],
        &[],
    );
    assert!(ensure_managed.status.success());
    let managed_json: Value = serde_json::from_slice(&ensure_managed.stdout).unwrap();
    let managed_path = PathBuf::from(managed_json["worktree_path"].as_str().unwrap());
    let managed_detach = run_decapod(
        &managed_path,
        "agent-rpc-2270",
        Some(&pw),
        &["rpc", "--op", "workspace.detach", "--params", "{}"],
        &[],
    );
    let managed_rejected = !managed_detach.status.success()
        || serde_json::from_slice::<Value>(&managed_detach.stdout)
            .is_ok_and(|v| v["success"] == false);
    assert!(
        managed_rejected,
        "workspace.detach RPC must fail closed on decapod_managed worktrees"
    );
}
