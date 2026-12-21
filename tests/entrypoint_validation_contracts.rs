//! Integration tests for entrypoint validation contracts, feature-branch
//! commit discipline, and governed docs admission.

use decapod::core::entrypoint_integrity;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use tempfile::TempDir;

#[path = "support/cli_bin.rs"]
mod cli_bin;
use cli_bin::{
    acquire_session, resolve_decapod_bin, resolve_repo_root, run_decapod, run_decapod_with_env,
};

/// Nested path under `.decapod/workspaces/` so workspace protection treats the
/// tree as an agent worktree (plain TempDir is classified as the main checkout).
fn worktree_like_temp() -> (TempDir, PathBuf) {
    let outer = TempDir::new().expect("temp dir");
    let path = outer
        .path()
        .join(".decapod")
        .join("workspaces")
        .join("test-entrypoint-discipline");
    fs::create_dir_all(&path).expect("create nested worktree path");
    (outer, path)
}

/// Feature-branch repo with init artifacts committed on `main`.
fn git_init_feature_repo(temp_path: &PathBuf) {
    let git = |args: &[&str]| {
        let status = Command::new("git")
            .args(args)
            .current_dir(temp_path)
            .status()
            .expect("run git");
        assert!(status.success(), "git {args:?} failed");
    };
    git(&["init", "-b", "main"]);
    git(&["config", "user.email", "test@example.com"]);
    git(&["config", "user.name", "Decapod Test"]);
    let (success, output) = run_decapod(temp_path, &["init", "--force"]);
    assert!(success, "decapod init should succeed: {output}");
    git(&["add", "-A"]);
    git(&["commit", "-m", "chore: initial decapod scaffold"]);
    git(&["checkout", "-b", "feature/entrypoint-discipline"]);
}

#[test]
fn test_feature_branch_rejects_hand_edited_entrypoint_commit() {
    let (_outer, temp_path) = worktree_like_temp();
    git_init_feature_repo(&temp_path);
    acquire_session(&temp_path);

    let path = temp_path.join("AGENTS.md");
    let mut content = fs::read_to_string(&path).expect("read AGENTS.md");
    content.push_str("\nhand-edited in a PR\n");
    fs::write(&path, content).expect("hand edit");
    let status = Command::new("git")
        .args(["add", "AGENTS.md"])
        .current_dir(&temp_path)
        .status()
        .expect("git add");
    assert!(status.success());
    let status = Command::new("git")
        .args(["commit", "-m", "bad: hand edit entrypoint"])
        .current_dir(&temp_path)
        .status()
        .expect("git commit");
    assert!(status.success());

    // Enable git gates (do not set DECAPOD_VALIDATE_SKIP_GIT_GATES).
    let (success, output) =
        run_decapod_with_env(&temp_path, &["validate", "--format", "json"], &[]);
    assert!(
        !success,
        "hand-edited entrypoint commit must fail: {output}"
    );
    // No verified task/worktree binding exists in this scratch source branch.
    // The CLI must fail closed at its authoring gate, before execution.
    assert!(
        output.contains("AUTHORING_ACTOR_REQUIRED"),
        "unbound source checkout must not be admitted: {output}"
    );
    // Independently prove the precise tampered payload is still rejected by
    // the read-only entrypoint integrity primitive.
    assert!(entrypoint_integrity::validate_entrypoint(&temp_path, "AGENTS.md").is_err());
}

#[cfg(unix)]
#[test]
fn test_feature_branch_rejects_mode_only_entrypoint_touch() {
    use std::os::unix::fs::PermissionsExt;

    let (_outer, temp_path) = worktree_like_temp();
    git_init_feature_repo(&temp_path);
    acquire_session(&temp_path);

    let path = temp_path.join("CLAUDE.md");
    let mut perms = fs::metadata(&path).expect("meta").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&path, perms).expect("chmod");
    let status = Command::new("git")
        .args(["update-index", "--chmod=+x", "CLAUDE.md"])
        .current_dir(&temp_path)
        .status()
        .expect("git update-index");
    assert!(status.success(), "update-index chmod");
    // Ensure the mode change is staged for commit.
    let status = Command::new("git")
        .args(["add", "CLAUDE.md"])
        .current_dir(&temp_path)
        .status()
        .expect("git add");
    assert!(status.success());
    let status = Command::new("git")
        .args(["commit", "-m", "bad: mode-only entrypoint touch"])
        .current_dir(&temp_path)
        .status()
        .expect("git commit");
    assert!(status.success(), "mode-only commit");

    let (success, output) =
        run_decapod_with_env(&temp_path, &["validate", "--format", "json"], &[]);
    assert!(!success, "mode-only entrypoint touch must fail: {output}");
    // The CLI refuses the unbound checkout before it can claim validation.
    assert!(
        output.contains("AUTHORING_ACTOR_REQUIRED"),
        "unbound source checkout must not be admitted: {output}"
    );
    // Preserve the executable-bit fixture for the immutable Git-history mode
    // check, which is also covered by history::tests in the core suite.
    let mode = Command::new("git")
        .args(["ls-tree", "HEAD", "--", "CLAUDE.md"])
        .current_dir(&temp_path)
        .output()
        .expect("read immutable commit mode");
    assert!(mode.status.success());
    assert!(
        String::from_utf8_lossy(&mode.stdout).starts_with("100755 blob "),
        "mode-only fixture must contain a committed executable-bit change"
    );
}

#[test]
fn test_feature_branch_allows_canonical_entrypoint_rewrite() {
    let (_outer, temp_path) = worktree_like_temp();
    git_init_feature_repo(&temp_path);
    acquire_session(&temp_path);

    // Simulate a stale body then force-regenerate via init --force (Decapod path).
    let path = temp_path.join("GEMINI.md");
    fs::write(&path, "stale\n").expect("stale write");
    let (success, output) = run_decapod(&temp_path, &["init", "--force"]);
    assert!(success, "init --force should restore template: {output}");
    let status = Command::new("git")
        .args(["add", "GEMINI.md"])
        .current_dir(&temp_path)
        .status()
        .expect("git add");
    assert!(status.success());
    // Commit only if GEMINI.md actually changed.
    let porcelain = Command::new("git")
        .args(["status", "--porcelain", "GEMINI.md"])
        .current_dir(&temp_path)
        .output()
        .expect("git status");
    if !porcelain.stdout.is_empty() {
        let status = Command::new("git")
            .args(["commit", "-m", "chore: regenerate entrypoint via decapod"])
            .current_dir(&temp_path)
            .status()
            .expect("git commit");
        assert!(status.success());
    }

    let (_success, output) =
        run_decapod_with_env(&temp_path, &["validate", "--format", "json"], &[]);
    // Other gates may still fail (publication bundle, specs, etc.); discipline must not.
    assert!(
        !output.contains("ENTRYPOINT_COMMIT_DISCIPLINE"),
        "canonical rewrite must not trip discipline gate: {output}"
    );
}

#[test]
fn test_feature_branch_allows_canonical_rewrite_from_prior_release() {
    let (_outer, temp_path) = worktree_like_temp();
    git_init_feature_repo(&temp_path);
    acquire_session(&temp_path);

    let prior_release = entrypoint_integrity::render_entrypoint_for_release("AGENTS.md", "0.98.1")
        .expect("prior release should render the canonical entrypoint");
    fs::write(temp_path.join("AGENTS.md"), prior_release).expect("write prior release entrypoint");
    let status = Command::new("git")
        .args(["add", "AGENTS.md"])
        .current_dir(&temp_path)
        .status()
        .expect("git add");
    assert!(status.success());
    let status = Command::new("git")
        .args(["commit", "-m", "chore: restore prior release entrypoint"])
        .current_dir(&temp_path)
        .status()
        .expect("git commit");
    assert!(status.success());

    let (_success, output) =
        run_decapod_with_env(&temp_path, &["validate", "--format", "json"], &[]);
    assert!(
        !output.contains("ENTRYPOINT_COMMIT_DISCIPLINE"),
        "canonical prior-release rewrite must not trip discipline gate: {output}"
    );
}

// This required target has a separate unchanged aggregate budget from CLI
// contracts; retain the genuine governed flow without duplicating API cases.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[path = "common/consumer_readiness_fixture.rs"]
mod consumer_readiness_fixture;
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[path = "support/fresh_docs_readiness.rs"]
mod fresh_docs_readiness;

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn fresh_docs_cli_admission_then_complete_runtime_proves_current_source() {
    fresh_docs_readiness::fresh_governed_docs_cli_admission_then_runtime_executes_first_proof();
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn canonical_local_target_cli_readiness_is_source_bound() {
    fresh_docs_readiness::canonical_local_cli_proves_and_rejects_stale_authority();
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn canonical_workunit_withdraws_superseded_proof_and_recovers_after_lease_renewal() {
    fresh_docs_readiness::canonical_local_workunit_rejects_superseded_proof_and_recovers();
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[path = "acceptance/publication_admission.rs"]
mod publication_admission;

// Keep this multi-stage proof with the required workunit contracts. Running it
// in consumer_readiness exhausted the aggregate CLI 3 budget (#2646).
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn two_isolated_worktrees_require_combined_candidate_validation_and_target_freshness() {
    use consumer_readiness_fixture::{CONFIG, Fixture, LocalHost, git};
    use decapod::core::bounded_process::Cancellation;
    use decapod::core::todo::{self, ClaimMode, TodoCommand};
    use decapod::core::validation_runtime as runtime;
    use std::path::Path;

    let mut fixture = Fixture::new();
    let main_repo = fixture.options.root.clone();

    // A second, executable interface invariant shares the same accepted check
    // and combined-worktree setup: positional-only producer and keyword caller
    // changes each work with the baseline, but are incompatible together.
    fs::write(
        main_repo.join("producer.py"),
        "def identity(value):\n    return value\n",
    )
    .unwrap();
    fs::write(main_repo.join("consumer.py"), "assert identity(7) == 7\n").unwrap();

    // Establish a shared semantic invariant across two regions of `shared_contract.py`:
    // LEFT_DELTA + RIGHT_DELTA <= 1. Each isolated agent edit satisfies the invariant
    // on its own branch, while a clean textual merge violates it until reconciled.
    fs::write(
        main_repo.join("shared_contract.py"),
        "LEFT_DELTA = 0\n\n\nRIGHT_DELTA = 0\n",
    )
    .unwrap();
    fs::write(
        main_repo.join("scripts/check_source.py"),
        "import os\nassert not os.path.exists('Cargo.toml')\nassert open('payload.txt').read() == 'ready\\n', 'consumer source is invalid'\nns = {}\nexec(open('shared_contract.py').read(), ns)\nassert ns['LEFT_DELTA'] + ns['RIGHT_DELTA'] <= 1, 'combined concurrency budget exceeded'\nexec(compile(open('producer.py').read(), 'producer.py', 'exec'), ns)\nexec(compile(open('consumer.py').read(), 'consumer.py', 'exec'), ns)\nassert not os.path.realpath(os.getcwd()).startswith(os.path.realpath(os.environ['FIXTURE_WORKTREE'])), 'proof used mutable worktree'\nassert os.environ['DECAPOD_NATIVE_PROOF_ACTIVE'] == '1'\nassert os.path.isdir(os.environ['HOME'])\nprint('consumer-source-inspected')\n",
    )
    .unwrap();

    fs::write(
        main_repo.join(".gitignore"),
        ".decapod/data/\n.decapod/managed/governance-document.lock\n.decapod/workspaces/\n",
    )
    .unwrap();
    let sources =
        runtime::discover_source_inventory(&fixture.options, &Cancellation::default()).unwrap();
    fixture
        .proof
        .required_profile
        .as_mut()
        .unwrap()
        .reviewed_sources_digest = sources.digest().unwrap();
    let root_cfg = toml::Value::try_from(serde_json::json!({
        "schema_version": "1.0.0",
        "init": {"diagram_style": "ascii", "entrypoints": []},
        "repo": {},
        "proof": fixture.proof,
    }))
    .unwrap();
    fs::write(
        main_repo.join(CONFIG),
        toml::to_string_pretty(&root_cfg).unwrap(),
    )
    .unwrap();
    fixture.commit("add shared semantic invariant to consumer contract");
    git(&main_repo, &["checkout", "main"]);
    git(&main_repo, &["merge", "--ff-only", "consumer-work"]);
    git(&main_repo, &["push", "origin", "main"]);
    git(&main_repo, &["checkout", "consumer-work"]);

    // Provision canonical task store and two overlapping tasks in distinct isolated worktrees.
    let store = main_repo.join(".decapod/data");
    fs::create_dir_all(&store).unwrap();
    todo::initialize_todo_db(&store).unwrap();
    let add_scoped = |title: &str| -> String {
        let cmd = TodoCommand::Add {
            title: title.to_string(),
            description: String::new(),
            tags: String::new(),
            owner: String::new(),
            due: None,
            r#ref: String::new(),
            scope: r#"paths:["shared_contract.py","producer.py","consumer.py"]"#.to_string(),
            dir: Some(main_repo.to_string_lossy().to_string()),
            priority: "medium".to_string(),
            depends_on: String::new(),
            blocks: String::new(),
            parent: None,
            one_shot: 0,
        };
        todo::add_task(&store, &cmd).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let task_a = add_scoped("Agent alpha left-delta slice");
    let task_b = add_scoped("Agent beta right-delta slice");
    assert_eq!(
        todo::claim_task(&store, &task_a, "alpha", ClaimMode::Exclusive).unwrap()["status"],
        "ok"
    );
    let beta_claim = todo::claim_task(&store, &task_b, "beta", ClaimMode::Exclusive).unwrap();
    assert_eq!(beta_claim["status"], "ok");
    assert_eq!(
        beta_claim["result"]["integration_readiness"],
        "combined_candidate_reconciliation_required"
    );

    let wt_alpha_raw = main_repo.join(".decapod/workspaces/wt-alpha");
    let wt_beta_raw = main_repo.join(".decapod/workspaces/wt-beta");
    fs::create_dir_all(wt_alpha_raw.parent().unwrap()).unwrap();
    let branch_alpha = format!("agent/alpha/{task_a}-left");
    let branch_beta = format!("agent/beta/{task_b}-right");
    git(
        &main_repo,
        &[
            "worktree",
            "add",
            "-b",
            &branch_alpha,
            wt_alpha_raw.to_str().unwrap(),
            "main",
        ],
    );
    git(
        &main_repo,
        &[
            "worktree",
            "add",
            "-b",
            &branch_beta,
            wt_beta_raw.to_str().unwrap(),
            "main",
        ],
    );
    let wt_alpha = wt_alpha_raw.canonicalize().unwrap();
    let wt_beta = wt_beta_raw.canonicalize().unwrap();
    todo::admit_authoring(&store, &wt_alpha, "alpha").unwrap();
    todo::admit_authoring(&store, &wt_beta, "beta").unwrap();

    // Helper to build an isolated Fixture view targeting a specific worktree checkout
    // without mutating `.decapod/config.toml` across branches.
    let make_wt_options = |wt: &Path, suffix: &str| -> (runtime::Options, Fixture) {
        let mut opts = fixture.options.clone();
        opts.root = wt.to_path_buf();
        opts.evidence_parent = fixture._storage.path().join(format!("evidence-{suffix}"));
        fs::create_dir_all(&opts.evidence_parent).unwrap();
        let sub_fixture = Fixture {
            _storage: tempfile::tempdir().unwrap(),
            upstream: fixture.upstream.clone(),
            options: opts.clone(),
            proof: fixture.proof.clone(),
        };
        (opts, sub_fixture)
    };

    // 1. Both isolated branches independently validate and pass (`ready == true`).
    fs::write(
        wt_alpha.join("shared_contract.py"),
        "LEFT_DELTA = 1\n\n\nRIGHT_DELTA = 0\n",
    )
    .unwrap();
    fs::write(
        wt_alpha.join("producer.py"),
        "def identity(value, /):\n    return value\n",
    )
    .unwrap();
    git(&wt_alpha, &["add", "shared_contract.py", "producer.py"]);
    git(&wt_alpha, &["commit", "-m", "alpha isolated change"]);
    let (_, alpha_fixture) = make_wt_options(&wt_alpha, "alpha-1");
    let mut alpha_host = LocalHost::new(&alpha_fixture, false);
    let alpha_report = alpha_fixture.validate(&mut alpha_host);
    assert!(alpha_report.ready, "{alpha_report:?}");

    fs::write(
        wt_beta.join("shared_contract.py"),
        "LEFT_DELTA = 0\n\n\nRIGHT_DELTA = 1\n",
    )
    .unwrap();
    fs::write(
        wt_beta.join("consumer.py"),
        "assert identity(value=7) == 7\n",
    )
    .unwrap();
    git(&wt_beta, &["add", "shared_contract.py", "consumer.py"]);
    git(&wt_beta, &["commit", "-m", "beta isolated change"]);
    let (_, beta_fixture) = make_wt_options(&wt_beta, "beta-1");
    let mut beta_host = LocalHost::new(&beta_fixture, false);
    let beta_report = beta_fixture.validate(&mut beta_host);
    assert!(beta_report.ready, "{beta_report:?}");

    // 2. Clean textual Git merge into `wt_alpha` breaks the combined semantic invariant:
    //    `runtime::validate` MUST fail (`ready == false`) with no readiness receipt.
    git(&wt_alpha, &["merge", "--no-edit", &branch_beta]);
    let (_, merged_fixture) = make_wt_options(&wt_alpha, "alpha-merged-broken");
    let mut merged_host = LocalHost::new(&merged_fixture, false);
    let merged_report = merged_fixture.validate(&mut merged_host);
    assert!(
        !merged_report.ready,
        "semantically broken combined candidate must not pass readiness: {merged_report:?}"
    );
    let merged_dir = merged_report.evidence_path.unwrap();
    assert!(
        !merged_dir
            .join("completion/native-readiness-receipt.json")
            .exists(),
        "failed combined candidate must not emit a readiness receipt"
    );

    // 3. Repairing the numeric invariant cannot hide the incompatible interface.
    fs::write(
        wt_alpha.join("shared_contract.py"),
        "LEFT_DELTA = 1\n\n\nRIGHT_DELTA = 0\n",
    )
    .unwrap();
    git(&wt_alpha, &["add", "shared_contract.py"]);
    git(
        &wt_alpha,
        &["commit", "-m", "reconcile combined candidate invariant"],
    );
    let (_, incompatible_fixture) = make_wt_options(&wt_alpha, "alpha-interface-mismatch");
    let incompatible = incompatible_fixture.validate(&mut incompatible_fixture.host());
    assert!(!incompatible.ready, "{incompatible:?}");
    let mismatch_dir = incompatible.evidence_path.as_ref().unwrap();
    let stderr = [0, 1]
        .map(|index| {
            fs::read_to_string(mismatch_dir.join(format!("native-{index}.stderr"))).unwrap()
        })
        .join("\n");
    assert!(stderr.contains("positional-only"), "{stderr}");
    assert!(
        !mismatch_dir
            .join("completion/native-readiness-receipt.json")
            .exists()
    );
    fs::write(
        wt_alpha.join("producer.py"),
        "def identity(value):\n    return value\n",
    )
    .unwrap();
    git(&wt_alpha, &["add", "producer.py"]);
    git(
        &wt_alpha,
        &[
            "commit",
            "-m",
            "restore accepted producer-consumer compatibility",
        ],
    );
    let (_, reconciled_fixture) = make_wt_options(&wt_alpha, "alpha-reconciled");
    let mut reconciled_host = LocalHost::new(&reconciled_fixture, false);
    let reconciled_report = reconciled_fixture.validate(&mut reconciled_host);
    assert!(reconciled_report.ready, "{reconciled_report:?}");
    assert!(
        reconciled_report
            .evidence_path
            .unwrap()
            .join("completion/native-readiness-receipt.json")
            .is_file()
    );

    // 4. Advancing upstream `refs/heads/main` invalidates prior readiness until re-integrated.
    git(&main_repo, &["checkout", "main"]);
    git(
        &main_repo,
        &[
            "commit",
            "--allow-empty",
            "-m",
            "upstream accepted target advance",
        ],
    );
    git(&main_repo, &["push", "origin", "main"]);

    let (_, stale_target_fixture) = make_wt_options(&wt_alpha, "alpha-stale-target");
    let mut stale_target_host = LocalHost::new(&stale_target_fixture, false);
    let stale_target_report = stale_target_fixture.validate(&mut stale_target_host);
    assert!(
        !stale_target_report.ready,
        "advancing upstream target must invalidate candidate readiness until rebased/merged: {stale_target_report:?}"
    );

    // Fetching and merging the new upstream `origin/main` + revalidating succeeds again.
    git(&wt_alpha, &["fetch", "origin", "main"]);
    git(&wt_alpha, &["merge", "--no-edit", "origin/main"]);
    let (_, refreshed_fixture) = make_wt_options(&wt_alpha, "alpha-refreshed-target");
    let mut refreshed_host = LocalHost::new(&refreshed_fixture, false);
    let refreshed_report = refreshed_fixture.validate(&mut refreshed_host);
    assert!(refreshed_report.ready, "{refreshed_report:?}");
}
